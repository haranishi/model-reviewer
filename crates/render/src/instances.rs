//! 表示中の部品のインスタンス。表示状態が変わったときだけ作り直す（非表示の部品は入れない）。
//!
//! 同じプリミティブと貼り方を参照する部品は連続した範囲にまとめ、1回の描画命令で描く。
//! ノードを番号順に走査して詰めるので、各まとまりの中は `NodeId` 順に並ぶ。輪郭線のマスクは
//! この並びを二分探索して、選択範囲に入るインスタンスだけを描く。

use std::collections::BTreeMap;
use std::ops::Range;

use glam::{Affine3A, Mat3};
use model_reviewer_core::scene::{Draw, NodeId, SceneRead};
use model_reviewer_core::texture::{TexId, UvMap};

/// インスタンスのフラグ。法線を持たない形状は、シェーダーで面法線を導く。
pub const FLAG_DERIVE_NORMAL: u32 = 1;
/// インスタンスのフラグ。ワールド行列の行列式が負（鏡写し）の部品。表と裏の判定が逆になるので、
/// シェーダーが断面の切り口の色を決めるときに反転する。`instance` がワールド行列から毎回決め直す。
pub const FLAG_MIRRORED: u32 = 2;
/// インスタンスのフラグ。MASK の材質で基本色の透明度が閾値より小さい描画。画像の有無に
/// かかわらず（画像の透明度は 1 以下なので）どの画素も閾値に届かず、シェーダーが描かない。
pub const FLAG_CUT_OUT: u32 = 4;
/// インスタンスのフラグ。選択の範囲のうち、描画の定数（`FrameParams::selected`）に入らなかった分の
/// 部品に付ける印。シェーダーは、定数の範囲か、この印で、強調・輪郭・変形中の差分を決める。
/// 作り直した直後のインスタンスには付いていない（描画器が `FrameParams::others` から付け直す）。
pub const FLAG_PICKED: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct InstanceRaw {
    pub world: [[f32; 4]; 4],
    pub normal: [[f32; 4]; 3],
    pub color: [f32; 4],
    pub ids: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<InstanceRaw>() as u64 == crate::plan::INSTANCE_BYTES);

/// 同じプリミティブを描くインスタンスの範囲。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub prim: u32,
    pub tex: Option<TexId>,
    pub instances: Range<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstanceList {
    pub raw: Vec<InstanceRaw>,
    /// `raw` と同じ並びの NodeId。選択範囲の二分探索に使う。
    pub nodes: Vec<u32>,
    pub batches: Vec<Batch>,
    /// 貼り方で順番が変わった場合の、画像なしの描画順（形状・部品・描画の順）。
    /// 透かしの合成や、同じ深度で重なる面に使う。
    pub(crate) plain_ranges: Vec<(u32, Range<u32>)>,
    /// 部品ごとのインスタンスの位置の表の区切り（部品の数＋1）。部品 i の位置は
    /// `slots[node_starts[i]..node_starts[i + 1]]`。非表示の部品は空。確定した変形の部分更新に使う。
    pub node_starts: Vec<u32>,
    /// 部品の番号順に並べたインスタンスの位置。
    pub slots: Vec<u32>,
}

impl InstanceList {
    /// 各まとまりのうち、`selected` のノードに当たるインスタンスの範囲。空の範囲は含めない。
    pub fn selected_ranges(&self, selected: &Range<u32>) -> Vec<(u32, Range<u32>)> {
        let mut out = Vec::new();
        if selected.start >= selected.end {
            return out;
        }
        for batch in &self.batches {
            let slice = &self.nodes[batch.instances.start as usize..batch.instances.end as usize];
            let lo = slice.partition_point(|node| *node < selected.start) as u32;
            let hi = slice.partition_point(|node| *node < selected.end) as u32;
            if lo < hi {
                let base = batch.instances.start;
                out.push((batch.prim, base + lo..base + hi));
            }
        }
        out
    }

    /// いくつもの範囲をまとめて引く。指すインスタンスは、範囲を1つずつ `selected_ranges` に渡して
    /// 集めたものと同じ（並びは位置の順で、隣り合う範囲は1つにまとめる）。手間は選ばれた
    /// インスタンスの数で決まり、「範囲の数 × まとまりの数」にならない。
    pub fn selected_ranges_many<'a>(
        &self,
        ranges: impl IntoIterator<Item = &'a Range<u32>>,
    ) -> Vec<(u32, Range<u32>)> {
        let count = self.node_starts.len().saturating_sub(1) as u32;
        let mut picked: Vec<u32> = Vec::new();
        for range in ranges {
            let start = range.start.min(count) as usize;
            let end = (range.end.min(count) as usize).max(start);
            if let (Some(&a), Some(&b)) = (self.node_starts.get(start), self.node_starts.get(end)) {
                picked.extend_from_slice(&self.slots[a as usize..b as usize]);
            }
        }
        picked.sort_unstable();
        picked.dedup();
        let mut out: Vec<(u32, Range<u32>)> = Vec::new();
        let mut batches = self.batches.iter().peekable();
        for at in picked {
            // まとまりはインスタンスの位置の順に並ぶ。
            while batches.next_if(|batch| batch.instances.end <= at).is_some() {}
            let Some(batch) = batches.peek() else {
                break;
            };
            match out.last_mut() {
                Some((_, last)) if last.end == at && batch.instances.start < at => last.end += 1,
                _ => out.push((batch.prim, at..at + 1)),
            }
        }
        out
    }

    /// `nodes` の部品のインスタンスに印（`FLAG_PICKED`）を付けるか外す。値が変わったインスタンスの
    /// 位置を `changed` に足す（GPUには送らない）。非表示の部品はインスタンスを持たない。
    pub fn set_picked(&mut self, nodes: &Range<u32>, on: bool, changed: &mut Vec<u32>) {
        let count = self.node_starts.len().saturating_sub(1) as u32;
        let start = nodes.start.min(count) as usize;
        let end = nodes.end.min(count).max(nodes.start.min(count)) as usize;
        let (Some(&a), Some(&b)) = (self.node_starts.get(start), self.node_starts.get(end)) else {
            return;
        };
        for &slot in &self.slots[a as usize..b as usize] {
            let flags = &mut self.raw[slot as usize].ids[1];
            let next = if on {
                *flags | FLAG_PICKED
            } else {
                *flags & !FLAG_PICKED
            };
            if next != *flags {
                *flags = next;
                changed.push(slot);
            }
        }
    }

    /// `nodes`（`NodeId` の連続範囲）の部品のインスタンスの位置。範囲の外は切り詰める。
    pub fn node_slots(&self, nodes: &Range<u32>) -> &[u32] {
        let count = self.node_starts.len().saturating_sub(1) as u32;
        let start = nodes.start.min(count) as usize;
        let end = nodes.end.min(count).max(nodes.start.min(count)) as usize;
        match (self.node_starts.get(start), self.node_starts.get(end)) {
            (Some(&a), Some(&b)) => &self.slots[a as usize..b as usize],
            _ => &[],
        }
    }
}

/// 印を付ける範囲が `old` から `new` に替わったときに、書き直す範囲と値（真なら付ける）。どちらも
/// 昇順で重ならない並び。両方に入っている部品と、どちらにも入っていない部品は出さない。
pub fn picked_diff(old: &[Range<u32>], new: &[Range<u32>]) -> Vec<(Range<u32>, bool)> {
    // 範囲の端を小さい順に並べ、端と端の間ごとに「前は入っていたか」「今は入っているか」を比べる。
    let mut points: Vec<u32> = old
        .iter()
        .chain(new)
        .flat_map(|range| [range.start, range.end])
        .collect();
    points.sort_unstable();
    points.dedup();
    let inside = |list: &[Range<u32>], at: u32| {
        let index = list.partition_point(|range| range.end <= at);
        list.get(index).is_some_and(|range| range.start <= at)
    };
    let mut out: Vec<(Range<u32>, bool)> = Vec::new();
    for pair in points.windows(2) {
        let (was, now) = (inside(old, pair[0]), inside(new, pair[0]));
        if was == now {
            continue;
        }
        match out.last_mut() {
            Some((last, on)) if last.end == pair[0] && *on == now => last.end = pair[1],
            _ => out.push((pair[0]..pair[1], now)),
        }
    }
    out
}

/// 表示されている部品のインスタンスを作る。2回の走査で数えてから詰め、部品ごとの確保をしない。
pub fn build(model: &impl SceneRead, visible: &dyn Fn(NodeId) -> bool) -> InstanceList {
    let prim_count = model.primitive_count();
    let mut plain = vec![0u32; prim_count];
    let mut textured = BTreeMap::new();
    let texture_key = |draw: &Draw, id: TexId| {
        let kind = match model
            .tex_use(id)
            .filter(|t| t.image.is_some())
            .map(|t| t.map)
        {
            None | Some(UvMap::Unresolved { .. }) => 0,
            Some(UvMap::Vertex { .. }) if model.prim_uvs(draw.prim).is_empty() => 0,
            Some(UvMap::Vertex { .. }) => 1,
            Some(UvMap::Box { .. }) => 2,
        };
        (kind, draw.prim.0, id)
    };
    let each_draw = |f: &mut dyn FnMut(usize, &Draw)| {
        for index in 0..model.node_count() {
            let id = NodeId(index as u32);
            if !visible(id) {
                continue;
            }
            for draw in model.draws(id) {
                if (draw.prim.0 as usize) < prim_count {
                    f(index, draw);
                }
            }
        }
    };
    each_draw(&mut |_, draw| {
        let count = match draw.tex {
            Some(id) => textured.entry(texture_key(draw, id)).or_default(),
            None => &mut plain[draw.prim.0 as usize],
        };
        *count += 1;
    });
    let mut batches = Vec::new();
    let mut total = 0u32;
    let mut batch = |prim, tex, count: &mut u32| {
        let start = total;
        total += *count;
        *count = start;
        batches.push(Batch {
            prim,
            tex,
            instances: start..total,
        });
    };
    for (prim, count) in plain.iter_mut().enumerate() {
        if *count > 0 {
            batch(prim as u32, None, count);
        }
    }
    for (&(_, prim, tex), count) in &mut textured {
        batch(prim, Some(tex), count);
    }

    let zero = InstanceRaw {
        world: [[0.0; 4]; 4],
        normal: [[0.0; 4]; 3],
        color: [0.0; 4],
        ids: [0; 4],
    };
    let mut raw = vec![zero; total as usize];
    let mut nodes = vec![0u32; total as usize];
    let reordered = !textured.is_empty() && batches.windows(2).any(|w| w[0].prim >= w[1].prim);
    let mut plain_order = if reordered {
        vec![Vec::<Range<u32>>::new(); prim_count]
    } else {
        Vec::new()
    };
    let mut per_node = vec![0u32; model.node_count()];
    let mut slots = Vec::with_capacity(total as usize);
    each_draw(&mut |index, draw| {
        let id = NodeId(index as u32);
        let has_normals = model
            .primitive(draw.prim)
            .is_none_or(|prim| prim.has_normals);
        let slot = match draw.tex {
            Some(tex) => textured.get_mut(&texture_key(draw, tex)).expect("数えた組"),
            None => &mut plain[draw.prim.0 as usize],
        };
        let flags = if has_normals { 0 } else { FLAG_DERIVE_NORMAL } | cut_out(model, draw);
        let mut raw_instance = instance(model.world(id), draw.base_color, index as u32, flags);
        raw_instance.color[3] = instance_alpha(model, draw);
        if let Some(center) = box_center(model, draw) {
            for (row, value) in raw_instance.normal.iter_mut().zip(center) {
                row[3] = value;
            }
        }
        raw[*slot as usize] = raw_instance;
        nodes[*slot as usize] = index as u32;
        slots.push(*slot);
        if let Some(ranges) = plain_order.get_mut(draw.prim.0 as usize) {
            if let Some(last) = ranges.last_mut()
                && last.end == *slot
            {
                last.end += 1;
            } else {
                ranges.push(*slot..*slot + 1);
            }
        }
        per_node[index] += 1;
        *slot += 1;
    });
    let mut node_starts = Vec::with_capacity(per_node.len() + 1);
    let mut acc = 0u32;
    node_starts.push(0);
    for count in per_node {
        acc += count;
        node_starts.push(acc);
    }
    InstanceList {
        raw,
        nodes,
        batches,
        plain_ranges: plain_order
            .into_iter()
            .enumerate()
            .flat_map(|(prim, ranges)| ranges.into_iter().map(move |r| (prim as u32, r)))
            .collect(),
        node_starts,
        slots,
    }
}

/// 部分更新で書き直した結果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Patched {
    /// 書き直したインスタンスの位置（小さい順）。
    pub slots: Vec<u32>,
    /// 描画の数と位置の数が合わず、色を前の値のままにした部品の数。
    pub mismatched: u32,
}

/// `nodes`（`NodeId` の連続範囲）の部品のインスタンスを、文書の今の値で書き直す（GPUには送らない）。
/// 行列と色の両方を作り直す。位置の表は部品の順・描画の順なので、部品の i 番目の位置が
/// i 番目の描画に当たる。描画の数と位置の数が合わない部品は、色を前の値のままにして数える
/// （非表示の部品は位置を持たないので何もしない）。番号と法線の印は前の値を渡す。
/// 部品の数が `list` と違えば何もしない。
pub(crate) fn patch(
    list: &mut InstanceList,
    model: &impl SceneRead,
    nodes: &Range<u32>,
) -> Patched {
    let mut out = Patched::default();
    if list.node_starts.len() != model.node_count() + 1 {
        return out;
    }
    let count = model.node_count() as u32;
    for node in nodes.start.min(count)..nodes.end.min(count) {
        let index = node as usize;
        let at = list.node_starts[index] as usize..list.node_starts[index + 1] as usize;
        if at.is_empty() {
            continue;
        }
        let id = NodeId(node);
        let draws = model.draws(id);
        let matched = draws.len() == at.len();
        if !matched {
            out.mismatched += 1;
        }
        let world = model.world(id);
        for (i, &slot) in list.slots[at].iter().enumerate() {
            let old = list.raw[slot as usize];
            let (color, alpha, flags) = if matched {
                let flags = (old.ids[1] & !FLAG_CUT_OUT) | cut_out(model, &draws[i]);
                (draws[i].base_color, instance_alpha(model, &draws[i]), flags)
            } else {
                (old.color, old.color[3], old.ids[1])
            };
            let mut next = instance(world, color, node, flags);
            next.color[3] = alpha;
            // 形状は変わらないので、箱形の中心は前の値のまま。
            for (row, old) in next.normal.iter_mut().zip(old.normal) {
                row[3] = old[3];
            }
            list.raw[slot as usize] = next;
            out.slots.push(slot);
        }
    }
    out.slots.sort_unstable();
    out
}

/// 切り抜き（MASK）の材質の描画だけ、基本色の透明度を判定に渡す。画面へ書く透明度は表示方法で
/// 決めるので、ほかの描画は 1 のままにする。
fn cut_out(model: &impl SceneRead, draw: &Draw) -> u32 {
    match draw
        .tex
        .and_then(|tex| model.tex_use(tex))
        .and_then(|t| t.cutoff)
    {
        Some(cutoff) if draw.base_color[3] < cutoff => FLAG_CUT_OUT,
        _ => 0,
    }
}

/// 箱形で貼る描画の、形状のローカルの外形の中心。シェーダーが画像の中心をここに置く。
fn box_center(model: &impl SceneRead, draw: &Draw) -> Option<[f32; 3]> {
    let tex = model.tex_use(draw.tex?)?;
    if tex.image.is_none() || !matches!(tex.map, UvMap::Box { .. }) {
        return None;
    }
    Some(model.primitive(draw.prim)?.local_aabb.center().to_array())
}

fn instance_alpha(model: &impl SceneRead, draw: &Draw) -> f32 {
    match draw.tex.and_then(|tex| model.tex_use(tex)) {
        Some(usage) if usage.cutoff.is_some() => draw.base_color[3],
        _ => 1.0,
    }
}

/// 1件のインスタンス。確定した変形の部分更新でも、作り直しと同じ値になるようにここだけで作る。
/// 鏡写しの印（`FLAG_MIRRORED`）は、渡された `flags` の値を捨てて `world` から決め直す。
pub(crate) fn instance(world: &Affine3A, color: [f32; 4], node: u32, flags: u32) -> InstanceRaw {
    let flags = (flags & !FLAG_MIRRORED) | if is_mirrored(world) { FLAG_MIRRORED } else { 0 };
    let m = glam::Mat4::from(*world).to_cols_array_2d();
    let n = normal_matrix(world);
    let cols = n.to_cols_array_2d();
    InstanceRaw {
        world: m,
        normal: [
            [cols[0][0], cols[0][1], cols[0][2], 0.0],
            [cols[1][0], cols[1][1], cols[1][2], 0.0],
            [cols[2][0], cols[2][1], cols[2][2], 0.0],
        ],
        color: [color[0], color[1], color[2], 1.0],
        ids: [node, flags, 0, 0],
    }
}

/// ワールド行列の左上3×3の行列式が負か（鏡写し）。0 と有限でない値は鏡写しとしない。
pub fn is_mirrored(world: &Affine3A) -> bool {
    let det = world.matrix3.determinant();
    det.is_finite() && det < 0.0
}

/// 左上3×3の逆転置。逆行列が有限でない（拡大率0など）ときは単位行列。
pub fn normal_matrix(world: &Affine3A) -> Mat3 {
    let linear = Mat3::from(world.matrix3);
    let det = linear.determinant();
    if !det.is_finite() || det.abs() < f32::MIN_POSITIVE {
        return Mat3::IDENTITY;
    }
    let n = linear.inverse().transpose();
    if n.is_finite() { n } else { Mat3::IDENTITY }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use model_reviewer_core::doc::{Document, NodeKey};
    use model_reviewer_core::math::Aabb;
    use model_reviewer_core::scene::{Draw, Model, ModelStats, Node, PrimId, Primitive};
    use model_reviewer_core::texture::Textures;
    use std::sync::Arc;

    fn prim() -> Primitive {
        Primitive {
            vertices: Vec::new(),
            indices: Vec::new(),
            local_aabb: Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            },
            has_normals: true,
        }
    }

    fn shade(node: u32, draw: u32) -> [f32; 4] {
        [node as f32 * 0.1, draw as f32 * 0.1, 0.5, 0.75]
    }

    /// 根の並びに部品4個。部品 n は形状 (n + k) % 2 の描画を k = 0..(n % 3 + 1) 個持つので、
    /// 1つの部品のインスタンスが2つのまとまりに散らばる。
    fn scattered() -> Arc<Model> {
        let mut nodes = Vec::new();
        let mut draws = Vec::new();
        for n in 0..4u32 {
            let start = draws.len() as u32;
            for k in 0..(n % 3 + 1) {
                draws.push(Draw {
                    prim: PrimId((n + k) % 2),
                    base_color: shade(n, k),
                    tex: None,
                });
            }
            let local = Affine3A::from_translation(Vec3::new(n as f32, 0.0, 0.0));
            nodes.push(Node {
                name: format!("部品{n}"),
                gltf_index: n,
                parent: None,
                subtree_end: n + 1,
                depth: 0,
                local,
                world: local,
                draws: start..draws.len() as u32,
                world_aabb: Aabb::empty(),
            });
        }
        Arc::new(Model {
            textures: Textures::default(),
            nodes,
            draws,
            primitives: vec![prim(), prim()],
            bounds: Aabb::empty(),
            stats: ModelStats::default(),
            warnings: Vec::new(),
            source: Default::default(),
        })
    }

    #[test]
    fn only_masked_draws_keep_the_base_alpha() {
        use model_reviewer_core::texture::{ImageId, Sampling, TexId, TexUse, UvMap};

        let mut model = (*scattered()).clone();
        model.textures.uses = vec![TexUse {
            image: Some(ImageId(0)),
            sampling: Sampling::default(),
            map: UvMap::Box {
                size: 1.0,
                aspect: 1.0,
            },
            cutoff: Some(0.5),
            baked_box: None,
        }];
        model.draws[0].tex = Some(TexId(0));
        let mut doc = Document::new(Arc::new(model));
        let mut list = build(&doc, &|_| true);
        let alphas = |list: &InstanceList, node: u32| -> Vec<f32> {
            let slots = list.node_slots(&(node..node + 1));
            slots
                .iter()
                .map(|&slot| list.raw[slot as usize].color[3])
                .collect()
        };
        assert_eq!(alphas(&list, 0), [0.75]);
        assert_eq!(alphas(&list, 1), [1.0, 1.0]);
        let count = doc.subtree_colors(NodeKey(0)).unwrap().len();
        let range = doc
            .set_subtree_colors(NodeKey(0), &vec![[0.2, 0.4, 0.6, 0.25]; count])
            .unwrap();
        patch(&mut list, &doc, &range);
        assert_eq!(alphas(&list, 0), [0.25]);
        assert_eq!(list, build(&doc, &|_| true));
    }

    #[test]
    fn mask_below_cutoff_is_cut_out_and_box_keeps_center() {
        use model_reviewer_core::texture::{Sampling, TexId, TexUse, UvMap};

        let mut model = (*scattered()).clone();
        // 画像の無い MASK の材質。
        model.textures.uses = vec![TexUse {
            image: None,
            sampling: Sampling::default(),
            map: UvMap::Box {
                size: 1.0,
                aspect: 1.0,
            },
            cutoff: Some(0.5),
            baked_box: None,
        }];
        model.draws[0].tex = Some(TexId(0));
        model.draws[0].base_color[3] = 0.25;
        let mut doc = Document::new(Arc::new(model));
        let first = |list: &InstanceList| list.raw[list.node_slots(&(0..1))[0] as usize];
        let mut list = build(&doc, &|_| true);
        assert_eq!(first(&list).ids[1] & FLAG_CUT_OUT, FLAG_CUT_OUT);
        // 画像の無い材質には箱形の中心を入れない。
        assert!(first(&list).normal.iter().all(|row| row[3] == 0.0));
        let others = list.raw.iter().filter(|raw| raw.ids[1] & FLAG_CUT_OUT != 0);
        assert_eq!(others.count(), 1);
        let count = doc.subtree_colors(NodeKey(0)).unwrap().len();
        let range = doc
            .set_subtree_colors(NodeKey(0), &vec![[1.0, 1.0, 1.0, 0.5]; count])
            .unwrap();
        patch(&mut list, &doc, &range);
        assert_eq!(first(&list).ids[1] & FLAG_CUT_OUT, 0);
        assert_eq!(list, build(&doc, &|_| true));
    }

    #[test]
    fn slots_follow_node_then_draw_order() {
        let model = scattered();
        let list = build(&*model, &|_| true);
        for n in 0..4u32 {
            let slots = list.node_slots(&(n..n + 1));
            let draws = model.draws(NodeId(n));
            assert_eq!(slots.len(), draws.len());
            for (i, &slot) in slots.iter().enumerate() {
                let raw = list.raw[slot as usize];
                assert_eq!(list.nodes[slot as usize], n);
                assert_eq!(raw.ids[0], n);
                let expected = draws[i].base_color;
                assert_eq!(&raw.color[..3], &expected[..3], "部品{n} 描画{i}");
            }
        }
        // 部品1は2つのまとまりにまたがる（位置が連続しない）。
        let one = list.node_slots(&(1..2));
        assert_eq!(one.len(), 2);
        assert_ne!(one[0] + 1, one[1]);
    }

    #[test]
    fn patch_rewrites_color_and_keeps_ids() {
        let model = scattered();
        let mut doc = Document::new(Arc::clone(&model));
        let mut list = build(&doc, &|_| true);
        let before = list.clone();
        let paint = [0.2, 0.4, 0.6, 0.75];
        let count = doc.subtree_colors(NodeKey(2)).unwrap().len();
        let range = doc
            .set_subtree_colors(NodeKey(2), &vec![paint; count])
            .unwrap();
        assert_eq!(range, 2..3);

        let patched = patch(&mut list, &doc, &range);
        assert_eq!(patched.mismatched, 0);
        let mut expected_slots = before.node_slots(&range).to_vec();
        expected_slots.sort_unstable();
        assert_eq!(patched.slots, expected_slots);
        // 範囲の部品だけが新しい色で、透明度は描画でも 1。行列と番号と印は変わらない。
        for slot in 0..list.raw.len() {
            let (new, old) = (list.raw[slot], before.raw[slot]);
            assert_eq!(new.world, old.world);
            assert_eq!(new.normal, old.normal);
            assert_eq!(new.ids, old.ids);
            if expected_slots.contains(&(slot as u32)) {
                assert_eq!(new.color, [0.2, 0.4, 0.6, 1.0]);
            } else {
                assert_eq!(new.color, old.color);
            }
        }
        assert_eq!(list.nodes, before.nodes);
        assert_eq!(list.batches, before.batches);
        assert_eq!(list.slots, before.slots);
        // 作り直したときと同じ値になる。
        assert_eq!(list, build(&doc, &|_| true));
    }

    #[test]
    fn patch_moves_and_keeps_color_when_only_the_matrix_changed() {
        let model = scattered();
        let mut doc = Document::new(Arc::clone(&model));
        let mut list = build(&doc, &|_| true);
        let moved = Affine3A::from_translation(Vec3::new(0.0, 3.0, 0.0));
        let range = doc.set_local(NodeKey(1), moved).unwrap();
        let patched = patch(&mut list, &doc, &range);
        assert_eq!(patched.slots.len(), 2);
        assert_eq!(list, build(&doc, &|_| true));
    }

    #[test]
    fn patch_skips_hidden_and_keeps_color_on_mismatch() {
        let model = scattered();
        let mut doc = Document::new(Arc::clone(&model));
        // 部品1を隠して作ったインスタンス。部品1の色を変えても、位置が無いので何も起きない。
        let mut list = build(&doc, &|id| id.0 != 1);
        let before = list.clone();
        doc.set_subtree_colors(NodeKey(1), &[[0.9, 0.9, 0.9, 1.0]; 2])
            .unwrap();
        let patched = patch(&mut list, &doc, &(1..2));
        assert!(patched.slots.is_empty());
        assert_eq!(patched.mismatched, 0);
        assert_eq!(list, before);

        // 描画の数と位置の数が合わない部品（ここでは別のモデルの部品0）は、色を前の値のまま。
        let mut list = build(&doc, &|_| true);
        let mut other = (*model).clone();
        other.draws[0].base_color = [0.0, 1.0, 0.0, 1.0];
        other.draws.insert(
            0,
            Draw {
                prim: PrimId(1),
                base_color: [1.0, 0.0, 0.0, 1.0],
                tex: None,
            },
        );
        for node in &mut other.nodes {
            node.draws = if node.draws.start == 0 {
                0..node.draws.end + 1
            } else {
                node.draws.start + 1..node.draws.end + 1
            };
        }
        let old0 = list.raw[list.node_slots(&(0..1))[0] as usize];
        let patched = patch(&mut list, &other, &(0..1));
        assert_eq!(patched.mismatched, 1);
        let new0 = list.raw[list.node_slots(&(0..1))[0] as usize];
        assert_eq!(new0.color, old0.color);
        // 部品の数が違う相手では何もしない。
        let mut fewer = (*model).clone();
        fewer.nodes.pop();
        let before = list.clone();
        assert_eq!(patch(&mut list, &fewer, &(0..4)), Patched::default());
        assert_eq!(list, before);
    }

    #[test]
    fn mirrored_flag_follows_the_world_not_the_given_flags() {
        let plain = Affine3A::from_scale(Vec3::new(2.0, 1.0, 1.0));
        let mirrored = Affine3A::from_scale(Vec3::new(-2.0, 1.0, 1.0));
        let color = [0.5; 4];
        let a = instance(&mirrored, color, 3, FLAG_DERIVE_NORMAL);
        assert_eq!(a.ids[1], FLAG_DERIVE_NORMAL | FLAG_MIRRORED);
        // 部分更新は前の印を渡す。鏡写しでなくなったら印が外れ、法線の印は残る。
        let b = instance(&plain, color, 3, a.ids[1]);
        assert_eq!(b.ids[1], FLAG_DERIVE_NORMAL);
        let c = instance(&mirrored, color, 3, 0);
        assert_eq!(c.ids[1], FLAG_MIRRORED);
        let flat = Affine3A::from_scale(Vec3::new(0.0, 1.0, 1.0));
        assert_eq!(instance(&flat, color, 3, FLAG_MIRRORED).ids[1], 0);
        let nan = Affine3A::from_scale(Vec3::new(f32::NAN, 1.0, 1.0));
        assert!(!is_mirrored(&nan));
    }
}

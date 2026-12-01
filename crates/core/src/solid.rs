//! 閉じた形の検査と体積。部品1つぶんの三角形を、渡された座標のまま調べる。
//!
//! 約束:
//! - 閉じているとは「どの辺も、向きの違う2枚の面にちょうど1回ずつ使われ、同じ3点を使う面が
//!   2枚以上無い」こと。1辺に面が3枚以上集まる形と、面を重ねた形は、閉じていない。
//!   辺と面は、頂点の番号ではなく座標のビットで見分ける（面ごとに頂点を分けた図形も、STL から
//!   来た形状も同じに扱う）。
//! - 面積 0 の三角形と、渡す側が省いた三角形は数えるだけで、辺には入れない。
//! - 控えは `budget_bytes` を超えて確保しない。同じ鍵は2件までしか持たず、入りきらない形状は
//!   鍵で組に分けて、何回かに分けて調べる。結果は分け方によらない。
//! - 厚みと体積は、辺が全部合った部品だけ、辺を共有する面でつながった塊ごとに見る（塊の中の
//!   座標を基準にする。頂点1つだけで触れる面は別の塊）。厚みの無い塊が1つでもあれば、部品は
//!   「厚みなし」。塊の表は控えとは別枠で、辺 393,216 本（閉じた形なら頂点 約131,072 点）
//!   までしか持たない。それより辺の多い部品は、部品全体をまとめて見る。
//! - 65,536 枚ごとに「続けるか」を聞く。偽が返ればやめる。
//! - 直さない。調べるだけ。

use std::collections::HashMap;

use glam::DVec3;

use crate::scene::Primitive;

/// 作業領域の既定の上限（32 MiB）。
pub const DEFAULT_BUDGET: usize = 32 << 20;

/// 控え1件の大きさ（128 ビットの鍵。下の2ビットが種類と向き）。
const KEY_BYTES: usize = 16;
/// 作業領域の下限（鍵 64 件ぶん）。
const MIN_KEYS: usize = 64;
/// 何枚ごとに「続けるか」を聞くか。
const ASK_EVERY: u64 = 1 << 16;
/// 面の鍵の印（辺の鍵では 0）。
const FACE: u128 = 2;
/// 体積が「大きさの目安 × この値」以下なら、厚みが無いとみなす。倍精度の計算の誤差（1項につき
/// 1e-15 弱）より大きく、単精度の座標で表せる一番薄い形（厚み ÷ 長さ が 6e-8、その2乗）より小さい。
const FLAT: f64 = 4.0e-15;

/// 検査の結果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellReport {
    /// 三角形の数（面積 0 と、省いたものも含む）。
    pub triangles: u64,
    /// 面積 0 の三角形と、省いた三角形の数。
    pub degenerate: u64,
    /// すき間か重なりのある辺の数（向きの違う2枚の面に、ちょうど1回ずつ使われていない辺）。
    pub open_edges: u64,
    /// 同じ3点を使う面が2枚以上ある所の数。
    pub repeated_faces: u64,
    /// 厚みが無い（辺は合っているが、体積が計算の誤差と見分けられない。表と裏を貼り合わせた板）。
    pub flat: bool,
    /// 体積（渡された座標）。閉じているときだけ。
    pub volume: Option<f64>,
}

impl ShellReport {
    /// 閉じた形か（面積のある三角形があり、合わない辺も重なった面も無く、厚みがある）。
    pub fn is_closed(&self) -> bool {
        self.open_edges == 0
            && self.repeated_faces == 0
            && !self.flat
            && self.triangles > self.degenerate
    }
}

/// 三角形を1枚ずつ受け取る側。省いた三角形は `None`。偽を返したら、渡す側はそこでやめる。
pub type Sink<'a> = dyn FnMut(Option<[[f32; 3]; 3]>) -> bool + 'a;

/// 座標のビット。−0 は 0 にそろえる。
fn bits(p: [f32; 3]) -> [u32; 3] {
    p.map(|v| (v + 0.0).to_bits())
}

fn mix(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

/// 点の並びを 126 ビットに縮める（下の2ビットは 0）。作りの違う 64 ビットの値を2つ並べる。
/// 両方が同時にぶつからない限り、別の並びは別の値になる。
fn digest(points: &[[u32; 3]]) -> u128 {
    let (mut hi, mut lo) = (0x9e37_79b9_7f4a_7c15u64, 0xd6e8_feb8_6659_fd93u64);
    for word in points.iter().flatten() {
        let word = u64::from(*word);
        hi = mix(hi ^ word);
        lo = mix(lo.rotate_left(17) ^ word.wrapping_mul(0x9fb2_1c65_1e98_df25)).rotate_left(31);
    }
    ((u128::from(hi) << 64) | u128::from(lo)) & !3
}

/// 向きつきの辺 `from → to` の鍵。上の 126 ビットは両端の座標の組（向きによらない）、
/// 下の1ビットは向き（小さい側から大きい側なら 0）。
fn edge_key(from: [u32; 3], to: [u32; 3]) -> u128 {
    if from < to {
        digest(&[from, to])
    } else {
        digest(&[to, from]) | 1
    }
}

/// 面の鍵。3点の組（並びと向きによらない）。
fn face_key(mut points: [[u32; 3]; 3]) -> u128 {
    points.sort_unstable();
    digest(&points) | FACE
}

/// 面積のある三角形なら、3点を倍精度で返す。
fn solid_corners(points: [[f32; 3]; 3]) -> Option<[DVec3; 3]> {
    let [a, b, c] = points.map(|p| DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
    let cross = (b - a).cross(c - a);
    (cross.length_squared() > 0.0 && cross.is_finite()).then_some([a, b, c])
}

/// 形状の三角形を、描画の順に `sink` へ渡す。番号が範囲の外の三角形は `None`。
pub fn visit(prims: &[&Primitive], sink: &mut Sink<'_>) {
    for prim in prims {
        let at = |i: u32| prim.vertices.get(i as usize).map(|v| v.position);
        for tri in prim.indices.as_chunks::<3>().0 {
            let points = (|| Some([at(tri[0])?, at(tri[1])?, at(tri[2])?]))();
            if !sink(points) {
                return;
            }
        }
    }
}

/// 整列した鍵の並びを、同じ鍵が2件までになるように詰める（「ちょうど1件か」が分かれば足りる）。
fn squeeze(keys: &mut Vec<u128>) {
    keys.sort_unstable();
    let mut kept = 0;
    for index in 0..keys.len() {
        let key = keys[index];
        if kept >= 2 && keys[kept - 1] == key && keys[kept - 2] == key {
            continue;
        }
        keys[kept] = key;
        kept += 1;
    }
    keys.truncate(kept);
}

/// 整列した鍵の並びから、合わない辺の数と、重なった面の数を数える。
fn tally(sorted: &[u128]) -> (u64, u64) {
    let (mut open, mut repeated) = (0u64, 0u64);
    let mut index = 0;
    while index < sorted.len() {
        let group = sorted[index] >> 1;
        let (mut forward, mut backward) = (0u64, 0u64);
        while index < sorted.len() && sorted[index] >> 1 == group {
            if sorted[index] & 1 == 0 {
                forward += 1;
            } else {
                backward += 1;
            }
            index += 1;
        }
        if group & (FACE >> 1) != 0 {
            repeated += u64::from(forward > 1);
        } else {
            open += u64::from(forward != 1 || backward != 1);
        }
    }
    (open, repeated)
}

/// 1回の走査で分かったこと。
#[derive(Default)]
struct Sweep {
    triangles: u64,
    degenerate: u64,
    /// 体積の6倍（最初の頂点を基準にした四面体の符号つき体積の和）と、その計算の誤差の目安
    /// （`spread` の和）。基準を形の上に置くので、原点から遠くても桁が落ちない。
    six_volumes: f64,
    six_scale: f64,
    base: Option<DVec3>,
    /// 控えが入りきらなかった（組を増やしてやり直す）。
    overflow: bool,
    cancelled: bool,
}

/// 行列式 `a・(b×c)` の計算の誤差の目安。6つの積の絶対値の和で、計算した値の誤差は、これの
/// 数倍 × 倍精度の刻み（1e-16）に収まる。3辺の長さの積より締まった目安で、細長い形（1辺が
/// 長く、ほかが極端に短い四面体）の小さな体積を、誤差と取り違えない。
fn spread(a: DVec3, b: DVec3, c: DVec3) -> f64 {
    let (a, b, c) = (a.abs(), b.abs(), c.abs());
    a.x * (b.y * c.z + b.z * c.y) + a.y * (b.x * c.z + b.z * c.x) + a.z * (b.x * c.y + b.y * c.x)
}

/// 塊（辺でつながった面の集まり）ごとの判定で、覚える辺の数の上限。閉じた形の辺は頂点の
/// 約3倍なので、頂点 約131,072 点ぶん。1本につき約 55 バイトを使うので、約 21 MiB。これより
/// 辺の多い部品は、部品全体をまとめて判定する。
const LUMP_EDGES: usize = 3 << 17;

/// 塊ごとの体積。頂点を座標のビットで見分け、同じ面の頂点をつないでいく。
#[derive(Default)]
struct Lumps {
    /// 辺（向きによらない鍵の上位 64 ビット）の番号。面は辺でつなぐ。頂点1つだけで触れる面は
    /// 別の塊になる（頂点でつなぐと、板に一点で触れた立体の体積が、板の厚み 0 を隠す）。
    ids: HashMap<u64, u32>,
    parent: Vec<u32>,
    /// 辺の片方の端の座標。塊の代表の辺の座標を、その塊の体積の計算の基準にする。
    place: Vec<[f32; 3]>,
    six_volumes: Vec<f64>,
    six_scale: Vec<f64>,
}

impl Lumps {
    fn clear(&mut self) {
        self.ids.clear();
        self.parent.clear();
        self.place.clear();
        self.six_volumes.clear();
        self.six_scale.clear();
    }

    fn key(from: [f32; 3], to: [f32; 3]) -> u64 {
        (edge_key(bits(from), bits(to)) >> 64) as u64
    }

    /// 辺の番号。上限を超えたら `None`。
    fn id(&mut self, from: [f32; 3], to: [f32; 3]) -> Option<u32> {
        let key = Self::key(from, to);
        if let Some(id) = self.ids.get(&key) {
            return Some(*id);
        }
        if self.parent.len() >= LUMP_EDGES {
            return None;
        }
        let id = self.parent.len() as u32;
        self.ids.insert(key, id);
        self.parent.push(id);
        self.place.push(from);
        Some(id)
    }

    fn find(&mut self, mut at: u32) -> u32 {
        loop {
            let up = self.parent[at as usize];
            if up == at {
                return at;
            }
            // 1つ飛ばしでつなぎ直して、たどる道を短くする。
            let above = self.parent[up as usize];
            self.parent[at as usize] = above;
            at = above;
        }
    }

    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[a.max(b) as usize] = a.min(b);
        }
    }
}

/// 塊の走査（2回）の延べの数。1を足して、走査が終わるまで見込みに届かないようにする。
fn lump_work(triangles: u64) -> u64 {
    triangles.saturating_mul(2).saturating_add(1)
}

/// 閉じた形の検査の道具。控えを部品の間で使い回す。
pub struct Inspector {
    keys: Vec<u128>,
    capacity: usize,
    lumps: Lumps,
}

impl Inspector {
    /// `budget_bytes` は、辺と面の控えに使う量の上限（下限は鍵 64 件ぶんの 1,024 バイト）。
    /// 塊ごとの判定の表は別枠で、辺 393,216 本ぶん（約 21 MiB）までしか持たない。
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            keys: Vec::new(),
            capacity: (budget_bytes / KEY_BYTES).max(MIN_KEYS),
            lumps: Lumps::default(),
        }
    }

    /// 辺が全部合った部品を、塊ごとに調べ直す。返すのは「厚みの無い塊があるか」と、体積の6倍
    /// （塊ごとに、その塊の頂点を基準にして足した値の和）。辺が上限を超えたら内側が `None`
    /// （部品全体の値を使う）。`keep_going` が偽を返したら外側が `None`。
    fn by_lump(
        &mut self,
        visit: &dyn Fn(&mut Sink<'_>),
        (done, expected): (u64, u64),
        keep_going: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Option<Option<(bool, f64)>> {
        let lumps = &mut self.lumps;
        lumps.clear();
        let (mut cancelled, mut too_many, mut seen) = (false, false, done);
        // 1回目: 同じ面の辺をつなぐ（辺を共有する面どうしが同じ塊になる）。
        visit(&mut |face| {
            seen += 1;
            if seen.is_multiple_of(ASK_EVERY) && !keep_going(seen, expected) {
                cancelled = true;
                return false;
            }
            let Some(points) = face.filter(|points| solid_corners(*points).is_some()) else {
                return true;
            };
            let [a, b, c] = points;
            let (Some(ab), Some(bc), Some(ca)) = (lumps.id(a, b), lumps.id(b, c), lumps.id(c, a))
            else {
                too_many = true;
                return false;
            };
            lumps.join(ab, bc);
            lumps.join(ab, ca);
            true
        });
        if cancelled {
            return None;
        }
        if too_many {
            lumps.clear();
            return Some(None);
        }
        // 2回目: 面を、塊の代表の頂点を基準にして足す。
        lumps.six_volumes.resize(lumps.parent.len(), 0.0);
        lumps.six_scale.resize(lumps.parent.len(), 0.0);
        visit(&mut |face| {
            seen += 1;
            if seen.is_multiple_of(ASK_EVERY) && !keep_going(seen, expected) {
                cancelled = true;
                return false;
            }
            let Some((points, corners)) =
                face.and_then(|points| Some((points, solid_corners(points)?)))
            else {
                return true;
            };
            let Some(id) = lumps.ids.get(&Lumps::key(points[0], points[1])).copied() else {
                return true;
            };
            let root = lumps.find(id) as usize;
            let base = lumps.place[root];
            let base = DVec3::new(f64::from(base[0]), f64::from(base[1]), f64::from(base[2]));
            let [a, b, c] = corners.map(|corner| corner - base);
            lumps.six_volumes[root] += a.dot(b.cross(c));
            lumps.six_scale[root] += spread(a, b, c);
            true
        });
        if cancelled {
            return None;
        }
        let (mut flat, mut six_volumes) = (false, 0.0f64);
        for (index, parent) in lumps.parent.iter().enumerate() {
            if *parent as usize == index {
                flat |= lumps.six_volumes[index].abs() <= FLAT * lumps.six_scale[index];
                six_volumes += lumps.six_volumes[index];
            }
        }
        Some(Some((flat, six_volumes)))
    }

    /// 控えのために確保している量（バイト）。
    pub fn reserved_bytes(&self) -> usize {
        self.keys.capacity() * KEY_BYTES
    }

    /// 1回の走査。`pass` 番目の組の鍵を控えに集める。
    fn sweep(
        &mut self,
        visit: &dyn Fn(&mut Sink<'_>),
        (pass, passes): (u64, u64),
        counting: bool,
        visited: &mut u64,
        expected: u64,
        keep_going: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Sweep {
        let mut out = Sweep::default();
        // 控えは、確保した分しか使わない（走査の途中で確保し直さない）。
        let capacity = self.keys.capacity();
        let keys = &mut self.keys;
        keys.clear();
        visit(&mut |face| {
            *visited += 1;
            if visited.is_multiple_of(ASK_EVERY) && !keep_going(*visited, expected) {
                out.cancelled = true;
                return false;
            }
            out.triangles += 1;
            let Some((points, [a, b, c])) =
                face.and_then(|points| Some((points, solid_corners(points)?)))
            else {
                out.degenerate += 1;
                return true;
            };
            let base = *out.base.get_or_insert(a);
            let (a, b, c) = (a - base, b - base, c - base);
            out.six_volumes += a.dot(b.cross(c));
            out.six_scale += spread(a, b, c);
            if out.overflow {
                // 入りきらないと分かった後は、数と体積だけを最後まで数える。
                return true;
            }
            let [a, b, c] = points.map(bits);
            for key in [
                edge_key(a, b),
                edge_key(b, c),
                edge_key(c, a),
                face_key([a, b, c]),
            ] {
                if ((key >> 64) as u64) % passes != pass {
                    continue;
                }
                if keys.len() == capacity {
                    squeeze(keys);
                    // 詰めても 16 分の 1 も空かないなら、この組は入りきらない。
                    // 最初の走査なら、数と体積のために最後まで回る。
                    if keys.len() > capacity - capacity / 16 {
                        out.overflow = true;
                        return counting;
                    }
                }
                keys.push(key);
            }
            true
        });
        out
    }

    /// 部品1つぶんの三角形を調べる。`visit` は、呼ぶたびに同じ三角形を同じ順で渡す。
    /// `triangles` は三角形の数の見込み（控えの大きさを決める。少なく言っても結果は変わらない）。
    /// `keep_going` には、渡された三角形の延べの数と、その見込みを渡す。偽が返ったら `None`。
    pub fn inspect(
        &mut self,
        triangles: u64,
        visit: &dyn Fn(&mut Sink<'_>),
        keep_going: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Option<ShellReport> {
        // 控えは、鍵の数（三角形1枚に4件）か上限の小さい方。足りなければ、古い控えを返してから取る。
        let wanted = usize::try_from(triangles.saturating_mul(4))
            .unwrap_or(usize::MAX)
            .clamp(MIN_KEYS, self.capacity);
        if self.keys.capacity() < wanted {
            self.keys = Vec::new();
            self.keys.reserve_exact(wanted);
        }
        let mut visited = 0u64;
        let mut passes = 1u64;
        // 数と体積は、最初の走査で決まる（組の分け方によらない）。
        let mut counted: Option<Sweep> = None;
        let (mut open_edges, mut repeated_faces) = (0u64, 0u64);
        let mut pass = 0u64;
        while pass < passes {
            // 見込みには、後に続く塊の走査（2回）も入れる。入れないと、最初の走査が終わった所で
            // 見込みに届き、まだ走査が残っているのに 100% と知らせる。
            let expected = counted
                .as_ref()
                .map_or(triangles, |first| {
                    first.triangles.saturating_mul(passes + 1)
                })
                .saturating_add(lump_work(
                    counted.as_ref().map_or(triangles, |first| first.triangles),
                ));
            let counting = counted.is_none();
            let sweep = self.sweep(
                visit,
                (pass, passes),
                counting,
                &mut visited,
                expected,
                keep_going,
            );
            if sweep.cancelled {
                return None;
            }
            let overflow = sweep.overflow;
            let first = counted.get_or_insert(sweep);
            if overflow {
                // 組を増やして、最初の組からやり直す。組の大きさは鍵の散り方で揺れるので、
                // 8分の1か、揺れの4倍（件数の平方根の4倍）の大きい方を余裕に見る。
                // それでも入りきらなければ倍にする。
                let all = (first.triangles - first.degenerate).saturating_mul(4);
                let held = self.keys.capacity();
                let room = (held - (held / 8).max(4 * held.isqrt()).min(held / 2)) as u64;
                passes = all.div_ceil(room).max(passes.saturating_mul(2));
                (open_edges, repeated_faces, pass) = (0, 0, 0);
                continue;
            }
            self.keys.sort_unstable();
            let (open, repeated) = tally(&self.keys);
            open_edges += open;
            repeated_faces += repeated;
            pass += 1;
        }
        let first = counted.unwrap_or_default();
        let matched = open_edges == 0 && repeated_faces == 0 && first.triangles > first.degenerate;
        // 厚みと体積は、つながった塊ごとに、その塊の頂点を基準にして見る。部品全体をまとめて
        // 見ると、離れた塊の間隔が誤差の目安を押し上げ（離れた2つの立体が「厚みなし」になる）、
        // 厚みの無い板が、同じ部品の立体の体積に隠れる。辺が合わない部品では、どちらも使わない。
        let (mut flat, mut six_volumes) = (
            matched && first.six_volumes.abs() <= FLAT * first.six_scale,
            first.six_volumes,
        );
        if matched {
            // 塊の走査の進みは、ここまでの延べの数に続けて数える（終わるまで見込みに届かない）。
            let total = visited.saturating_add(lump_work(first.triangles));
            if let Some(by_lump) = self.by_lump(visit, (visited, total), keep_going)? {
                (flat, six_volumes) = by_lump;
            }
        }
        let report = ShellReport {
            triangles: first.triangles,
            degenerate: first.degenerate,
            open_edges,
            repeated_faces,
            flat,
            volume: None,
        };
        Some(ShellReport {
            volume: report.is_closed().then_some((six_volumes / 6.0).abs()),
            ..report
        })
    }
}

/// 部品1つぶんの形状を、部品の中の座標で調べる。`prims` は描画の順。
/// `budget_bytes` は控えに使う量の上限。
pub fn inspect(prims: &[&Primitive], budget_bytes: usize) -> ShellReport {
    let triangles = prims
        .iter()
        .map(|prim| (prim.indices.len() / 3) as u64)
        .sum();
    Inspector::new(budget_bytes)
        .inspect(triangles, &|sink| visit(prims, sink), &mut |_, _| true)
        .unwrap_or(ShellReport {
            triangles: 0,
            degenerate: 0,
            open_edges: 0,
            repeated_faces: 0,
            flat: false,
            volume: None,
        })
}

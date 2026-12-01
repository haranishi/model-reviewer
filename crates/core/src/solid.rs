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
//! - 65,536 枚ごとに「続けるか」を聞く。偽が返ればやめる。
//! - 直さない。調べるだけ。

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
    /// 体積の6倍（最初の頂点を基準にした四面体の符号つき体積の和）と、その大きさの目安
    /// （基準からの3辺の長さの積の和）。基準を形の上に置くので、原点から遠くても桁が落ちない。
    six_volumes: f64,
    six_scale: f64,
    base: Option<DVec3>,
    /// 控えが入りきらなかった（組を増やしてやり直す）。
    overflow: bool,
    cancelled: bool,
}

/// 閉じた形の検査の道具。控えを部品の間で使い回す。
pub struct Inspector {
    keys: Vec<u128>,
    capacity: usize,
}

impl Inspector {
    /// `budget_bytes` は、控えに使う量の上限。
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            keys: Vec::new(),
            capacity: (budget_bytes / KEY_BYTES).max(MIN_KEYS),
        }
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
            out.six_scale += a.length() * b.length() * c.length();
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
            let expected = counted.as_ref().map_or(triangles, |first| {
                first.triangles.saturating_mul(passes + 1)
            });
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
        let report = ShellReport {
            triangles: first.triangles,
            degenerate: first.degenerate,
            open_edges,
            repeated_faces,
            flat: matched && first.six_volumes.abs() <= FLAT * first.six_scale,
            volume: None,
        };
        Some(ShellReport {
            volume: report
                .is_closed()
                .then_some((first.six_volumes / 6.0).abs()),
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

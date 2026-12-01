//! 閉じた形の検査と体積。部品1つぶんの形状（描画の順）を、部品の中の座標で調べる。
//!
//! 約束:
//! - 閉じているとは「向きつきの辺が、逆向きの辺と同じ数だけある」こと。辺は、頂点の番号ではなく
//!   両端の座標のビットで見分ける（面ごとに頂点を分けた図形も、STL から来た形状も同じに扱う）。
//! - 面積 0 の三角形は数えるだけで、辺には入れない（STL にも書かないため）。
//! - 使うメモリは `budget_bytes` で頭打ちにする。入りきらない形状は、辺を鍵で組に分け、
//!   何回かに分けて調べる。結果は分け方によらない。
//! - 直さない。調べるだけ。

use glam::DVec3;

use crate::scene::Primitive;

/// 作業領域の既定の上限（32 MiB）。
pub const DEFAULT_BUDGET: usize = 32 << 20;

/// 辺1本の控えの大きさ（128 ビットの鍵。下の1ビットが向き）。
const EDGE_BYTES: usize = 16;
/// 作業領域の下限（辺 64 本ぶん）。
const MIN_EDGES: usize = 64;

/// 検査の結果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellReport {
    /// 三角形の数（面積 0 も含む）。
    pub triangles: u64,
    /// 面積 0 の三角形の数。
    pub degenerate: u64,
    /// すき間のある辺の数（辺ごとの「向きの数の差」の合計）。
    pub open_edges: u64,
    /// 体積（部品の中の座標）。閉じているときだけ。
    pub volume: Option<f64>,
}

impl ShellReport {
    /// 閉じた形か（面積のある三角形があり、すき間のある辺が無い）。
    pub fn is_closed(&self) -> bool {
        self.open_edges == 0 && self.triangles > self.degenerate
    }
}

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

/// 向きつきの辺 `from → to` の鍵。上の 127 ビットは両端の座標の組（向きによらない）を縮めた値、
/// 下の1ビットは向き（小さい側から大きい側なら 0）。両端が同じなら `None`。
fn edge_key(from: [u32; 3], to: [u32; 3]) -> Option<u128> {
    if from == to {
        return None;
    }
    let (a, b, dir) = if from < to {
        (from, to, 0u128)
    } else {
        (to, from, 1u128)
    };
    let x = u64::from(a[0]) | (u64::from(a[1]) << 32);
    let y = u64::from(a[2]) | (u64::from(b[0]) << 32);
    let z = u64::from(b[1]) | (u64::from(b[2]) << 32);
    // 作りの違う 64 ビットの値を2つ並べる。両方が同時にぶつからない限り、別の辺は別の鍵になる。
    let hi = mix(mix(mix(x ^ 0x9e37_79b9_7f4a_7c15) ^ y) ^ z);
    let lo = mix(mix(mix(z ^ 0xd6e8_feb8_6659_fd93).rotate_left(17) ^ x) ^ y.rotate_left(31));
    Some((((u128::from(hi) << 64) | u128::from(lo)) & !1) | dir)
}

/// 三角形の3点（座標）。番号が範囲の外なら `None`。
fn corners(prim: &Primitive, tri: &[u32]) -> Option<[[f32; 3]; 3]> {
    let at = |i: u32| prim.vertices.get(i as usize).map(|v| v.position);
    Some([at(tri[0])?, at(tri[1])?, at(tri[2])?])
}

/// 面積のある三角形なら、3点を倍精度で返す。
fn solid_corners(points: [[f32; 3]; 3]) -> Option<[DVec3; 3]> {
    let [a, b, c] = points.map(|p| DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
    let cross = (b - a).cross(c - a);
    (cross.length_squared() > 0.0 && cross.is_finite()).then_some([a, b, c])
}

/// 面積のある三角形を順に渡す。
fn for_each_solid(
    prims: &[&Primitive],
    mut f: impl FnMut([[f32; 3]; 3], [DVec3; 3]),
) -> (u64, u64) {
    let (mut triangles, mut degenerate) = (0u64, 0u64);
    for prim in prims {
        for tri in prim.indices.as_chunks::<3>().0 {
            triangles += 1;
            match corners(prim, tri).and_then(|points| Some((points, solid_corners(points)?))) {
                Some((points, solid)) => f(points, solid),
                None => degenerate += 1,
            }
        }
    }
    (triangles, degenerate)
}

/// 整列した鍵の並びから、すき間のある辺の数を数える。
fn open_in(sorted: &[u128]) -> u64 {
    let mut open = 0u64;
    let mut index = 0;
    while index < sorted.len() {
        let edge = sorted[index] >> 1;
        let (mut forward, mut backward) = (0u64, 0u64);
        while index < sorted.len() && sorted[index] >> 1 == edge {
            if sorted[index] & 1 == 0 {
                forward += 1;
            } else {
                backward += 1;
            }
            index += 1;
        }
        open += forward.abs_diff(backward);
    }
    open
}

/// 部品1つぶんの形状を調べる。`prims` は描画の順。`budget_bytes` は辺の控えに使う量の上限。
pub fn inspect(prims: &[&Primitive], budget_bytes: usize) -> ShellReport {
    // 1回目: 数と体積（原点からの四面体の符号つき体積の和）。
    let mut six_volumes = 0.0f64;
    let (triangles, degenerate) = for_each_solid(prims, |_, [a, b, c]| {
        six_volumes += a.dot(b.cross(c));
    });
    let edges = (triangles - degenerate).saturating_mul(3);
    let capacity = (budget_bytes / EDGE_BYTES).max(MIN_EDGES);
    // 組の大きさは鍵の散り方で少し揺れるので、8分の1の余裕を見て分ける。
    let room = (capacity - capacity / 8) as u64;
    let passes = edges.div_ceil(room).max(1);
    let mut keys: Vec<u128> = Vec::with_capacity(capacity.min(edges as usize));
    let mut open_edges = 0u64;
    for pass in 0..passes {
        keys.clear();
        for_each_solid(prims, |points, _| {
            let [a, b, c] = points.map(bits);
            for (from, to) in [(a, b), (b, c), (c, a)] {
                if let Some(key) = edge_key(from, to)
                    && ((key >> 64) as u64) % passes == pass
                {
                    keys.push(key);
                }
            }
        });
        keys.sort_unstable();
        open_edges += open_in(&keys);
    }
    let closed = open_edges == 0 && triangles > degenerate;
    ShellReport {
        triangles,
        degenerate,
        open_edges,
        volume: closed.then_some((six_volumes / 6.0).abs()),
    }
}

//! バイナリ STL を書く。三角形の列を受け取り、座標を換算して 50 バイトずつ並べる。
//! 文書も画面も知らない。
//!
//! 約束:
//! - 書く座標は「上の向きの回転の逆 × ワールドの座標 ÷ 単位のメートル数」。回転と倍率は、読み込みと
//!   同じ `UpAxis::rotation` と `UnitLabel::meters` を使う。倍精度で計算し、最後に1回だけ丸める。
//! - 面の向きは、書く座標の3点から計算する。ワールド行列が鏡写しなら、2点目と3点目を入れ替える。
//! - 面積 0 の三角形は書かない。三角形の数は、書き終えてからヘッダの後ろへ書き戻す。
//! - 同じ入力からは同じバイト列になる。ヘッダは決まった文字と 0 だけで、日時やパスを入れない。

use std::io::{Seek, SeekFrom, Write};

use glam::{Affine3A, DAffine3, DMat3, DVec3, Vec3};
use model_reviewer_core::math::Aabb;
use model_reviewer_core::scene::Primitive;
use model_reviewer_core::solid::{self, Inspector, ShellReport};
use model_reviewer_core::units::{UnitLabel, UpAxis};

use crate::detect::{BINARY_MIN_BYTES, BINARY_TRIANGLE_BYTES};
use crate::{COORD_LIMIT, StlWriteError};

/// ヘッダの長さ。
const HEADER_BYTES: usize = 80;
/// 何枚ごとに進み具合を知らせるか。
const PROGRESS_EVERY: u64 = 1 << 16;
/// まとめて書く量（三角形の数）。
const CHUNK_TRIANGLES: usize = 1 << 12;

/// 書くときの単位と上の向き。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StlWriteOptions {
    pub unit: UnitLabel,
    pub up: UpAxis,
}

/// 書く部品1つ。`prims` は描画の順。
#[derive(Clone, Debug)]
pub struct StlPart<'a> {
    pub world: Affine3A,
    pub prims: Vec<&'a Primitive>,
}

/// 書いた結果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StlWritten {
    /// 書いた三角形の数。
    pub triangles: u64,
    /// 形状の時点で面積 0 だったので省いた数。
    pub degenerate: u64,
    /// 座標の丸めで面積 0 になったので省いた数。
    pub collapsed: u64,
    /// 書いた座標での外形。
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// 三角形 `triangles` 枚のファイルの長さ（`84 + 50 × 数`）。
pub fn file_len(triangles: u64) -> u64 {
    BINARY_MIN_BYTES as u64 + BINARY_TRIANGLE_BYTES * triangles
}

fn unit_name(unit: UnitLabel) -> &'static str {
    match unit {
        UnitLabel::M => "m",
        UnitLabel::Cm => "cm",
        UnitLabel::Mm => "mm",
    }
}

fn up_name(up: UpAxis) -> &'static str {
    match up {
        UpAxis::Z => "Z",
        UpAxis::Y => "Y",
    }
}

/// ヘッダの 80 バイト。`model-reviewer binary STL UNITS=mm UP=Z` と 0 の詰め物。
/// 先頭を `solid` で始めない（ASCII と取り違えられる）。
pub fn header(options: &StlWriteOptions) -> [u8; HEADER_BYTES] {
    let text = format!(
        "model-reviewer binary STL UNITS={} UP={}",
        unit_name(options.unit),
        up_name(options.up)
    );
    let mut out = [0u8; HEADER_BYTES];
    out[..text.len()].copy_from_slice(text.as_bytes());
    out
}

/// ワールドの座標から、書く座標へ（倍精度）。
fn to_file(world: &Affine3A, options: &StlWriteOptions) -> DAffine3 {
    let rotation = DMat3::from_cols_array(&options.up.rotation().to_cols_array().map(f64::from));
    // 回転の逆は転置。倍率は 1 ÷ メートル数（1・100・1000 になる）。
    let back = rotation.transpose() * (1.0 / options.unit.meters());
    DAffine3::from_mat3(back) * DAffine3::from_cols_array(&world.to_cols_array().map(f64::from))
}

/// 書く前の確かめ。形状の外形の8つの角を書く座標に直し、有限で、読み込みの上限に収まることを見る
/// （頂点は外形の中にあるので、角が収まれば全部が収まる）。返すのは、元の三角形の数。
pub fn survey(parts: &[StlPart<'_>], options: &StlWriteOptions) -> Result<u64, StlWriteError> {
    survey_inner(parts, options, &mut || true)
}

/// 頂点を読む確かめで、何点ごとに「やめる」を聞くか。
const SURVEY_ASK_EVERY: usize = 1 << 16;

fn survey_inner(
    parts: &[StlPart<'_>],
    options: &StlWriteOptions,
    keep_going: &mut dyn FnMut() -> bool,
) -> Result<u64, StlWriteError> {
    let mut triangles = 0u64;
    let mut prims_seen = 0u64;
    for (index, part) in parts.iter().enumerate() {
        if index % 4096 == 0 && !keep_going() {
            return Err(StlWriteError::Cancelled);
        }
        let matrix = to_file(&part.world, options);
        if !matrix.is_finite() {
            return Err(StlWriteError::CoordOutOfRange);
        }
        for prim in &part.prims {
            // 描画の多い部品1つでも、途中で「やめる」を聞く（部品の切れ目だけでは聞けない）。
            prims_seen += 1;
            if prims_seen.is_multiple_of(4096) && !keep_going() {
                return Err(StlWriteError::Cancelled);
            }
            triangles += (prim.indices.len() / 3) as u64;
            let bounds: Aabb = prim.local_aabb;
            if bounds.is_empty() {
                continue;
            }
            let fits = |point: DVec3| {
                let point = matrix.transform_point3(point);
                point.is_finite() && point.abs().max_element() <= f64::from(COORD_LIMIT)
            };
            let corners_fit = (0..8u8).all(|corner| {
                let pick = |bit: u8, axis: usize| {
                    f64::from(if corner & bit == 0 {
                        bounds.min[axis]
                    } else {
                        bounds.max[axis]
                    })
                };
                fits(DVec3::new(pick(1, 0), pick(2, 1), pick(4, 2)))
            });
            // 回した箱の角は、どの頂点よりも外へ出ることがある。角が越えたときだけ、本当の
            // 頂点を確かめる（ふつうは角で済むので、頂点の数に比例する時間は掛からない）。
            // 見るのは面が使う頂点だけ（描画に使わない頂点は、書かないので確かめない）。
            if !corners_fit {
                for (count, position) in prim.used_positions().enumerate() {
                    if count % SURVEY_ASK_EVERY == 0 && !keep_going() {
                        return Err(StlWriteError::Cancelled);
                    }
                    if !fits(double(position)) {
                        return Err(StlWriteError::CoordOutOfRange);
                    }
                }
            }
        }
    }
    if triangles > MAX_TRIANGLES {
        return Err(StlWriteError::TooManyTriangles);
    }
    Ok(triangles)
}

/// 1つのファイルに書く三角形の数の上限。読み込みは、頂点の番号（三角形の数 × 3）が 32 ビットに
/// 収まるファイルだけを開くので、書く側も同じ所で断る。
pub const MAX_TRIANGLES: u64 = (u32::MAX / 3) as u64;

fn double(p: [f32; 3]) -> DVec3 {
    DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}

fn has_area(a: DVec3, b: DVec3, c: DVec3) -> Option<DVec3> {
    let cross = (b - a).cross(c - a);
    let length = cross.length();
    (length > 0.0 && length.is_finite()).then(|| cross / length)
}

/// 三角形1枚を書く座標に直した結果。
enum Face {
    /// 形状の時点で面積が無い（番号が範囲の外のものを含む）。
    Degenerate,
    /// 座標の丸めで面積が無くなった。
    Collapsed,
    /// 書く座標が有限でない。
    OutOfRange,
    /// 書く3点（丸めた後）と、その3点から出した向き。
    Solid { points: [Vec3; 3], normal: DVec3 },
}

/// 部品1つを書く座標へ移す計算。書く処理と閉じた形の検査が、同じものを使う。
struct PartMap {
    matrix: DAffine3,
    mirrored: bool,
}

impl PartMap {
    fn new(part: &StlPart<'_>, options: &StlWriteOptions) -> Self {
        Self {
            matrix: to_file(&part.world, options),
            // 符号は倍精度で見る（単精度では、小さな倍率の行列式が 0 に丸まり、鏡写しを見落とす）。
            mirrored: glam::DMat3::from_cols_array(
                &glam::Mat3::from(part.world.matrix3)
                    .to_cols_array()
                    .map(f64::from),
            )
            .determinant()
                < 0.0,
        }
    }

    fn face(&self, prim: &Primitive, tri: &[u32; 3]) -> Face {
        let at = |i: u32| prim.vertices.get(i as usize).map(|v| double(v.position));
        let (Some(a), Some(b), Some(c)) = (at(tri[0]), at(tri[1]), at(tri[2])) else {
            return Face::Degenerate;
        };
        if has_area(a, b, c).is_none() {
            return Face::Degenerate;
        }
        let (b, c) = if self.mirrored { (c, b) } else { (b, c) };
        // 最後に1回だけ単精度へ丸める。
        let points = [a, b, c].map(|p| self.matrix.transform_point3(p).as_vec3());
        if points.iter().any(|p| !p.is_finite()) {
            return Face::OutOfRange;
        }
        let [fa, fb, fc] = points.map(|p| p.as_dvec3());
        match has_area(fa, fb, fc) {
            Some(normal) => Face::Solid { points, normal },
            None => Face::Collapsed,
        }
    }
}

/// 部品1つを、書く座標で調べる。丸めた後の座標を使い、書かない三角形は辺に入れないので、
/// 結果は書いたファイルの中のこの部品と合う。`keep_going` が偽を返したら `None`。
pub fn inspect_part(
    part: &StlPart<'_>,
    options: &StlWriteOptions,
    inspector: &mut Inspector,
    keep_going: &mut dyn FnMut(u64, u64) -> bool,
) -> Option<ShellReport> {
    let map = PartMap::new(part, options);
    let triangles = part
        .prims
        .iter()
        .map(|prim| (prim.indices.len() / 3) as u64)
        .sum();
    let visit = |sink: &mut solid::Sink<'_>| {
        for prim in &part.prims {
            for tri in prim.indices.as_chunks::<3>().0 {
                let face = match map.face(prim, tri) {
                    Face::Solid { points, .. } => Some(points.map(|p| p.to_array())),
                    _ => None,
                };
                if !sink(face) {
                    return;
                }
            }
        }
    };
    inspector.inspect(triangles, &visit, keep_going)
}

/// 直前に調べた部品の控え。同じ形状を平行に並べたモデル（部品10万個の見本）で、辺と面の照合を
/// 部品ごとに繰り返さないために使う。
///
/// 使い回すのは、次の全部が成り立つときだけ。
/// - 形状の並びが同じ（同じ `Primitive` を、同じ順で）。鏡写しかどうかも同じ。
/// - 丸めた後の頂点の全部が、直前の部品の対応する頂点から、厳密に同じ変位だけずれている
///   （引き算に丸めが入らないことも確かめる）。
///
/// このとき、頂点どうしの「同じ場所か」と、辺・面の差（倍精度）がどれも直前の部品と等しいので、
/// 書く面・合わない辺・重なった面・体積が同じになる。遠い位置で頂点が重なる・面がつぶれる
/// 入力は、変位がそろわないので使い回さない。覚える頂点の数には上限がある。
pub struct ShellCache<'a> {
    prims: Vec<&'a Primitive>,
    mirrored: bool,
    points: Vec<Vec3>,
    spare: Vec<Vec3>,
    report: Option<ShellReport>,
    limit: usize,
    reused: u64,
}

impl ShellCache<'_> {
    /// 覚える頂点の数の上限の既定（1点 12 バイト。控えを2つ持つので、約 1.5 MiB）。
    pub const DEFAULT_VERTICES: usize = 1 << 16;

    /// `limit` は、覚える頂点の数の上限。これより頂点の多い部品は、毎回調べる。
    pub fn new(limit: usize) -> Self {
        Self {
            prims: Vec::new(),
            mirrored: false,
            points: Vec::new(),
            spare: Vec::new(),
            report: None,
            limit,
            reused: 0,
        }
    }

    /// 結果を使い回した回数。
    pub fn reused(&self) -> u64 {
        self.reused
    }
}

/// `now` の全部の点が、`prev` の対応する点から厳密に同じ変位にあるか。引き算は倍精度で行い、
/// 丸めが入った（誤差の項が 0 でない）ときは「違う」とする。
fn same_shift(prev: &[Vec3], now: &[Vec3]) -> bool {
    if prev.len() != now.len() {
        return false;
    }
    let mut shift: Option<[f64; 3]> = None;
    for (p, q) in prev.iter().zip(now) {
        let mut own = [0.0f64; 3];
        for axis in 0..3 {
            let (a, b) = (f64::from(q[axis]), -f64::from(p[axis]));
            // 誤差の出ない和（TwoSum）。`err` が 0 なら `sum` は正確な差。
            let sum = a + b;
            let bb = sum - a;
            let err = (a - (sum - bb)) + (b - bb);
            if !sum.is_finite() || err != 0.0 {
                return false;
            }
            own[axis] = sum;
        }
        match shift {
            None => shift = Some(own),
            Some(first) if first == own => {}
            Some(_) => return false,
        }
    }
    true
}

/// `inspect_part` と同じ結果を返す。直前の部品と、形状の並びが同じで、丸めた後の頂点が厳密に
/// 同じ変位にあるときは、調べ直さずに直前の結果を返す（`ShellCache` の説明のとおり）。
pub fn inspect_part_cached<'a>(
    part: &StlPart<'a>,
    options: &StlWriteOptions,
    inspector: &mut Inspector,
    cache: &mut ShellCache<'a>,
    keep_going: &mut dyn FnMut(u64, u64) -> bool,
) -> Option<ShellReport> {
    let vertices: usize = part.prims.iter().map(|prim| prim.vertices.len()).sum();
    if vertices > cache.limit {
        cache.report = None;
        return inspect_part(part, options, inspector, keep_going);
    }
    let map = PartMap::new(part, options);
    // 書くときと同じ計算（倍精度で移し、最後に1回だけ丸める）で、全部の頂点を移す。
    let mut points = std::mem::take(&mut cache.spare);
    points.clear();
    points.reserve(vertices);
    for prim in &part.prims {
        points.extend(
            prim.vertices
                .iter()
                .map(|v| map.matrix.transform_point3(double(v.position)).as_vec3()),
        );
    }
    let same_shape = cache.report.is_some()
        && cache.mirrored == map.mirrored
        && cache.prims.len() == part.prims.len()
        && cache
            .prims
            .iter()
            .zip(&part.prims)
            .all(|(a, b)| std::ptr::eq(*a, *b));
    let hit = same_shape && same_shift(&cache.points, &points);
    let report = if hit {
        cache.reused += 1;
        cache.report
    } else {
        inspect_part(part, options, inspector, keep_going)
    };
    // 次の部品は、この部品と比べる（並んだ部品は、隣どうしで丸め方がそろいやすい）。
    cache.spare = std::mem::replace(&mut cache.points, points);
    if !hit {
        cache.prims.clear();
        cache.prims.extend(part.prims.iter().copied());
        cache.mirrored = map.mirrored;
        cache.report = report;
    }
    report
}

/// `survey` を済ませた印。`write_surveyed` が、同じ確かめをもう一度しないために受け取る。
#[derive(Clone, Copy, Debug)]
pub struct Surveyed(());

/// `survey` と同じ確かめ。部品ごとに `keep_going` を呼び、偽が返ったらやめる（`Cancelled`）。
/// 返すのは、元の三角形の数と、確かめを済ませた印。
pub fn survey_with(
    parts: &[StlPart<'_>],
    options: &StlWriteOptions,
    keep_going: &mut dyn FnMut() -> bool,
) -> Result<(u64, Surveyed), StlWriteError> {
    let triangles = survey_inner(parts, options, keep_going)?;
    Ok((triangles, Surveyed(())))
}

/// `parts` の三角形を、部品の順・描画の順・三角形の順に書く。`progress` には済んだ元の三角形の数を
/// 渡し、偽が返ったらやめる（`Cancelled`）。書いた三角形が無ければ `NoTriangles`。
/// 途中で誤りになったときの `out` の中身は決めない（呼ぶ側が一時ファイルを捨てる）。
pub fn write_stl<W: Write + Seek>(
    out: &mut W,
    parts: &[StlPart<'_>],
    options: &StlWriteOptions,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<StlWritten, StlWriteError> {
    survey(parts, options)?;
    write_surveyed(out, parts, options, Surveyed(()), progress)
}

/// `write_stl` から、書く前の確かめを抜いたもの。同じ `parts` と `options` で `survey_with` を
/// 済ませた呼び出し側が使う（頂点を読む確かめを2回しない）。
pub fn write_surveyed<W: Write + Seek>(
    out: &mut W,
    parts: &[StlPart<'_>],
    options: &StlWriteOptions,
    _surveyed: Surveyed,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<StlWritten, StlWriteError> {
    let start = out.stream_position()?;
    out.write_all(&header(options))?;
    out.write_all(&0u32.to_le_bytes())?;

    let record = BINARY_TRIANGLE_BYTES as usize;
    let mut chunk: Vec<u8> = Vec::with_capacity(CHUNK_TRIANGLES * record);
    let (mut written, mut degenerate, mut collapsed, mut done) = (0u64, 0u64, 0u64, 0u64);
    let mut bounds = Aabb::empty();
    for part in parts {
        let map = PartMap::new(part, options);
        for prim in &part.prims {
            for tri in prim.indices.as_chunks::<3>().0 {
                done += 1;
                if done % PROGRESS_EVERY == 0 && !progress(done) {
                    return Err(StlWriteError::Cancelled);
                }
                let (points, normal) = match map.face(prim, tri) {
                    Face::Solid { points, normal } => (points, normal),
                    Face::Degenerate => {
                        degenerate += 1;
                        continue;
                    }
                    Face::Collapsed => {
                        collapsed += 1;
                        continue;
                    }
                    Face::OutOfRange => return Err(StlWriteError::CoordOutOfRange),
                };
                if written == MAX_TRIANGLES {
                    return Err(StlWriteError::TooManyTriangles);
                }
                for value in normal.as_vec3().to_array() {
                    chunk.extend_from_slice(&value.to_le_bytes());
                }
                for point in points {
                    bounds.min = bounds.min.min(point);
                    bounds.max = bounds.max.max(point);
                    for value in point.to_array() {
                        chunk.extend_from_slice(&value.to_le_bytes());
                    }
                }
                chunk.extend_from_slice(&[0, 0]);
                written += 1;
                if chunk.len() >= CHUNK_TRIANGLES * record {
                    out.write_all(&chunk)?;
                    chunk.clear();
                }
            }
        }
    }
    out.write_all(&chunk)?;
    if written == 0 {
        return Err(StlWriteError::NoTriangles);
    }
    // 省いた後の数を、ヘッダの後ろへ書き戻す。
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(start + HEADER_BYTES as u64))?;
    out.write_all(&(written as u32).to_le_bytes())?;
    out.seek(SeekFrom::Start(end))?;
    out.flush()?;
    progress(done);
    Ok(StlWritten {
        triangles: written,
        degenerate,
        collapsed,
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
    })
}

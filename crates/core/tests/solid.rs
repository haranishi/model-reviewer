//! 閉じた形の検査（`core::solid`）。足す図形と、手で組んだ小さな形状で確かめる。

use glam::Vec3;
use model_reviewer_core::math::Aabb;
use model_reviewer_core::scene::{Primitive, Vertex};
use model_reviewer_core::shapes::{self, ShapeKind};
use model_reviewer_core::solid::{DEFAULT_BUDGET, ShellReport, inspect};

fn prim(positions: &[[f32; 3]], indices: &[u32]) -> Primitive {
    let mut local_aabb = Aabb::empty();
    for p in positions {
        local_aabb.min = local_aabb.min.min(Vec3::from_array(*p));
        local_aabb.max = local_aabb.max.max(Vec3::from_array(*p));
    }
    Primitive {
        vertices: positions
            .iter()
            .map(|p| Vertex {
                position: *p,
                normal: [0.0, 1.0, 0.0],
            })
            .collect(),
        indices: indices.to_vec(),
        local_aabb,
        has_normals: false,
    }
}

fn check(prims: &[&Primitive]) -> ShellReport {
    inspect(prims, DEFAULT_BUDGET)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs())
}

/// 三角形を1枚抜く。
fn without_triangle(source: &Primitive, at: usize) -> Primitive {
    let mut out = source.clone();
    out.indices.drain(at * 3..at * 3 + 3);
    out
}

#[test]
fn shapes_are_closed_and_plane_is_open() {
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let report = check(&[&cube]);
    assert_eq!(
        (report.triangles, report.degenerate, report.open_edges),
        (12, 0, 0)
    );
    assert!(report.is_closed());
    assert!(close(report.volume.unwrap(), 8.0, 1.0e-6));

    // 円柱は 32 角形の柱。体積は、底の多角形の面積 × 高さ。
    let cylinder = shapes::build(ShapeKind::Cylinder, 2.0);
    let report = check(&[&cylinder]);
    assert!(report.is_closed(), "{report:?}");
    let base = 16.0 * (std::f64::consts::PI / 16.0).sin();
    assert!(
        close(report.volume.unwrap(), base * 2.0, 1.0e-5),
        "{report:?}"
    );

    // 球は多角形の分だけ小さい（経度 32・緯度 16 で、式の値の 95% より大きい）。
    let sphere = shapes::build(ShapeKind::Sphere, 2.0);
    let report = check(&[&sphere]);
    assert!(report.is_closed(), "{report:?}");
    let exact = 4.0 / 3.0 * std::f64::consts::PI;
    let volume = report.volume.unwrap();
    assert!(volume < exact && volume > 0.95 * exact, "{volume}");

    // 平面は開いている。外の辺4本にすき間がある（対角の辺は打ち消し合う）。
    let plane = shapes::build(ShapeKind::Plane, 2.0);
    let report = check(&[&plane]);
    assert_eq!((report.triangles, report.open_edges), (2, 4));
    assert!(!report.is_closed());
    assert_eq!(report.volume, None);
}

#[test]
fn removing_one_triangle_leaves_three_open_edges() {
    for kind in [ShapeKind::Cube, ShapeKind::Sphere, ShapeKind::Cylinder] {
        let whole = shapes::build(kind, 1.0);
        let count = whole.indices.len() / 3;
        for at in [0, count / 2, count - 1] {
            let holed = without_triangle(&whole, at);
            let report = check(&[&holed]);
            assert_eq!(report.open_edges, 3, "{kind:?} {at}");
            assert!(!report.is_closed());
            assert_eq!(report.volume, None);
        }
    }
}

#[test]
fn split_by_material_is_closed_together() {
    // 立方体の三角形を、材質ごとの2つの形状に分ける（頂点の表は別々）。
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let mut first = cube.clone();
    first.indices.truncate(18);
    let mut second = cube.clone();
    second.indices.drain(..18);
    assert!(!check(&[&first]).is_closed());
    assert!(!check(&[&second]).is_closed());
    let together = check(&[&first, &second]);
    assert!(together.is_closed(), "{together:?}");
    assert_eq!(together.triangles, 12);
    assert!(close(together.volume.unwrap(), 8.0, 1.0e-6));
    // 描画の順を入れ替えても同じ。
    assert_eq!(check(&[&second, &first]).open_edges, 0);
}

#[test]
fn small_budget_gives_the_same_report() {
    let sphere = shapes::build(ShapeKind::Sphere, 3.0);
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let holed = without_triangle(&sphere, 100);
    let cases: [Vec<&Primitive>; 4] = [
        vec![&sphere],
        vec![&holed],
        vec![&sphere, &cube],
        vec![&holed, &cube, &holed],
    ];
    for (index, prims) in cases.iter().enumerate() {
        let full = inspect(prims, DEFAULT_BUDGET);
        // 辺 64 本ぶん（下限）から、少しずつ広げる。組の分け方が変わっても結果は同じ。
        for budget in [0, 1, 1024, 4096, 40_000, 1 << 20] {
            assert_eq!(inspect(prims, budget), full, "{index} {budget}");
        }
    }
    assert_eq!(inspect(&[&holed], 0).open_edges, 3);
    // 同じ穴あきの球を2つ重ねると、すき間は2倍。
    assert_eq!(inspect(&[&holed, &holed], 1024).open_edges, 6);
}

#[test]
fn zero_area_triangles_are_counted_and_left_out() {
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let mut with_slivers = cube.clone();
    let base = with_slivers.vertices.len() as u32;
    for position in [[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [7.0, 0.0, 0.0]] {
        with_slivers.vertices.push(Vertex {
            position,
            normal: [0.0, 1.0, 0.0],
        });
    }
    // 同じ頂点を2回使う三角形、一直線の三角形、番号が範囲の外の三角形。
    with_slivers.indices.extend([0, 0, 1]);
    with_slivers.indices.extend([base, base + 1, base + 2]);
    with_slivers.indices.extend([0, 1, 9999]);
    let report = check(&[&with_slivers]);
    assert_eq!((report.triangles, report.degenerate), (15, 3));
    assert!(report.is_closed());
    assert!(close(report.volume.unwrap(), 8.0, 1.0e-6));

    // 面積 0 だけの形状は、閉じていない。
    let only = prim(&[[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]], &[0, 1, 2]);
    let report = check(&[&only]);
    assert_eq!(
        (report.triangles, report.degenerate, report.open_edges),
        (1, 1, 0)
    );
    assert!(!report.is_closed());
    assert_eq!(report.volume, None);
    // 何も無い。
    let report = check(&[]);
    assert_eq!(report.triangles, 0);
    assert!(!report.is_closed());
}

#[test]
fn winding_and_signed_zero() {
    // 三角形1枚の向きが逆だと、3本の辺で向きが合わない（1本につき差が2）。
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let mut flipped = cube.clone();
    flipped.indices.swap(1, 2);
    let report = check(&[&flipped]);
    assert_eq!(report.open_edges, 6);
    assert!(!report.is_closed());

    // 全部が裏返っていても閉じている。体積は正の値で出す。
    let mut inside_out = cube.clone();
    for tri in inside_out.indices.as_chunks_mut::<3>().0 {
        tri.swap(1, 2);
    }
    let report = check(&[&inside_out]);
    assert!(report.is_closed());
    assert!(close(report.volume.unwrap(), 8.0, 1.0e-6));

    // 面ごとに頂点を分けた四面体。同じ場所の 0 と −0 は、同じ頂点として扱う。
    let (o, x, y, z) = (
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    );
    let (no, ny) = ([-0.0, -0.0, -0.0], [-0.0, 1.0, -0.0]);
    let tetra = prim(
        &[o, y, x, no, x, z, o, z, ny, x, y, z],
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    );
    let report = check(&[&tetra]);
    assert!(report.is_closed(), "{report:?}");
    assert!(close(report.volume.unwrap(), 1.0 / 6.0, 1.0e-12));
}

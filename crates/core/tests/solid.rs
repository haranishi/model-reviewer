//! 閉じた形の検査（`core::solid`）。足す図形と、手で組んだ小さな形状で確かめる。

use glam::Vec3;
use model_reviewer_core::math::Aabb;
use model_reviewer_core::scene::{Primitive, Vertex};
use model_reviewer_core::shapes::{self, ShapeKind};
use model_reviewer_core::solid::{DEFAULT_BUDGET, Inspector, ShellReport, inspect, visit};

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
        // 鍵 64 件ぶん（下限）から、少しずつ広げる。組の分け方が変わっても結果は同じ。
        for budget in [0, 2048, 4096, 40_000, 1 << 20] {
            assert_eq!(inspect(prims, budget), full, "{index} {budget}");
        }
    }
    assert_eq!(inspect(&[&holed], 0).open_edges, 3);
}

/// 立方体を `offset` だけずらした写し。
fn moved(source: &Primitive, offset: [f32; 3]) -> Primitive {
    let mut out = source.clone();
    for vertex in &mut out.vertices {
        for (value, by) in vertex.position.iter_mut().zip(offset) {
            *value += by;
        }
    }
    out
}

/// 直交する3辺が `x`・`y`・`z` の四面体（外向き）。頂点は `corner` から。
fn tetra(corner: [f32; 3], [x, y, z]: [f32; 3]) -> Primitive {
    let [cx, cy, cz] = corner;
    prim(
        &[corner, [cx + x, cy, cz], [cx, cy + y, cz], [cx, cy, cz + z]],
        &[0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3],
    )
}

/// 厚みと体積は、つながった塊ごとに、その塊の中の座標で見る。
#[test]
fn thickness_and_volume_are_judged_for_each_connected_lump() {
    // 同じ四面体を、原点と 1,000 km 先に置く。間隔が誤差の目安を押し上げない
    // （直す前は、最初の頂点からの距離で目安を作り、「厚みなし」と答えた）。
    let (near, far) = (
        tetra([0.0; 3], [1.0; 3]),
        tetra([1.0e6, 0.0, 0.0], [1.0; 3]),
    );
    let report = check(&[&near, &far]);
    assert!(report.is_closed() && !report.flat, "{report:?}");
    assert!(
        close(report.volume.unwrap(), 2.0 / 6.0, 1.0e-9),
        "{report:?}"
    );

    // 表と裏で対角線を変えた厚みの無い板は、同じ部品の四面体の体積に隠れない。
    let square = [
        [3.0, 5.0, 0.0],
        [4.0, 5.0, 0.0],
        [4.0, 5.0, 1.0],
        [3.0, 5.0, 1.0],
    ];
    let sheet = prim(&square, &[0, 1, 2, 0, 2, 3, 1, 0, 3, 1, 3, 2]);
    for order in [[&sheet, &near], [&near, &sheet]] {
        let report = check(&order);
        assert_eq!((report.open_edges, report.repeated_faces), (0, 0));
        assert!(report.flat && !report.is_closed(), "{report:?}");
        assert_eq!(report.volume, None);
    }

    // 板が四面体に頂点1つだけで触れていても、同じ塊にしない（辺を共有する面だけをつなぐ。
    // 直す前は頂点でつなぎ、四面体の体積が板の厚み 0 を隠して「閉じた形」と答えた）。
    let touching = square.map(|[x, y, z]| [x - 4.0, y - 5.0, z - 1.0]);
    assert_eq!(touching[2], [0.0; 3]);
    let sheet = prim(&touching, &[0, 1, 2, 0, 2, 3, 1, 0, 3, 1, 3, 2]);
    for order in [[&sheet, &near], [&near, &sheet]] {
        let report = check(&order);
        assert_eq!((report.open_edges, report.repeated_faces), (0, 0));
        assert!(report.flat && !report.is_closed(), "{report:?}");
    }

    // 細い四面体（1 m × 10 nm × 10 nm）。原点を先頭にしても、厚みがある
    // （直す前は、3辺の長さの積を目安にして「厚みなし」と答えた）。
    let thin = prim(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0e-8, 0.0],
            [1.0, 0.0, 1.0e-8],
        ],
        &[0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3],
    );
    let report = check(&[&thin]);
    assert!(report.is_closed() && !report.flat, "{report:?}");
    assert!(
        close(report.volume.unwrap(), 1.0e-16 / 6.0, 1.0e-6),
        "{report:?}"
    );

    // 控えを絞って何回かに分けて調べても、塊ごとの答えは同じ。
    let pair = [&near, &far];
    let small = Inspector::new(0)
        .inspect(8, &|sink| visit(&pair, sink), &mut |_, _| true)
        .unwrap();
    assert_eq!(small, check(&pair));
}

#[test]
fn faces_laid_on_each_other_and_crowded_edges_are_not_closed() {
    // 同じ三角形の表と裏を重ねた板。辺の向きは打ち消し合うが、閉じた形ではない。
    let plate = prim(
        &[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        &[0, 1, 2, 0, 2, 1],
    );
    let report = check(&[&plate]);
    assert_eq!((report.open_edges, report.repeated_faces), (0, 1));
    assert!(!report.is_closed());
    assert_eq!(report.volume, None);

    // 四角の表と裏を、違う対角線で貼り合わせた板。辺は合い、同じ面も無いが、厚みが無い。
    let square = [
        [3.0, 5.0, 0.0],
        [4.0, 5.0, 0.0],
        [4.0, 5.0, 1.0],
        [3.0, 5.0, 1.0],
    ];
    let sheet = prim(&square, &[0, 1, 2, 0, 2, 3, 1, 0, 3, 1, 3, 2]);
    let report = check(&[&sheet]);
    assert_eq!((report.open_edges, report.repeated_faces), (0, 0));
    assert!(report.flat && !report.is_closed(), "{report:?}");
    assert_eq!(report.volume, None);
    // 遠くに置いた小さな立方体は、厚みがある（体積は基準の頂点から計算する）。
    let far = moved(&shapes::build(ShapeKind::Cube, 0.5), [4.0e5, -4.0e5, 4.0e5]);
    let report = check(&[&far]);
    assert!(report.is_closed() && !report.flat, "{report:?}");
    assert!(close(report.volume.unwrap(), 0.125, 1.0e-9), "{report:?}");

    // 同じ立方体を2つ重ねる。どの辺にも面が4枚集まり、どの面も2枚ある。
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let report = check(&[&cube, &cube]);
    assert_eq!((report.open_edges, report.repeated_faces), (18, 12));
    assert!(!report.is_closed());

    // 辺1本だけで触れる2つの立方体。それぞれは閉じているが、触れた辺に面が4枚集まる。
    let other = moved(&cube, [2.0, 2.0, 0.0]);
    assert!(check(&[&other]).is_closed());
    let report = check(&[&cube, &other]);
    assert_eq!((report.open_edges, report.repeated_faces), (1, 0));
    assert!(!report.is_closed());
    // 作業領域を小さくしても同じ。
    for budget in [0, 1024] {
        assert_eq!(inspect(&[&cube, &other], budget), report, "{budget}");
        assert_eq!(inspect(&[&cube, &cube], budget).open_edges, 18, "{budget}");
    }
}

#[test]
fn many_copies_of_one_triangle_stay_within_the_budget() {
    // 同じ三角形を7万枚。辺の鍵は3種類しか無いので、控えは増えない。
    let mut same = prim(&[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], &[]);
    same.indices = [0, 1, 2].repeat(70_000);
    for budget in [0usize, 1024, 1 << 16] {
        let mut inspector = Inspector::new(budget);
        let report = inspector
            .inspect(70_000, &|sink| visit(&[&same], sink), &mut |_, _| true)
            .unwrap();
        assert_eq!((report.triangles, report.open_edges), (70_000, 3));
        assert_eq!(report.repeated_faces, 1);
        assert!(!report.is_closed());
        assert!(
            inspector.reserved_bytes() <= budget.max(64 * 16),
            "{budget}: {}",
            inspector.reserved_bytes()
        );
    }
    // 鍵の種類が多い形も、決めた量を超えない（組に分けて調べる）。
    let sphere = shapes::build(ShapeKind::Sphere, 3.0);
    let mut inspector = Inspector::new(2048);
    let report = inspector
        .inspect(1, &|sink| visit(&[&sphere], sink), &mut |_, _| true)
        .unwrap();
    assert!(report.is_closed(), "{report:?}");
    assert!(inspector.reserved_bytes() <= 2048);
}

#[test]
fn inspection_stops_when_told_to() {
    let mut same = prim(&[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], &[]);
    same.indices = [0, 1, 2].repeat(200_000);
    let mut asked = 0u32;
    let mut inspector = Inspector::new(DEFAULT_BUDGET);
    let report = inspector.inspect(200_000, &|sink| visit(&[&same], sink), &mut |_, _| {
        asked += 1;
        asked < 2
    });
    assert_eq!(report, None);
    // 2回目の問い合わせでやめる（20万枚を最後まで回らない）。
    assert_eq!(asked, 2);
}

/// 進み具合は、塊の走査が終わるまで見込みに届かない（直す前は、最初の走査の終わりで届き、
/// 塊の走査の間は「見込み ÷ 見込み」を知らせ続けた）。
#[test]
fn progress_stays_below_the_total_until_the_lumps_are_done() {
    // 離れた四面体 40,000 個（16万枚）。辺は 24万本で、塊の表に入りきる。
    let mut many = prim(&[], &[]);
    for index in 0..40_000u32 {
        let one = tetra([index as f32 * 2.0, 0.0, 0.0], [1.0; 3]);
        let base = many.vertices.len() as u32;
        many.vertices.extend(one.vertices.iter().cloned());
        many.indices
            .extend(one.indices.iter().map(|index| base + index));
    }
    let mut told = Vec::new();
    let mut inspector = Inspector::new(DEFAULT_BUDGET);
    let report = inspector
        .inspect(
            160_000,
            &|sink| visit(&[&many], sink),
            &mut |done, total| {
                told.push((done, total));
                true
            },
        )
        .unwrap();
    assert!(report.is_closed(), "{report:?}");
    // 最初の走査で2回、塊の走査（2回）で4回。
    assert!(told.len() >= 6, "{told:?}");
    assert!(told.iter().all(|(done, total)| done < total), "{told:?}");
    assert!(
        told.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "{told:?}"
    );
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
    // 三角形1枚の向きが逆だと、3本の辺で向きが合わない。
    let cube = shapes::build(ShapeKind::Cube, 2.0);
    let mut flipped = cube.clone();
    flipped.indices.swap(1, 2);
    let report = check(&[&flipped]);
    assert_eq!(report.open_edges, 3);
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

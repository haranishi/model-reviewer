//! STL を書く処理（`stl::write`）。書いたバイト列を、読み込みで開き直して確かめる。

use std::io::Cursor;

use glam::{Affine3A, DVec3, Quat, Vec3};
use model_reviewer_core::scene::{Model, Primitive, Vertex};
use model_reviewer_core::shapes::{self, ShapeKind};
use model_reviewer_core::units::{UnitLabel, UpAxis};
use model_reviewer_stl::{
    StlKind, StlOptions, StlPart, StlWriteError, StlWriteOptions, StlWritten, detect, file_len,
    header, load_stl, survey, write_stl,
};

const UNITS: [UnitLabel; 3] = [UnitLabel::M, UnitLabel::Cm, UnitLabel::Mm];
const UPS: [UpAxis; 2] = [UpAxis::Z, UpAxis::Y];

fn options(unit: UnitLabel, up: UpAxis) -> StlWriteOptions {
    StlWriteOptions { unit, up }
}

fn write(
    parts: &[StlPart<'_>],
    options: &StlWriteOptions,
) -> Result<(Vec<u8>, StlWritten), StlWriteError> {
    let mut out = Cursor::new(Vec::new());
    let written = write_stl(&mut out, parts, options, &mut |_| true)?;
    Ok((out.into_inner(), written))
}

fn reopen(bytes: &[u8], unit: UnitLabel, up: UpAxis) -> Model {
    load_stl(
        bytes,
        &StlOptions {
            name: "部品",
            unit,
            up,
            allow_trailing: false,
        },
    )
    .expect("書いた STL を開き直す")
}

/// 開き直したモデルの三角形（ワールドの座標）。ファイルの順。
fn reopened_triangles(model: &Model) -> Vec<[DVec3; 3]> {
    let world = model.nodes[0].world;
    let prim = &model.primitives[0];
    prim.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|tri| {
            [tri[0], tri[1], tri[2]].map(|i| {
                let p = Vec3::from_array(prim.vertices[i as usize].position);
                world.transform_point3(p).as_dvec3()
            })
        })
        .collect()
}

/// 元の三角形（ワールドの座標。倍精度）。部品の順・描画の順・三角形の順。
fn source_triangles(parts: &[StlPart<'_>]) -> Vec<[DVec3; 3]> {
    let mut out = Vec::new();
    for part in parts {
        let world = glam::DAffine3::from_cols_array(&part.world.to_cols_array().map(f64::from));
        let mirrored = part.world.matrix3.determinant() < 0.0;
        for prim in &part.prims {
            for tri in prim.indices.as_chunks::<3>().0 {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| {
                    let p = prim.vertices[i as usize].position;
                    world.transform_point3(DVec3::new(
                        f64::from(p[0]),
                        f64::from(p[1]),
                        f64::from(p[2]),
                    ))
                });
                out.push(if mirrored { [a, c, b] } else { [a, b, c] });
            }
        }
    }
    out
}

/// 書いたファイルの三角形（法線と3点。ファイルの座標）。
fn file_triangles(bytes: &[u8]) -> Vec<(Vec3, [Vec3; 3])> {
    let read = |at: usize| {
        let f = |o: usize| f32::from_le_bytes(bytes[at + o..at + o + 4].try_into().unwrap());
        Vec3::new(f(0), f(4), f(8))
    };
    let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    (0..count)
        .map(|i| {
            let base = 84 + i * 50;
            assert_eq!(&bytes[base + 48..base + 50], &[0, 0], "付属の2バイトは 0");
            (
                read(base),
                [read(base + 12), read(base + 24), read(base + 36)],
            )
        })
        .collect()
}

fn placed() -> (Primitive, Primitive, Affine3A, Affine3A) {
    let sphere = shapes::build(ShapeKind::Sphere, 0.3);
    let cube = shapes::build(ShapeKind::Cube, 0.02);
    let tilted = Affine3A::from_scale_rotation_translation(
        Vec3::new(1.0, 2.5, 0.5),
        Quat::from_euler(glam::EulerRot::XYZ, 0.3, -1.1, 2.0),
        Vec3::new(0.4, -0.25, 1.75),
    );
    let moved = Affine3A::from_translation(Vec3::new(-0.6, 0.01, 0.2));
    (sphere, cube, tilted, moved)
}

#[test]
fn written_file_reopens_within_1e_6() {
    let (sphere, cube, tilted, moved) = placed();
    let parts = [
        StlPart {
            world: tilted,
            prims: vec![&sphere],
        },
        StlPart {
            world: moved,
            prims: vec![&cube, &sphere],
        },
    ];
    let source = source_triangles(&parts);
    let scale = source
        .iter()
        .flatten()
        .fold(0.0f64, |m, p| m.max(p.abs().max_element()));
    for unit in UNITS {
        for up in UPS {
            let what = format!("{unit:?} {up:?}");
            let (bytes, written) = write(&parts, &options(unit, up)).unwrap();
            assert_eq!(written.triangles as usize, source.len(), "{what}");
            assert_eq!((written.degenerate, written.collapsed), (0, 0), "{what}");
            assert_eq!(bytes.len() as u64, file_len(written.triangles), "{what}");
            assert_eq!(bytes.len(), 84 + 50 * source.len(), "{what}");
            assert_eq!(detect(&bytes, false), Some(StlKind::Binary), "{what}");

            let model = reopen(&bytes, unit, up);
            let again = reopened_triangles(&model);
            assert_eq!(again.len(), source.len(), "{what}");
            for (index, (got, want)) in again.iter().zip(&source).enumerate() {
                for (g, w) in got.iter().zip(want) {
                    let diff = (*g - *w).abs().max_element();
                    assert!(diff <= 1.0e-6 * scale, "{what} 三角形 {index}: 差 {diff}");
                }
            }
        }
    }
}

#[test]
fn twenty_mm_box_has_coordinate_twenty() {
    // 1辺 20 mm の箱を、角が原点に来るように置く。
    let cube = shapes::build(ShapeKind::Cube, 0.02);
    let parts = [StlPart {
        world: Affine3A::from_translation(Vec3::splat(0.01)),
        prims: vec![&cube],
    }];
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0e-5 * b.abs().max(1.0e-3);
    for (unit, edge) in [
        (UnitLabel::Mm, 20.0),
        (UnitLabel::Cm, 2.0),
        (UnitLabel::M, 0.02),
    ] {
        let (bytes, written) = write(&parts, &options(unit, UpAxis::Y)).unwrap();
        for axis in 0..3 {
            assert!(written.min[axis].abs() <= 1.0e-5 * edge, "{unit:?}");
            assert!(
                near(written.max[axis], edge),
                "{unit:?}: {}",
                written.max[axis]
            );
        }
        let largest = file_triangles(&bytes)
            .iter()
            .flat_map(|(_, points)| points.iter().map(|p| p.max_element()))
            .fold(0.0f32, f32::max);
        assert!(near(largest, edge), "{unit:?}: {largest}");
    }
    // mm で書いて m として開くと、1,000 倍の大きさになる（取り違えは外形で分かる）。
    let (bytes, _) = write(&parts, &options(UnitLabel::Mm, UpAxis::Y)).unwrap();
    let wrong = reopen(&bytes, UnitLabel::M, UpAxis::Y);
    assert!(near(wrong.bounds.max.x, 20.0));
    let right = reopen(&bytes, UnitLabel::Mm, UpAxis::Y);
    assert!(near(right.bounds.max.x, 0.02));

    // Z を上にすると、シーンの (x, y, z) はファイルの (x, −z, y) になる。
    let parts = [StlPart {
        world: Affine3A::from_translation(Vec3::new(0.11, 0.21, 0.31)),
        prims: vec![&cube],
    }];
    let (_, written) = write(&parts, &options(UnitLabel::Mm, UpAxis::Z)).unwrap();
    let expect_min = [100.0, -320.0, 200.0];
    let expect_max = [120.0, -300.0, 220.0];
    for axis in 0..3 {
        assert!(
            near(written.min[axis], expect_min[axis]),
            "{:?}",
            written.min
        );
        assert!(
            near(written.max[axis], expect_max[axis]),
            "{:?}",
            written.max
        );
    }
}

#[test]
fn mirrored_part_faces_outward() {
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let sphere = shapes::build(ShapeKind::Sphere, 1.0);
    let center = Vec3::new(5.0, -2.0, 3.0);
    for (name, scale) in [
        ("そのまま", Vec3::ONE),
        ("X を鏡写し", Vec3::new(-1.0, 1.0, 1.0)),
        ("3軸を鏡写し", Vec3::new(-2.0, -1.0, -0.5)),
        ("2軸を鏡写し", Vec3::new(-1.0, -1.0, 1.0)),
    ] {
        let world =
            Affine3A::from_scale_rotation_translation(scale, Quat::from_rotation_y(0.7), center);
        for prim in [&cube, &sphere] {
            let parts = [StlPart {
                world,
                prims: vec![prim],
            }];
            let (bytes, _) = write(&parts, &options(UnitLabel::M, UpAxis::Y)).unwrap();
            for (normal, [a, b, c]) in file_triangles(&bytes) {
                // 法線は、書いた3点の並び（右ねじ）から出した向きと同じで、長さ 1。
                let computed = (b - a).cross(c - a).normalize();
                assert!(normal.dot(computed) > 0.999, "{name}");
                assert!((normal.length() - 1.0).abs() < 1.0e-5, "{name}");
                // 面は外を向く（形の中心から、面の重心へ向かう側）。
                let outward = (a + b + c) / 3.0 - center;
                assert!(normal.dot(outward) > 0.0, "{name}: 面が内を向いている");
            }
        }
    }
}

/// 単精度では行列式が 0 に丸まる小ささでも、鏡写しを見分ける（倍精度で符号を見る）。
#[test]
fn tiny_mirrored_part_faces_outward() {
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let world = Affine3A::from_scale(Vec3::new(-1.0e-16, 1.0e-16, 1.0e-16));
    assert_eq!(world.matrix3.determinant(), 0.0, "単精度では符号が消える");
    let parts = [StlPart {
        world,
        prims: vec![&cube],
    }];
    let (bytes, _) = write(&parts, &options(UnitLabel::M, UpAxis::Y)).unwrap();
    let faces = file_triangles(&bytes);
    assert_eq!(faces.len(), 12);
    for (normal, [a, b, c]) in faces {
        let outward = (a + b + c) / 3.0;
        assert!(normal.dot(outward) > 0.0, "面が内を向いている");
    }
}

#[test]
fn zero_area_triangles_are_left_out_and_counted() {
    let mut cube = shapes::build(ShapeKind::Cube, 1.0);
    let base = cube.vertices.len() as u32;
    // とても小さな三角形。形状の時点では面積があるが、遠くへ置くと丸めで1点に潰れる。
    for position in [[0.0, 0.0, 0.0], [1.0e-12, 0.0, 0.0], [0.0, 1.0e-12, 0.0]] {
        cube.vertices.push(Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
        });
    }
    cube.indices.extend([base, base + 1, base + 2]);
    // 形状の時点で面積 0（同じ頂点を2回、番号が範囲の外）。
    cube.indices.extend([0, 0, 1]);
    cube.indices.extend([0, 1, 77_777]);
    let parts = [StlPart {
        world: Affine3A::from_translation(Vec3::new(100.0, 0.0, 0.0)),
        prims: vec![&cube],
    }];
    assert_eq!(
        survey(&parts, &options(UnitLabel::M, UpAxis::Y)).unwrap(),
        15
    );
    let (bytes, written) = write(&parts, &options(UnitLabel::M, UpAxis::Y)).unwrap();
    assert_eq!(
        (written.triangles, written.degenerate, written.collapsed),
        (12, 2, 1)
    );
    // ヘッダの数は、省いた後の数。長さも合う。
    assert_eq!(u32::from_le_bytes(bytes[80..84].try_into().unwrap()), 12);
    assert_eq!(bytes.len() as u64, file_len(12));
    assert_eq!(
        reopened_triangles(&reopen(&bytes, UnitLabel::M, UpAxis::Y)).len(),
        12
    );
}

#[test]
fn same_input_same_bytes() {
    let (sphere, cube, tilted, moved) = placed();
    let parts = [
        StlPart {
            world: tilted,
            prims: vec![&sphere, &cube],
        },
        StlPart {
            world: moved,
            prims: vec![&cube],
        },
    ];
    let option = options(UnitLabel::Mm, UpAxis::Z);
    let (first, _) = write(&parts, &option).unwrap();
    let (second, _) = write(&parts, &option).unwrap();
    assert_eq!(first, second);
    // 途中から書いても（前に別のデータがあっても）、STL の部分は同じ。
    let mut out = Cursor::new(vec![0xAAu8; 7]);
    out.set_position(7);
    write_stl(&mut out, &parts, &option, &mut |_| true).unwrap();
    assert_eq!(&out.get_ref()[7..], &first[..]);
    assert_eq!(out.position() as usize, 7 + first.len());
    // 単位か向きが違えば、違うバイト列。
    let (other, _) = write(&parts, &options(UnitLabel::Mm, UpAxis::Y)).unwrap();
    assert_ne!(first, other);
}

#[test]
fn header_has_no_solid_prefix() {
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let parts = [StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&cube],
    }];
    for (unit, unit_text) in [
        (UnitLabel::M, "m"),
        (UnitLabel::Cm, "cm"),
        (UnitLabel::Mm, "mm"),
    ] {
        for (up, up_text) in [(UpAxis::Z, "Z"), (UpAxis::Y, "Y")] {
            let (bytes, _) = write(&parts, &options(unit, up)).unwrap();
            let text = format!("model-reviewer binary STL UNITS={unit_text} UP={up_text}");
            // 決まった文字と 0 の詰め物だけ。日時もパスも名前も入らない。
            assert_eq!(&bytes[..text.len()], text.as_bytes());
            assert!(bytes[text.len()..80].iter().all(|byte| *byte == 0));
            assert_eq!(&bytes[..80], &header(&options(unit, up))[..]);
            assert!(!bytes.starts_with(b"solid"));
        }
    }
}

/// 外形の箱の角が上限を越えても、本当の頂点が収まれば書ける。面の数の上限は、読み込みと同じ。
#[test]
fn limits_follow_the_real_vertices_and_the_reader() {
    use model_reviewer_core::math::Aabb;

    let leg = 9.0e14;
    let mut tri = shapes::build(ShapeKind::Cube, 1.0);
    tri.vertices.truncate(3);
    for (vertex, at) in
        tri.vertices
            .iter_mut()
            .zip([[0.0, 0.0, 0.0], [leg, 0.0, 0.0], [0.0, leg, 0.0]])
    {
        vertex.position = at;
    }
    tri.indices = vec![0, 1, 2];
    tri.local_aabb = Aabb {
        min: Vec3::ZERO,
        max: Vec3::new(leg, leg, 0.0),
    };
    // Z 軸の回りに 45° 回すと、箱の角 (leg, leg) は 1.27e18 mm へ行くが、頂点は 6.4e17 mm まで。
    let parts = [StlPart {
        world: Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_4),
        prims: vec![&tri],
    }];
    let option = options(UnitLabel::Mm, UpAxis::Z);
    assert_eq!(survey(&parts, &option).ok(), Some(1));
    // 面が使わない頂点が上限の外にあっても、書く座標ではないので断らない。
    let mut spare = tri.clone();
    let mut unused = spare.vertices[0];
    unused.position = [2.0e15, 2.0e15, 0.0];
    spare.vertices.push(unused);
    let with_spare = [StlPart {
        world: Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_4),
        prims: vec![&spare],
    }];
    assert_eq!(survey(&with_spare, &option).ok(), Some(1));
    let (bytes, _) = write(&parts, &option).unwrap();
    assert_eq!(file_triangles(&bytes).len(), 1);
    assert_eq!(
        reopen(&bytes, UnitLabel::Mm, UpAxis::Z)
            .stats
            .unique_triangles,
        1
    );

    // 読み込みは、面の数 × 3 が 32 ビットに収まるファイルだけを開く。書く側も同じ所で断る。
    let mut many = shapes::build(ShapeKind::Cube, 1.0);
    many.indices = vec![0; 3 * 1_000_000];
    many.local_aabb = Aabb::empty();
    let limit = (u32::MAX / 3) as usize;
    let fits = [StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&many; limit / 1_000_000],
    }];
    assert!(survey(&fits, &option).is_ok());
    let over = [StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&many; limit / 1_000_000 + 1],
    }];
    assert!(matches!(
        survey(&over, &option),
        Err(StlWriteError::TooManyTriangles)
    ));
}

#[test]
fn refusals_write_nothing_useful_and_say_why() {
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let option = options(UnitLabel::Mm, UpAxis::Z);
    // 三角形が無い。
    assert!(matches!(
        write(&[], &option),
        Err(StlWriteError::NoTriangles)
    ));
    let mut flat = cube.clone();
    flat.indices = vec![0, 0, 1, 2, 2, 2];
    let parts = [StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&flat],
    }];
    assert!(matches!(
        write(&parts, &option),
        Err(StlWriteError::NoTriangles)
    ));

    // 座標が読み込みの上限（1e18）を超える。mm にすると 1,000 倍になる分も数える。書く前に断る。
    for world in [
        Affine3A::from_translation(Vec3::new(0.0, 2.0e15, 0.0)),
        Affine3A::from_scale(Vec3::splat(f32::NAN)),
        Affine3A::from_translation(Vec3::new(f32::INFINITY, 0.0, 0.0)),
    ] {
        let parts = [StlPart {
            world,
            prims: vec![&cube],
        }];
        assert!(matches!(
            survey(&parts, &option),
            Err(StlWriteError::CoordOutOfRange)
        ));
        let mut out = Cursor::new(Vec::new());
        let result = write_stl(&mut out, &parts, &option, &mut |_| true);
        assert!(matches!(result, Err(StlWriteError::CoordOutOfRange)));
        assert!(out.get_ref().is_empty(), "断るときは1バイトも書かない");
    }
    // m なら同じ場所でも収まる。
    let parts = [StlPart {
        world: Affine3A::from_translation(Vec3::new(0.0, 2.0e15, 0.0)),
        prims: vec![&cube],
    }];
    assert!(survey(&parts, &options(UnitLabel::M, UpAxis::Z)).is_ok());
}

#[test]
fn progress_counts_source_triangles_and_can_cancel() {
    let sphere = shapes::build(ShapeKind::Sphere, 1.0);
    let per_part = (sphere.indices.len() / 3) as u64;
    let parts: Vec<StlPart<'_>> = (0..150)
        .map(|i| StlPart {
            world: Affine3A::from_translation(Vec3::new(i as f32 * 2.0, 0.0, 0.0)),
            prims: vec![&sphere],
        })
        .collect();
    let total = per_part * 150;
    assert!(total > 2 * 65_536, "進み具合が途中で2回以上届く大きさ");
    let option = options(UnitLabel::Mm, UpAxis::Z);

    let mut seen = Vec::new();
    let mut out = Cursor::new(Vec::new());
    let written = write_stl(&mut out, &parts, &option, &mut |done| {
        seen.push(done);
        true
    })
    .unwrap();
    assert_eq!(written.triangles, total);
    assert!(seen.len() >= 3);
    assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(seen.last().copied(), Some(total));

    // 偽を返すと、そこでやめる。
    let mut calls = 0;
    let mut out = Cursor::new(Vec::new());
    let result = write_stl(&mut out, &parts, &option, &mut |_| {
        calls += 1;
        false
    });
    assert!(matches!(result, Err(StlWriteError::Cancelled)));
    assert_eq!(calls, 1);

    // 書く前の座標の確かめは、描画の多い部品1つの途中でも「やめる」を聞く
    // （直す前は、部品の切れ目でしか聞かず、1万個の描画を最後まで調べた）。
    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let one = [StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&cube; 10_000],
    }];
    let mut calls = 0;
    let result = model_reviewer_stl::survey_with(&one, &option, &mut || {
        calls += 1;
        calls < 2
    });
    assert!(matches!(result, Err(StlWriteError::Cancelled)));
    assert_eq!(calls, 2);
}

/// 直前の部品の結果を使い回すのは、丸めた後の頂点の全部が厳密に同じ変位にあるときだけ。
/// 使い回しても使い回さなくても、結果は部品ごとに調べたときと同じ。
#[test]
fn a_cached_inspection_is_reused_only_for_an_exact_shift() {
    use model_reviewer_core::solid::{DEFAULT_BUDGET, Inspector, ShellReport};
    use model_reviewer_stl::{ShellCache, inspect_part, inspect_part_cached};

    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let other = shapes::build(ShapeKind::Cube, 1.0);
    let option = options(UnitLabel::Mm, UpAxis::Z);
    // 部品の列を、控えつきと控えなしで調べる。返すのは、控えつきの結果と、使い回した回数。
    let run = |parts: &[StlPart<'_>], limit: usize| -> (Vec<ShellReport>, u64) {
        let mut inspector = Inspector::new(DEFAULT_BUDGET);
        let mut cache = ShellCache::new(limit);
        let cached: Vec<ShellReport> = parts
            .iter()
            .map(|part| {
                inspect_part_cached(part, &option, &mut inspector, &mut cache, &mut |_, _| true)
                    .unwrap()
            })
            .collect();
        let plain: Vec<ShellReport> = parts
            .iter()
            .map(|part| inspect_part(part, &option, &mut inspector, &mut |_, _| true).unwrap())
            .collect();
        assert_eq!(cached, plain);
        (cached, cache.reused())
    };
    let at = |world: Affine3A| StlPart {
        world,
        prims: vec![&cube],
    };
    let shifted = |x: f32| at(Affine3A::from_translation(Vec3::new(x, 0.0, 0.0)));

    // 同じ形状を 1 m ずつ並べる（5,000〜8,000 mm は同じ刻みの中）。2個目からは使い回す。
    let (reports, reused) = run(&[shifted(5.5), shifted(6.5), shifted(7.0)], 1 << 16);
    assert_eq!(reused, 2);
    assert!(reports.iter().all(ShellReport::is_closed));

    // 遠い位置では、丸めで頂点が重なって面がつぶれる。変位がそろわないので使い回さない。
    let thin = |y: f32| {
        at(Affine3A::from_scale_rotation_translation(
            Vec3::new(1.0, 1.0e-9, 1.0),
            Quat::IDENTITY,
            Vec3::new(0.0, y, 0.0),
        ))
    };
    let (reports, reused) = run(&[thin(0.0), thin(4.0e6)], 1 << 16);
    assert_eq!(reused, 0);
    assert_ne!(reports[0], reports[1]);

    // 鏡写しは、頂点の集まりが同じ場所に重なっても（原点を中心にした箱）、頂点ごとの変位が違う。
    let mirror = at(Affine3A::from_scale(Vec3::new(-1.0, 1.0, 1.0)));
    let (_, reused) = run(&[at(Affine3A::IDENTITY), mirror], 1 << 16);
    assert_eq!(reused, 0);

    // 書く面が変わる置き方（1軸をつぶす）、中身が同じでも別の形状、頂点の数が上限を超える部品。
    let squashed = at(Affine3A::from_scale(Vec3::new(1.0, 0.0, 1.0)));
    let (reports, reused) = run(&[at(Affine3A::IDENTITY), squashed], 1 << 16);
    assert_eq!(reused, 0);
    assert!(reports[0].is_closed() && !reports[1].is_closed());
    let twin = StlPart {
        world: Affine3A::IDENTITY,
        prims: vec![&other],
    };
    assert_eq!(run(&[at(Affine3A::IDENTITY), twin], 1 << 16).1, 0);
    assert_eq!(run(&[shifted(5.5), shifted(6.5)], 4).1, 0);
    // 同じ部品をもう一度（変位 0）は、使い回す。
    assert_eq!(run(&[shifted(5.5), shifted(5.5)], 1 << 16).1, 1);
}

#[test]
fn inspection_follows_the_written_coordinates() {
    use model_reviewer_core::solid::{DEFAULT_BUDGET, Inspector};
    use model_reviewer_stl::inspect_part;

    let cube = shapes::build(ShapeKind::Cube, 1.0);
    let option = options(UnitLabel::Mm, UpAxis::Z);
    let check = |world: Affine3A| {
        let part = StlPart {
            world,
            prims: vec![&cube],
        };
        let report = inspect_part(
            &part,
            &option,
            &mut Inspector::new(DEFAULT_BUDGET),
            &mut |_, _| true,
        )
        .unwrap();
        let (_, written) = write(std::slice::from_ref(&part), &option).unwrap();
        (report, written)
    };

    // そのままと鏡写しは閉じている。体積は書く座標（mm）での値。
    for scale in [Vec3::ONE, Vec3::new(-2.0, 1.0, 0.5)] {
        let world = Affine3A::from_scale_rotation_translation(
            scale,
            Quat::from_rotation_y(0.7),
            Vec3::new(5.0, -2.0, 3.0),
        );
        let (report, written) = check(world);
        assert!(report.is_closed(), "{scale}: {report:?}");
        assert_eq!(report.triangles - report.degenerate, written.triangles);
        let volume = report.volume.unwrap();
        assert!((volume / 1.0e9 - 1.0).abs() < 1.0e-4, "{volume}");
    }

    // 1軸の倍率を 0 にして平らにつぶす。横の面は書かれず、上と下の面が同じ場所に重なる。
    let (report, written) = check(Affine3A::from_scale(Vec3::new(1.0, 0.0, 1.0)));
    assert_eq!(written.collapsed, 8);
    assert_eq!(report.degenerate, 8);
    assert_eq!(report.triangles - report.degenerate, written.triangles);
    // 辺は合っているが、厚みが無い。離れた所でつぶしても同じ。
    assert!(!report.is_closed(), "{report:?}");
    assert!(report.flat && report.open_edges == 0, "{report:?}");
    let world = Affine3A::from_scale_rotation_translation(
        Vec3::new(1.0, 0.0, 1.0),
        Quat::IDENTITY,
        Vec3::new(3.0, 7.0, -2.0),
    );
    let (report, _) = check(world);
    assert!(report.flat && !report.is_closed(), "{report:?}");

    // 遠くへ置いて、丸めで細い面が潰れた形も、書いた面だけで調べる。
    let far = Affine3A::from_scale_rotation_translation(
        Vec3::new(1.0, 1.0e-9, 1.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 4.0e6, 0.0),
    );
    let (report, written) = check(far);
    assert!(written.collapsed > 0, "{written:?}");
    assert_eq!(report.triangles - report.degenerate, written.triangles);
    assert!(!report.is_closed(), "{report:?}");
}

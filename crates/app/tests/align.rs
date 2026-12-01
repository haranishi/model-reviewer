//! そろえる・床に置くを `Command` の列で確かめ、右のパネルのボタンが積む `Command` も確かめる。
//! GPUは使わない。
//!
//! 見本の部品: 0 assembly ├1 base ├2 axle_front（3 wheel_FL・4 wheel_FR）├5 axle_rear
//! （6 wheel_RL・7 wheel_RR・8 spare）├9 arm（10 arm_tip）└11 lamp。

use std::sync::Arc;

use egui_kittest::Harness;
use glam::Affine3A;
use model_reviewer::automation::WidgetFrame;
use model_reviewer::command::{Anchor, Axis, Command};
use model_reviewer::session::Session;
use model_reviewer::session::align::{
    ALREADY_ALIGNED, ALREADY_ON_FLOOR, BASE_HAS_NO_SHAPE, NEED_TWO, NOTHING_TO_DROP,
};
use model_reviewer::ui::align::{self, AlignInput, ONE_ROOT, button_id, button_text};
use model_reviewer::ui::ids;
use model_reviewer_core::identity::{ModelIdentity, ModelRef};
use model_reviewer_core::math::Aabb;
use model_reviewer_core::pick::PickIndex;
use model_reviewer_core::review::ReviewState;
use model_reviewer_core::scene::NodeId;

const VIEW: [u32; 2] = [1100, 720];
const AXES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
const ANCHORS: [Anchor; 3] = [Anchor::Min, Anchor::Center, Anchor::Max];

fn sample_session() -> Session {
    let bytes = model_reviewer_testdata::sample_glb();
    let model = Arc::new(model_reviewer_gltf::load_glb(&bytes).expect("試験用のGLB"));
    let mut session = Session::default();
    session.review = Some(ReviewState::new(&model));
    session.model_ref = Some(ModelRef {
        file_name: "sample.glb".to_owned(),
        path: "sample.glb".into(),
        relative_path: None,
        identity: ModelIdentity::from_bytes(&bytes),
        stl_unit: None,
        stl_up: None,
    });
    session.pick_index = Some(PickIndex::build(&model));
    session.set_model(model);
    session.set_viewport(VIEW);
    let _ = session.take_scene_dirty();
    session
}

fn bits(m: &Affine3A) -> [u32; 12] {
    m.to_cols_array().map(f32::to_bits)
}

/// 部品ごとの `local` と `world`（ビット）。
fn snapshot(session: &Session) -> Vec<(String, [u32; 12], [u32; 12])> {
    let doc = session.doc.as_ref().unwrap();
    doc.nodes()
        .iter()
        .map(|node| (node.name.to_string(), bits(&node.local), bits(&node.world)))
        .collect()
}

fn select(session: &mut Session, ids: &[u32]) {
    session.apply(Command::Select(None));
    for id in ids {
        session.apply(Command::SelectToggle(NodeId(*id)));
    }
}

fn picked(session: &Session) -> Vec<u32> {
    session.picked_sorted().iter().map(|id| id.0).collect()
}

/// 頂点から求めた、部品と子孫の外形（部品の箱を回した箱ではない。回した部品では違う値になる）。
fn bounds(session: &Session, id: u32) -> Aabb {
    use model_reviewer_core::scene::SceneRead;
    let doc = session.doc.as_ref().unwrap();
    let mut out = Aabb::empty();
    for index in doc.subtree(NodeId(id)) {
        let world = doc.node(NodeId(index)).unwrap().world;
        for draw in doc.draws(NodeId(index)) {
            for vertex in &doc.primitive(draw.prim).unwrap().vertices {
                let point = world.transform_point3(glam::Vec3::from_array(vertex.position));
                out.min = out.min.min(point);
                out.max = out.max.max(point);
            }
        }
    }
    out
}

fn local(session: &Session, id: u32) -> Affine3A {
    session
        .doc
        .as_ref()
        .unwrap()
        .node(NodeId(id))
        .unwrap()
        .local
}

fn at(bounds: Aabb, axis: Axis, anchor: Anchor) -> f32 {
    let i = axis.index();
    match anchor {
        Anchor::Min => bounds.min[i],
        Anchor::Center => 0.5 * (bounds.min[i] + bounds.max[i]),
        Anchor::Max => bounds.max[i],
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0e-5 * a.abs().max(b.abs()).max(1.0)
}

/// `id` の外形が、`before` から `axis` の向きにだけ動いている（大きさと、ほかの軸は同じ）。
fn assert_moved_along(before: Aabb, after: Aabb, axis: Axis, what: &str) {
    for i in 0..3 {
        assert!(
            close(after.max[i] - after.min[i], before.max[i] - before.min[i]),
            "{what}: 大きさ"
        );
        if i != axis.index() {
            assert!(close(after.min[i], before.min[i]), "{what}: ほかの軸");
        }
    }
}

#[test]
fn every_axis_and_anchor_meets_the_base_in_one_step_and_undo_restores_bits() {
    for axis in AXES {
        for anchor in ANCHORS {
            let what = format!("{axis:?} {anchor:?}");
            let mut session = sample_session();
            // 基準は、最後に選んだ base。
            select(&mut session, &[3, 11, 1]);
            assert_eq!(session.selection, Some(NodeId(1)));
            let before = snapshot(&session);
            let (wheel, lamp) = (bounds(&session, 3), bounds(&session, 11));
            let rev = session.history.doc_rev();

            session.apply(Command::Align { axis, anchor });
            assert_eq!(session.history.len(), 1, "{what}");
            assert!(session.history.doc_rev() > rev);
            assert!(session.status_text.contains("「base」"), "{what}");
            // 基準は1ビットも動かない。選択もそのまま。
            assert_eq!(snapshot(&session)[1], before[1], "{what}");
            assert_eq!(picked(&session), vec![1, 3, 11]);
            assert_eq!(session.selection, Some(NodeId(1)));
            let base = bounds(&session, 1);
            for (id, was) in [(3, wheel), (11, lamp)] {
                let now = bounds(&session, id);
                assert!(
                    close(at(now, axis, anchor), at(base, axis, anchor)),
                    "{what}: {id} は {} で、基準は {}",
                    at(now, axis, anchor),
                    at(base, axis, anchor)
                );
                assert_moved_along(was, now, axis, &what);
                // 変わるのは位置だけ。回転と大きさの成分は同じビット。
                let was_local = Affine3A::from_cols_array(&f32_of(before[id as usize].1));
                assert_eq!(local(&session, id).matrix3, was_local.matrix3, "{what}");
            }
            let after = snapshot(&session);

            session.apply(Command::Undo);
            assert_eq!(snapshot(&session), before, "{what}");
            assert_eq!(picked(&session), vec![1, 3, 11]);
            session.apply(Command::Redo);
            assert_eq!(snapshot(&session), after, "{what}");
            assert_eq!(picked(&session), vec![1, 3, 11]);
        }
    }
}

fn f32_of(bits: [u32; 12]) -> [f32; 12] {
    bits.map(f32::from_bits)
}

#[test]
fn aligning_again_changes_nothing_and_adds_no_history() {
    let mut session = sample_session();
    select(&mut session, &[3, 11, 1]);
    session.apply(Command::Align {
        axis: Axis::Y,
        anchor: Anchor::Max,
    });
    let after = snapshot(&session);
    assert_eq!(
        session.status_text,
        "部品 2 個を、「base」の Y の上の端にそろえました"
    );
    session.apply(Command::Align {
        axis: Axis::Y,
        anchor: Anchor::Max,
    });
    assert_eq!(session.status_text, ALREADY_ALIGNED);
    assert_eq!(session.history.len(), 1);
    assert_eq!(snapshot(&session), after);
}

#[test]
fn a_parent_and_its_child_move_as_one_and_the_root_is_the_base() {
    // 基準の wheel_FL は、選ばれた親 axle_front の中にある。基準の外形は axle_front の枝の全部。
    let mut session = sample_session();
    select(&mut session, &[2, 11, 3]);
    assert_eq!(session.selection, Some(NodeId(3)));
    let before = snapshot(&session);
    session.apply(Command::Align {
        axis: Axis::X,
        anchor: Anchor::Min,
    });
    assert_eq!(session.history.len(), 1);
    assert!(session.status_text.contains("「axle_front」"));
    let after = snapshot(&session);
    // 動くのは lamp だけ。axle_front の枝は1ビットも変わらない。
    for index in (0..before.len()).filter(|index| *index != 11) {
        assert_eq!(after[index], before[index], "{}", before[index].0);
    }
    assert!(close(bounds(&session, 11).min.x, bounds(&session, 2).min.x));

    // 基準を lamp にすると、axle_front が動き、中の車輪は親について行く（`local` は同じ）。
    let mut session = sample_session();
    select(&mut session, &[2, 3, 11]);
    let before = snapshot(&session);
    session.apply(Command::Align {
        axis: Axis::Z,
        anchor: Anchor::Center,
    });
    assert_eq!(session.history.len(), 1);
    let after = snapshot(&session);
    assert_ne!(after[2].1, before[2].1);
    for wheel in [3, 4] {
        assert_eq!(after[wheel].1, before[wheel].1, "local は同じ");
        assert_ne!(after[wheel].2, before[wheel].2, "world は親と動く");
    }
    assert_eq!(after[11], before[11]);
    let (axle, lamp) = (bounds(&session, 2), bounds(&session, 11));
    assert!(close(
        at(axle, Axis::Z, Anchor::Center),
        at(lamp, Axis::Z, Anchor::Center)
    ));
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), before);
}

#[test]
fn one_root_is_refused_and_nothing_changes() {
    let mut session = sample_session();
    for ids in [vec![3], vec![2, 3], vec![]] {
        select(&mut session, &ids);
        let before = snapshot(&session);
        session.apply(Command::Align {
            axis: Axis::X,
            anchor: Anchor::Min,
        });
        assert_eq!(session.status_text, NEED_TWO, "{ids:?}");
        assert_eq!(snapshot(&session), before);
        assert_eq!(session.history.len(), 0);
    }
}

#[test]
fn drop_to_floor_puts_each_root_on_the_floor() {
    // 1個・複数・親子まじり。
    for (case, ids, roots) in [
        ("1個", vec![11], vec![11]),
        ("複数", vec![3, 11, 1], vec![1, 3, 11]),
        ("親子まじり", vec![9, 10, 4], vec![4, 9]),
    ] {
        let mut session = sample_session();
        select(&mut session, &ids);
        let before = snapshot(&session);
        let was: Vec<Aabb> = roots.iter().map(|id| bounds(&session, *id)).collect();
        session.apply(Command::DropToFloor);
        assert_eq!(session.history.len(), 1, "{case}");
        // 数えるのは、動かした部品（見本の車輪は、はじめから床の上にある）。
        let lifted = was.iter().filter(|was| was.min.y.abs() > 1.0e-5).count();
        assert!(lifted >= 1, "{case}");
        assert_eq!(
            session.status_text,
            format!("部品 {lifted} 個を床に置きました"),
            "{case}"
        );
        for (id, was) in roots.iter().zip(&was) {
            let now = bounds(&session, *id);
            assert!(
                now.min.y.abs() <= 1.0e-5,
                "{case}: {id} の下の端は {}",
                now.min.y
            );
            assert_moved_along(*was, now, Axis::Y, case);
        }
        if case == "親子まじり" {
            // arm_tip は親の arm について行く（`local` は同じ）。
            assert_eq!(snapshot(&session)[10].1, before[10].1);
        }
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(picked(&session), sorted, "{case}");
        let after = snapshot(&session);

        // もう一度押しても、何も変わらない。
        session.apply(Command::DropToFloor);
        assert_eq!(session.status_text, ALREADY_ON_FLOOR, "{case}");
        assert_eq!(session.history.len(), 1, "{case}");
        assert_eq!(snapshot(&session), after, "{case}");

        session.apply(Command::Undo);
        assert_eq!(snapshot(&session), before, "{case}");
        assert_eq!(picked(&session), sorted, "{case}");
        session.apply(Command::Redo);
        assert_eq!(snapshot(&session), after, "{case}");
    }
}

/// lamp をまとめてから外へ出し、形を持たない空の部品「まとめ」を作る。返すのは、その番号。
/// 回した部品は、外形の箱の角ではなく、本当の頂点の端で合わせる。
#[test]
fn rotated_parts_meet_the_floor_and_the_base_at_their_vertices() {
    use model_reviewer_core::gizmo::decompose;
    let mut session = sample_session();
    // 車輪（円柱）を斜めに倒して持ち上げる。箱を回した箱の下の端は、頂点の下の端より低い。
    select(&mut session, &[3]);
    let mut trs = decompose(&local(&session, 3)).unwrap();
    let tilt = glam::Quat::from_euler(glam::EulerRot::XYZ, 0.5, 0.4, 0.6);
    trs.rotation = tilt * trs.rotation;
    trs.translation.y += 2.0;
    session.apply(Command::CommitLocal(trs));
    let loose = session.doc.as_ref().unwrap().subtree_bounds(NodeId(3));
    assert!(
        bounds(&session, 3).min.y - loose.min.y > 1.0e-3,
        "試験の前提: 箱の端と頂点の端が違う"
    );
    session.apply(Command::DropToFloor);
    let low = bounds(&session, 3).min.y;
    assert!(low.abs() <= 1.0e-5, "下の端は {low}");
    session.apply(Command::DropToFloor);
    assert_eq!(session.status_text, ALREADY_ON_FLOOR);

    // そろえる: 回した車輪の奥の端を、板（基準）の奥の端へ。
    select(&mut session, &[3, 1]);
    for _ in 0..2 {
        session.apply(Command::Align {
            axis: Axis::Z,
            anchor: Anchor::Min,
        });
        let (wheel, plate) = (bounds(&session, 3).min.z, bounds(&session, 1).min.z);
        assert!(close(wheel, plate), "{wheel} {plate}");
    }
    assert_eq!(session.status_text, ALREADY_ALIGNED);
}

fn with_empty_part(session: &mut Session) -> u32 {
    select(session, &[11]);
    session.apply(Command::Group);
    let group = session.selection.expect("まとめ役");
    let lamp = NodeId(group.0 + 1);
    session.apply(Command::MoveInto {
        node: lamp,
        into: None,
    });
    let doc = session.doc.as_ref().unwrap();
    assert!(doc.subtree_bounds(group).is_empty());
    group.0
}

#[test]
fn parts_without_a_shape_stay_and_an_empty_base_is_refused() {
    let mut session = sample_session();
    let empty = with_empty_part(&mut session);
    let steps = session.history.len();

    // 基準が空なら断る。
    select(&mut session, &[1, 3, empty]);
    let before = snapshot(&session);
    session.apply(Command::Align {
        axis: Axis::X,
        anchor: Anchor::Max,
    });
    assert_eq!(session.status_text, BASE_HAS_NO_SHAPE);
    assert_eq!(snapshot(&session), before);
    assert_eq!(session.history.len(), steps);

    // 空の部品は動かさず、形のある部品だけを合わせる。
    select(&mut session, &[empty, 3, 1]);
    session.apply(Command::Align {
        axis: Axis::X,
        anchor: Anchor::Max,
    });
    assert_eq!(session.history.len(), steps + 1);
    assert!(session.status_text.starts_with("部品 1 個を"));
    let after = snapshot(&session);
    assert_eq!(after[empty as usize], before[empty as usize]);
    assert!(close(bounds(&session, 3).max.x, bounds(&session, 1).max.x));

    // 床に置く: 空の部品だけなら断り、混ざっていれば形のある部品だけを置く。
    select(&mut session, &[empty]);
    session.apply(Command::DropToFloor);
    assert_eq!(session.status_text, NOTHING_TO_DROP);
    assert_eq!(session.history.len(), steps + 1);
    assert!(
        bounds(&session, 10).min.y.abs() > 1.0e-3,
        "arm_tip は浮いている"
    );
    select(&mut session, &[empty, 10]);
    session.apply(Command::DropToFloor);
    assert_eq!(session.status_text, "部品 1 個を床に置きました");
    assert!(bounds(&session, 10).min.y.abs() <= 1.0e-5);
    assert_eq!(snapshot(&session)[empty as usize], before[empty as usize]);
}

// ---- 右のパネルのボタン

struct Probe {
    input: AlignInput,
    out: Vec<Command>,
}

fn harness(input: AlignInput) -> Harness<'static, Probe> {
    Harness::builder()
        .with_size(egui::vec2(260.0, 200.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, probe: &mut Probe| {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::NULL, WidgetFrame::default()));
                let mut out = Vec::new();
                let top_right = egui::pos2(ui.max_rect().right(), ui.cursor().min.y);
                ui.label("寸法");
                align::floor_button(ui, top_right, &probe.input, &mut out);
                if probe.input.picked > 1 {
                    align::show(ui, &probe.input, &mut out);
                }
                probe.out.extend(out);
            },
            Probe {
                input,
                out: Vec::new(),
            },
        )
}

fn widget(harness: &Harness<'static, Probe>, name: &str) -> Option<egui::Rect> {
    let frame = harness
        .ctx
        .data(|data| data.get_temp::<WidgetFrame>(egui::Id::NULL))
        .unwrap_or_default();
    frame
        .entries()
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| egui::Rect::from_min_max(entry.min.into(), entry.max.into()))
}

fn click(harness: &mut Harness<'static, Probe>, name: &str) -> Vec<Command> {
    harness.state_mut().out.clear();
    let pos = widget(harness, name)
        .unwrap_or_else(|| panic!("{name} が登録されていない"))
        .center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.step();
    harness.state().out.clone()
}

fn several() -> AlignInput {
    AlignInput {
        picked: 3,
        roots: 3,
        locked: false,
    }
}

#[test]
fn nine_buttons_push_align_and_the_floor_button_pushes_drop() {
    let mut harness = harness(several());
    harness.run();
    let mut rects = Vec::new();
    for axis in AXES {
        for anchor in ANCHORS {
            let name = button_id(axis, anchor);
            assert_eq!(
                click(&mut harness, &name),
                [Command::Align { axis, anchor }],
                "{name}"
            );
            rects.push(widget(&harness, &name).unwrap());
        }
    }
    assert_eq!(button_id(Axis::X, Anchor::Min), "align.x.min");
    assert_eq!(button_id(Axis::Z, Anchor::Max), "align.z.max");
    assert_eq!(button_text(Axis::Y, Anchor::Max), "上");
    // 9個と「床に置く」は重ならず、幅 260 のパネルに収まる。
    rects.push(widget(&harness, ids::ALIGN_FLOOR).unwrap());
    for (i, a) in rects.iter().enumerate() {
        assert!(a.min.x >= 0.0 && a.max.x <= 260.0, "{a:?}");
        for b in &rects[i + 1..] {
            assert!(!a.intersects(*b), "{a:?} と {b:?}");
        }
    }
    assert_eq!(
        click(&mut harness, ids::ALIGN_FLOOR),
        [Command::DropToFloor]
    );
}

#[test]
fn one_part_shows_only_the_floor_button() {
    let mut harness = harness(AlignInput {
        picked: 1,
        roots: 1,
        locked: false,
    });
    harness.run();
    assert!(widget(&harness, &button_id(Axis::X, Anchor::Min)).is_none());
    assert_eq!(
        click(&mut harness, ids::ALIGN_FLOOR),
        [Command::DropToFloor]
    );
}

#[test]
fn buttons_do_nothing_while_locked_or_with_one_root() {
    // 親と、その中の部品だけ: 9個は押せない。「床に置く」は押せる。
    let mut harness_one = harness(AlignInput {
        picked: 2,
        roots: 1,
        locked: false,
    });
    harness_one.run();
    assert_eq!(click(&mut harness_one, "align.y.center"), []);
    assert!(!ONE_ROOT.is_empty());
    assert_eq!(
        click(&mut harness_one, ids::ALIGN_FLOOR),
        [Command::DropToFloor]
    );

    // 読み込みか書き出しの途中: どれも押せない。
    let mut locked = harness(AlignInput {
        picked: 3,
        roots: 3,
        locked: true,
    });
    locked.run();
    assert_eq!(click(&mut locked, "align.x.max"), []);
    assert_eq!(click(&mut locked, ids::ALIGN_FLOOR), []);
}

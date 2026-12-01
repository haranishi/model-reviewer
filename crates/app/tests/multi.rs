//! 複数の部品の選択を `Command` の列で確かめる。GPUと画面は使わない。
//!
//! 見本の部品: 0 assembly ├1 base ├2 axle_front（3 wheel_FL・4 wheel_FR）├5 axle_rear
//! （6 wheel_RL・7 wheel_RR・8 spare）├9 arm（10 arm_tip）└11 lamp。

mod support;

use std::sync::Arc;

use glam::Vec2;
use model_reviewer::command::Command;
use model_reviewer::session::{Session, selection_dims};
use model_reviewer_core::identity::{ModelIdentity, ModelRef};
use model_reviewer_core::pick::PickIndex;
use model_reviewer_core::review::ReviewState;
use model_reviewer_core::scene::{NodeId, SceneRead};

const VIEW: [u32; 2] = [1100, 720];

fn sample_session() -> Session {
    let bytes = model_reviewer_testdata::sample_glb();
    let model = Arc::new(model_reviewer_gltf::load_glb(&bytes).expect("見本のGLB"));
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
    let bounds = session.doc.as_ref().unwrap().bounds();
    session.camera =
        model_reviewer_core::camera::OrbitCamera::home(&bounds, VIEW[0] as f32 / VIEW[1] as f32);
    let _ = session.take_scene_dirty();
    session
}

fn picked(session: &Session) -> Vec<u32> {
    session.picked_sorted().iter().map(|id| id.0).collect()
}

fn names(session: &Session) -> Vec<String> {
    let doc = session.doc.as_ref().unwrap();
    session
        .picked_sorted()
        .iter()
        .map(|id| doc.name(*id).to_owned())
        .collect()
}

fn toggle(session: &mut Session, id: u32) {
    session.apply(Command::SelectToggle(NodeId(id)));
}

#[test]
fn toggle_adds_removes_and_moves_the_primary() {
    let mut session = sample_session();
    toggle(&mut session, 3);
    assert_eq!(session.selection, Some(NodeId(3)));
    assert!(session.take_scene_dirty().selection);
    toggle(&mut session, 11);
    toggle(&mut session, 9);
    // 最後に足した部品が基準。
    assert_eq!(session.selection, Some(NodeId(9)));
    assert_eq!(picked(&session), vec![3, 9, 11]);
    assert_eq!(session.picked_count(), 3);
    assert!(session.is_picked(NodeId(11)) && !session.is_picked(NodeId(10)));
    // 基準を外すと、1つ前に選んだ部品が基準になる。
    toggle(&mut session, 9);
    assert_eq!(session.selection, Some(NodeId(11)));
    assert_eq!(picked(&session), vec![3, 11]);
    // 選択は未保存にしない。表に無い番号は無視する。
    toggle(&mut session, 99);
    assert_eq!(picked(&session), vec![3, 11]);
    assert!(!session.unsaved());
    // 素の選択は1個に戻す。外すと空になる（Esc）。
    session.apply(Command::Select(Some(NodeId(3))));
    assert_eq!(picked(&session), vec![3]);
    toggle(&mut session, 4);
    session.apply(Command::Select(None));
    assert!(picked(&session).is_empty());
    assert_eq!(session.selection, None);
}

#[test]
fn selecting_the_primary_again_collapses_a_multiple_selection() {
    let mut session = sample_session();
    toggle(&mut session, 3);
    toggle(&mut session, 4);
    let rev = session.selection_rev();
    session.apply(Command::Select(Some(NodeId(4))));
    assert_eq!(picked(&session), vec![4]);
    assert!(session.selection_rev() > rev);
    // 1個のときに同じ部品を選び直しても、何も変わらない（版も進まない）。
    let rev = session.selection_rev();
    let _ = session.take_scene_dirty();
    session.apply(Command::Select(Some(NodeId(4))));
    assert_eq!(session.selection_rev(), rev);
    assert!(!session.take_scene_dirty().selection);
}

#[test]
fn rows_and_select_all() {
    let mut session = sample_session();
    session.apply(Command::SelectRows {
        ids: vec![NodeId(6), NodeId(7), NodeId(8), NodeId(99)],
        primary: NodeId(8),
    });
    assert_eq!(picked(&session), vec![6, 7, 8]);
    assert_eq!(session.selection, Some(NodeId(8)));
    // 基準が表に無ければ、何もしない。
    session.apply(Command::SelectRows {
        ids: vec![NodeId(1)],
        primary: NodeId(99),
    });
    assert_eq!(picked(&session), vec![6, 7, 8]);

    // 全部を選ぶのは、見えている部品だけ。基準は、見えていれば今のまま。
    session.apply(Command::SetVisible {
        node: NodeId(5),
        visible: false,
    });
    session.apply(Command::Select(Some(NodeId(3))));
    session.apply(Command::SelectAll);
    assert_eq!(picked(&session), vec![0, 1, 2, 3, 4, 9, 10, 11]);
    assert_eq!(session.selection, Some(NodeId(3)));
    assert_eq!(session.status_text, "部品 8 個を選びました");
    // 根は一番上の1つ（親と子が両方選ばれていれば、親だけ）。
    assert_eq!(session.selection_roots(), vec![NodeId(0)]);
    // 基準が見えていなければ、最後の部品が基準になる。
    session.apply(Command::Select(Some(NodeId(6))));
    session.apply(Command::SelectAll);
    assert_eq!(session.selection, Some(NodeId(11)));
}

#[test]
fn selection_follows_the_same_parts_through_a_structure_change() {
    let mut session = sample_session();
    // 腕（9・10）を複製すると、写しが 11・12 に入り、ランプは 13 へずれる。
    session.apply(Command::Select(Some(NodeId(9))));
    session.apply(Command::DuplicateSelected);
    assert_eq!(session.doc.as_ref().unwrap().name(NodeId(13)), "lamp");
    session.apply(Command::Select(Some(NodeId(13))));
    toggle(&mut session, 3);
    assert_eq!(names(&session), ["wheel_FL", "lamp"]);
    // 取り消すと写しが消えて番号が戻る。選択は同じ部品を指したまま、基準も同じ。
    session.apply(Command::Undo);
    assert_eq!(session.doc.as_ref().unwrap().node_count(), 12);
    assert_eq!(picked(&session), vec![3, 11]);
    assert_eq!(names(&session), ["wheel_FL", "lamp"]);
    assert_eq!(session.selection, Some(NodeId(3)));
    // やり直すと、複製の直後と同じく写しが選ばれる（1個）。
    session.apply(Command::Redo);
    assert_eq!(picked(&session), vec![11]);
    assert_eq!(session.doc.as_ref().unwrap().name(NodeId(11)), "arm コピー");
}

#[test]
fn removed_parts_drop_out_of_the_selection() {
    let mut session = sample_session();
    session.apply(Command::Select(Some(NodeId(9))));
    session.apply(Command::DuplicateSelected);
    // 写し（11）とランプ（13）を選んでから、複製を取り消す。写しは消え、ランプだけが残る。
    toggle(&mut session, 13);
    assert_eq!(picked(&session), vec![11, 13]);
    session.apply(Command::Undo);
    assert_eq!(names(&session), ["lamp"]);
    assert_eq!(session.selection, Some(NodeId(11)));
}

#[test]
fn shift_click_in_the_view_adds_and_a_miss_keeps_the_selection() {
    let mut session = support::session();
    let near = support::ndc_of(&session, support::NEAR_CENTER, 0.0, 0.0);
    // 手前の箱の外で、奥の箱が見える所（透視で奥は小さいので、手前の縁のすぐ外は背景）。
    let miss = Vec2::new(0.95, 0.95);
    session.apply(Command::ViewClickAdd { ndc: near });
    assert_eq!(picked(&session), vec![0]);
    session.apply(Command::Select(Some(NodeId(1))));
    session.apply(Command::ViewClickAdd { ndc: near });
    assert_eq!(picked(&session), vec![0, 1]);
    assert_eq!(session.selection, Some(NodeId(0)));
    // 何も無い所の Shift とクリックは、選択を変えない（素のクリックは外す）。
    session.apply(Command::ViewClickAdd { ndc: miss });
    assert_eq!(picked(&session), vec![0, 1]);
    // もう一度押すと外れる。
    session.apply(Command::ViewClickAdd { ndc: near });
    assert_eq!(picked(&session), vec![1]);
    session.apply(Command::ViewClick { ndc: miss });
    assert!(picked(&session).is_empty());
}

#[test]
fn shift_click_places_points_with_the_measure_tool() {
    use model_reviewer::command::Tool;
    let mut session = support::session();
    session.apply(Command::Select(Some(NodeId(1))));
    session.apply(Command::SetTool(Tool::Measure));
    let near = support::ndc_of(&session, support::NEAR_CENTER, 0.0, 0.0);
    session.apply(Command::ViewClickAdd { ndc: near });
    // 計測の点を置き、選択は変えない。
    assert!(session.measurement.first.is_some());
    assert_eq!(picked(&session), vec![1]);
}

#[test]
fn extent_and_fit_cover_the_whole_selection() {
    let mut session = sample_session();
    session.apply(Command::Select(Some(NodeId(3))));
    let single = selection_dims(&session).unwrap();
    assert_eq!(single.count, 1);
    toggle(&mut session, 7);
    let both = selection_dims(&session).unwrap();
    assert_eq!(both.count, 2);
    assert!(both.shape.is_none());
    let doc = session.doc.as_ref().unwrap();
    let union = doc
        .subtree_bounds(NodeId(3))
        .union(doc.subtree_bounds(NodeId(7)));
    let size = union.max - union.min;
    assert_eq!(both.extent, Some(size.to_array()));
    assert!(both.extent.unwrap()[0] >= single.extent.unwrap()[0]);
    assert_eq!(session.selection_bounds().min, union.min);
    // 「選択を表示」は選択全体の外形に寄る（基準だけに寄らない）。
    session.apply(Command::FitSelection);
    let whole = session.camera;
    session.apply(Command::Select(Some(NodeId(7))));
    session.apply(Command::FitSelection);
    assert!(session.camera.distance < whole.distance);
    assert!(whole.target.distance(union.center()) < 1.0e-4);
}

#[test]
fn a_selection_written_directly_is_adopted_as_a_single_one() {
    // 既存の試験は `selection` へ直に書く。次の `apply` で、基準1個の集合として受け入れる。
    let mut session = sample_session();
    toggle(&mut session, 3);
    toggle(&mut session, 4);
    session.selection = Some(NodeId(9));
    assert_eq!(picked(&session), vec![9]);
    assert_eq!(session.selection_roots(), vec![NodeId(9)]);
    session.apply(Command::FitSelection);
    assert_eq!(picked(&session), vec![9]);
    assert_eq!(session.selection, Some(NodeId(9)));
}

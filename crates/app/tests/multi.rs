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
    assert_eq!(&*session.selection_roots(), [NodeId(0)]);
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
    assert_eq!(&*session.selection_roots(), [NodeId(9)]);
    session.apply(Command::FitSelection);
    assert_eq!(picked(&session), vec![9]);
    assert_eq!(session.selection, Some(NodeId(9)));
}

// ---- 操作を選択の全部に当てる（1個・複数・親子まじり）

/// 文書と表示の設定をビット単位で比べるための文字列。
fn snapshot(session: &Session) -> String {
    let doc = session.doc.as_ref().unwrap();
    let mut out = String::new();
    for (index, node) in doc.nodes().iter().enumerate() {
        out.push_str(&format!("{node:?} {:?}\n", doc.draws(NodeId(index as u32))));
    }
    let hidden: Vec<u32> = session
        .review
        .as_ref()
        .unwrap()
        .visibility
        .hidden_own()
        .map(|id| id.0)
        .collect();
    out.push_str(&format!("{hidden:?}"));
    out
}

/// 選び方3通り: 1個（車輪）、複数（親の違う車輪とランプ）、親子まじり（腕と、その子の腕の先）。
fn cases() -> [(&'static str, Vec<u32>); 3] {
    [
        ("1個", vec![3]),
        ("複数", vec![3, 11]),
        ("親子まじり", vec![9, 10]),
    ]
}

fn select(session: &mut Session, ids: &[u32]) {
    session.apply(Command::Select(None));
    for id in ids {
        toggle(session, *id);
    }
}

/// 操作 → 取り消し → やり直しで、文書がビット単位に戻り、選択も操作の前へ戻ることを確かめる。
/// 履歴は1回分だけ増える。返すのは、操作の後の状態にした `Session`。
fn round_trip(case: &str, ids: &[u32], op: impl Fn(&mut Session)) -> Session {
    let mut session = sample_session();
    select(&mut session, ids);
    let before = snapshot(&session);
    let picked_before = picked(&session);
    let primary_before = session.selection;
    op(&mut session);
    let after = snapshot(&session);
    assert_ne!(after, before, "{case}: 文書が変わっていない");
    assert_eq!(session.history.len(), 1, "{case}: 履歴は1回分");
    // 写しを選び直す操作（複製）か。
    let copied = names(&session).iter().any(|name| name.ends_with("コピー"));
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), before, "{case}: 取り消しで戻らない");
    if ids.len() == 1 && copied {
        // 1個の複製は、0.1.0 と同じ（写しを選び、取り消すと選択は外れる）。
        assert!(picked(&session).is_empty(), "{case}");
    } else {
        assert_eq!(picked(&session), picked_before, "{case}: 選択が戻らない");
        assert_eq!(session.selection, primary_before, "{case}: 基準が戻らない");
    }
    session.apply(Command::Redo);
    assert_eq!(
        snapshot(&session),
        after,
        "{case}: やり直しで同じにならない"
    );
    session
}

fn world_x(session: &Session, key: u64) -> f32 {
    let doc = session.doc.as_ref().unwrap();
    let id = doc.id_of(model_reviewer_core::doc::NodeKey(key)).unwrap();
    doc.world(id).translation.x
}

#[test]
fn arrows_move_every_root_once() {
    use model_reviewer::command::{Axis, Tool};
    let start = sample_session();
    for (case, ids) in cases() {
        let session = round_trip(case, &ids, |session| {
            session.apply(Command::SetTool(Tool::Move));
            session.apply(Command::Nudge {
                axis: Axis::X,
                sign: 1,
                fine: false,
            });
        });
        // どの部品も同じだけ動く。親と子が両方選ばれていても、子が動くのは親の動きの1回だけ。
        let step = world_x(&session, u64::from(ids[0])) - world_x(&start, u64::from(ids[0]));
        assert!(step > 0.0, "{case}");
        for key in 0..12u64 {
            let moved = world_x(&session, key) - world_x(&start, key);
            let expect = match (case, key) {
                ("1個", 3) | ("複数", 3 | 11) | ("親子まじり", 9 | 10) => step,
                _ => 0.0,
            };
            assert!((moved - expect).abs() < 1.0e-5, "{case} {key}: {moved}");
        }
        // 1個のときの履歴は、選択が1つだった頃と同じ大きさ（`SetLocal` 1つ）。
        if case == "1個" {
            assert_eq!(session.history.bytes(), 224);
        }
    }
}

#[test]
fn key_entry_moves_every_root_and_refuses_axis_scale() {
    use model_reviewer::command::{Axis, KeyInput, Tool};
    let start = sample_session();
    for (case, ids) in cases() {
        let session = round_trip(case, &ids, |session| {
            session.apply(Command::SetTool(Tool::Move));
            session.apply(Command::BeginKeyTransform(Axis::X));
            session.apply(Command::KeyTransformInput(KeyInput::Char('2')));
            session.apply(Command::CommitTransform);
        });
        for id in &ids {
            let moved = world_x(&session, u64::from(*id)) - world_x(&start, u64::from(*id));
            assert!((moved - 2.0).abs() < 1.0e-4, "{case} {id}: {moved}");
        }
    }
    // 複数のとき、軸ごとの拡大は始めずに理由を出す（1個なら始まる）。
    let mut session = sample_session();
    select(&mut session, &[3, 11]);
    session.apply(Command::SetTool(Tool::Scale));
    session.apply(Command::BeginKeyTransform(Axis::X));
    assert!(session.transform.is_none());
    assert!(
        session.status_text.contains("同じ倍率"),
        "{}",
        session.status_text
    );
    select(&mut session, &[3]);
    session.apply(Command::BeginKeyTransform(Axis::X));
    assert!(session.transform.is_some());
}

#[test]
fn handles_drag_every_root_and_only_uniform_scale_is_offered() {
    use model_reviewer::command::{Handle, Tool};
    use model_reviewer::session::{GIZMO_SIZE, gizmo_frame};
    use model_reviewer::ui::gizmo_view::grab_points;
    let mut session = sample_session();
    select(&mut session, &[3, 11]);
    session.apply(Command::SetTool(Tool::Move));
    let view = [VIEW[0] as f32, VIEW[1] as f32];
    let frame = gizmo_frame(&session, view, GIZMO_SIZE).unwrap();
    // 中心は選択全体の外形の中心。
    let center = session.selection_bounds().center();
    assert!(frame.pivot.distance(center) < 1.0e-4);
    let ndc = |p: Vec2| Vec2::new(p.x / view[0] * 2.0 - 1.0, 1.0 - p.y / view[1] * 2.0);
    let grab = grab_points(session.tool, &frame)
        .into_iter()
        .find(|(handle, _)| *handle == Handle::MoveX)
        .unwrap()
        .1;
    let before = snapshot(&session);
    session.apply(Command::BeginTransform {
        handle: Handle::MoveX,
        ndc: ndc(grab),
    });
    let transform = session.transform.as_ref().unwrap();
    assert_eq!(transform.roots.len(), 2);
    // 変形の途中は、どちらの部品も「動いている」。文書はまだ変わらない。
    assert!(session.transform_moves(NodeId(3)) && session.transform_moves(NodeId(11)));
    assert!(!session.transform_moves(NodeId(4)));
    session.apply(Command::DragTransform {
        ndc: ndc(grab) + Vec2::new(0.15, 0.0),
    });
    assert_eq!(snapshot(&session), before);
    session.apply(Command::CommitTransform);
    assert_ne!(snapshot(&session), before);
    assert_eq!(session.history.len(), 1);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), before);
    assert_eq!(picked(&session), vec![3, 11]);

    // 複数のときの拡大は、全体を同じ倍率で拡大するハンドルだけ。
    session.apply(Command::SetTool(Tool::Scale));
    session.apply(Command::BeginTransform {
        handle: Handle::ScaleX,
        ndc: Vec2::ZERO,
    });
    assert!(session.transform.is_none());
    assert!(session.status_text.contains("同じ倍率"));
}

#[test]
fn duplicate_copies_every_root_once() {
    for (case, ids) in cases() {
        let session = round_trip(case, &ids, |session| {
            session.apply(Command::DuplicateSelected);
        });
        let doc = session.doc.as_ref().unwrap();
        let copies: Vec<&str> = doc
            .nodes()
            .iter()
            .map(|node| &*node.name)
            .filter(|name| name.ends_with("コピー"))
            .collect();
        match case {
            "1個" => {
                assert_eq!(copies, ["wheel_FL コピー"]);
                assert_eq!(doc.node_count(), 13);
            }
            "複数" => {
                assert_eq!(copies, ["wheel_FL コピー", "lamp コピー"]);
                assert_eq!(doc.node_count(), 14);
                // 写しは、それぞれ元の直後に入る。
                assert_eq!(doc.name(NodeId(4)), "wheel_FL コピー");
                assert_eq!(doc.name(NodeId(13)), "lamp コピー");
            }
            _ => {
                // 親と子が両方選ばれていても、写しは親の部分木の1つだけ。
                assert_eq!(copies, ["arm コピー"]);
                assert_eq!(doc.node_count(), 14);
            }
        }
        let count = copies.len();
        // 複製の直後も、やり直しの後も、写しの全部を選ぶ（共通の要件2.2）。
        let mut session = session;
        let redone = names(&session);
        assert_eq!(redone.len(), count, "{case}");
        assert!(redone.iter().all(|name| name.ends_with("コピー")), "{case}");
        let primary_after_redo = session.selection;
        session.apply(Command::Undo);
        select(&mut session, &ids);
        session.apply(Command::DuplicateSelected);
        let selected = names(&session);
        assert_eq!(selected.len(), count, "{case}");
        assert!(selected.iter().all(|name| name.ends_with("コピー")));
        assert_eq!(session.selection, primary_after_redo, "{case}: 基準が違う");
        if case == "複数" {
            assert_eq!(session.status_text, "部品 2 個を複製しました");
        }
    }
}

/// 全部を非表示にした後の全選択は、見えない部品を選んだままにしない（そのまま削除できてしまう）。
#[test]
fn select_all_with_nothing_visible_clears_the_selection() {
    let mut session = sample_session();
    session.apply(Command::SelectAll);
    session.apply(Command::HideSelected);
    assert!(!picked(&session).is_empty());
    session.apply(Command::SelectAll);
    assert_eq!(session.status_text, "選べる部品がありません");
    assert!(picked(&session).is_empty());
    assert_eq!(session.selection, None);
    let count = session.doc.as_ref().unwrap().node_count();
    session.apply(Command::DeleteSelected);
    assert_eq!(session.doc.as_ref().unwrap().node_count(), count);
    assert_eq!(session.history.len(), 1);
}

#[test]
fn delete_removes_every_root_once() {
    for (case, ids) in cases() {
        let session = round_trip(case, &ids, |session| {
            session.apply(Command::DeleteSelected);
        });
        let count = session.doc.as_ref().unwrap().node_count();
        let expect = match case {
            "1個" => 11,
            _ => 10,
        };
        assert_eq!(count, expect, "{case}");
        assert!(picked(&session).is_empty());
    }
    // 書きかけの注釈が、どの根の範囲にあっても断る。
    let mut session = sample_session();
    session.apply(Command::SetAnnotateMode(true));
    let doc = session.doc.as_ref().unwrap();
    let center = doc.subtree_bounds(NodeId(11)).center();
    let ndc = session
        .camera
        .project(center, VIEW[0] as f32 / VIEW[1] as f32)
        .expect("ランプは視野の中");
    session.apply(Command::ViewClick { ndc });
    let draft = session.draft.as_ref().expect("下書き").node;
    let other = if draft == NodeId(3) { 4 } else { 3 };
    select(&mut session, &[other, draft.0]);
    session.apply(Command::DeleteSelected);
    assert_eq!(session.doc.as_ref().unwrap().node_count(), 12);
    assert!(session.status_text.contains("書きかけの注釈"));
}

#[test]
fn hide_and_color_apply_to_every_root() {
    for (case, ids) in cases() {
        let session = round_trip(case, &ids, |session| {
            session.apply(Command::HideSelected);
        });
        let hidden: Vec<u32> = session
            .review
            .as_ref()
            .unwrap()
            .visibility
            .hidden_own()
            .map(|id| id.0)
            .collect();
        let expect = match case {
            "1個" => vec![3],
            "複数" => vec![3, 11],
            _ => vec![9],
        };
        assert_eq!(hidden, expect, "{case}");

        let session = round_trip(case, &ids, |session| {
            session.apply(Command::SetColor([0.0, 1.0, 0.0]));
        });
        let doc = session.doc.as_ref().unwrap();
        for root in session.selection_roots().iter() {
            for index in doc.subtree(*root) {
                for draw in doc.draws(NodeId(index)) {
                    assert_eq!(draw.base_color[..3], [0.0, 1.0, 0.0], "{case}");
                }
            }
        }
        // 色の欄は、根の全部が同じ色なら、その色を出す。
        let view = model_reviewer::session::selection_color(&session).unwrap();
        assert_eq!(
            view.state,
            model_reviewer::session::ColorState::One([0, 255, 0]),
            "{case}"
        );
    }
    // 選んでいない部品の色は変わらない。
    let mut session = sample_session();
    select(&mut session, &[3, 11]);
    let other = session.doc.as_ref().unwrap().draws(NodeId(4))[0].base_color;
    session.apply(Command::SetColor([1.0, 0.0, 0.0]));
    assert_eq!(
        session.doc.as_ref().unwrap().draws(NodeId(4))[0].base_color,
        other
    );
}

#[test]
fn number_fields_are_for_a_single_part() {
    use model_reviewer::command::Trs;
    let mut session = sample_session();
    select(&mut session, &[3, 11]);
    let before = snapshot(&session);
    let trs = Trs {
        translation: glam::Vec3::new(5.0, 5.0, 5.0),
        ..Trs::default()
    };
    session.apply(Command::PreviewLocal(trs));
    assert!(session.transform.is_none());
    session.apply(Command::CommitLocal(trs));
    assert_eq!(snapshot(&session), before);
    assert!(session.history.is_empty());
}

#[test]
fn notes_and_new_documents_reset_the_selection_through_the_one_writer() {
    let mut session = sample_session();
    // ランプの面に注釈を登録する。
    session.apply(Command::SetAnnotateMode(true));
    let doc = session.doc.as_ref().unwrap();
    let center = doc.subtree_bounds(NodeId(11)).center();
    let ndc = session
        .camera
        .project(center, VIEW[0] as f32 / VIEW[1] as f32)
        .unwrap();
    session.apply(Command::ViewClick { ndc });
    session.apply(Command::CommitDraft {
        text: "確認".to_owned(),
    });
    let note = session.review.as_ref().unwrap().annotations[0].clone();
    // 登録すると、注釈の部品1個が選ばれる。
    assert_eq!(picked(&session), vec![note.node.0]);
    session.apply(Command::SetAnnotateMode(false));
    // 複数を選ぶと、注釈の選択は外れる。注釈を選ぶと、その部品1個に戻る。
    select(&mut session, &[3, 4]);
    assert_eq!(session.selected_annotation, None);
    session.apply(Command::SelectAnnotation(Some(note.id)));
    assert_eq!(picked(&session), vec![note.node.0]);
    assert_eq!(session.selected_annotation, Some(note.id));
    // 変形の途中に選択を替えると、変形をやめる。
    use model_reviewer::command::{Axis, Tool};
    select(&mut session, &[3, 4]);
    session.apply(Command::SetTool(Tool::Move));
    session.apply(Command::BeginKeyTransform(Axis::X));
    assert!(session.transform.is_some());
    toggle(&mut session, 7);
    assert!(session.transform.is_none());
    // 新規の文書（開くのと同じ受け渡し）は、集合ごと空にする。
    session.mark_saved();
    session.apply(Command::NewDocument);
    assert!(picked(&session).is_empty());
    assert_eq!(session.selection, None);
    assert!(session.selection_roots().is_empty());
}

// ---- 画面とキー（幅 960 の画面ごと動かす）

#[test]
fn command_a_selects_everything_except_while_typing() {
    use egui_kittest::kittest::Queryable;
    let (mut harness, seen) = support::harness(sample_session(), egui::vec2(960.0, 640.0));
    harness.run();
    support::hover_view(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert_eq!(harness.state().picked_count(), 12);
    assert!(seen.lock().unwrap().contains(&Command::SelectAll));
    // Esc で、選択を全部外す。
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(harness.state().picked_count(), 0);

    // 入力欄に入力位置がある間は、文字の全選択になる（部品は選ばない）。
    seen.lock().unwrap().clear();
    let name =
        support::widget_rect(&harness, model_reviewer::ui::ids::VIEWS_NAME).expect("視点の名前");
    support::click(&mut harness, name.center());
    harness.run();
    assert!(harness.ctx.text_edit_focused());
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert_eq!(harness.state().picked_count(), 0);
    assert!(!seen.lock().unwrap().contains(&Command::SelectAll));
    let _ = harness.query_by_label("部品");
}

/// F2 は基準の部品の行で名前の入力を始める。入力中のキーは入力欄のもので、Esc は入力だけを
/// やめる（選択は外れない）。
#[test]
fn f2_renames_the_primary_part_and_escape_only_leaves_the_field() {
    use model_reviewer::ui::ids;
    let (mut harness, seen) = support::harness(sample_session(), egui::vec2(960.0, 640.0));
    harness.state_mut().apply(Command::Select(Some(NodeId(3))));
    harness.state_mut().apply(Command::SelectToggle(NodeId(11)));
    harness.run();
    let before = harness
        .state()
        .doc
        .as_ref()
        .unwrap()
        .name(NodeId(11))
        .to_owned();
    support::hover_view(&mut harness);
    harness.key_press(egui::Key::F2);
    harness.run();
    assert!(
        harness.ctx.text_edit_focused(),
        "名前の入力欄に入力位置がある"
    );
    assert!(support::widget_rect(&harness, ids::PARTS_RENAME).is_some());

    // 打った字は名前になり、道具の切り替え（M）や全選択（Cmd+A）は働かない。
    seen.lock().unwrap().clear();
    harness.key_press(egui::Key::M);
    harness.event(egui::Event::Text("M".to_owned()));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    assert!(
        seen.lock().unwrap().is_empty(),
        "{:?}",
        seen.lock().unwrap()
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
    assert!(support::widget_rect(&harness, ids::PARTS_RENAME).is_none());
    assert_eq!(picked(harness.state()), vec![3, 11], "選択はそのまま");
    assert_eq!(
        harness.state().doc.as_ref().unwrap().name(NodeId(11)),
        before
    );
    assert!(harness.state().history.is_empty());

    // もう一度始めて、Enter で確定する。対象は基準の部品（最後に足した 11）。
    harness.key_press(egui::Key::F2);
    harness.run();
    harness.event(egui::Event::Text("右のランプ".to_owned()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        harness.state().doc.as_ref().unwrap().name(NodeId(11)),
        "右のランプ"
    );
    assert_eq!(harness.state().history.len(), 1);
    assert_eq!(picked(harness.state()), vec![3, 11]);
}

#[test]
fn several_parts_show_a_count_instead_of_number_fields() {
    use egui_kittest::kittest::Queryable;
    use model_reviewer::ui::ids;
    let (mut harness, _) = support::harness(sample_session(), egui::vec2(960.0, 640.0));
    harness.state_mut().apply(Command::Select(Some(NodeId(3))));
    harness.run();
    // 1個のときは、今までどおり数値の欄が出る。
    assert!(support::widget_rect(&harness, ids::INSPECTOR_POS_X).is_some());
    assert_eq!(harness.query_all_by_label("2 個を選択").count(), 0);

    harness.state_mut().apply(Command::SelectToggle(NodeId(11)));
    harness.run();
    // 2個以上は、数値の欄の代わりに「N 個を選択」。右のパネルと状態欄の両方に出る。
    assert!(support::widget_rect(&harness, ids::INSPECTOR_POS_X).is_none());
    let labels: Vec<egui::Rect> = harness
        .query_all_by_label("2 個を選択")
        .map(|node| node.rect())
        .collect();
    assert_eq!(labels.len(), 2, "右のパネルと状態欄");
    // 幅 960 の画面の中に収まり、互いに重ならない。
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 640.0));
    for rect in &labels {
        assert!(screen.contains_rect(*rect), "{rect:?}");
    }
    assert!(!labels[0].intersects(labels[1]));
    // 外形は選択全体。図形の寸法の欄は出ない。
    let dims = model_reviewer::session::selection_dims(harness.state()).unwrap();
    assert_eq!(dims.count, 2);
    assert!(dims.shape.is_none());
}

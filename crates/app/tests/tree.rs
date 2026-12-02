//! 部品ツリー。GPUは使わない。

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use egui_kittest::kittest::Queryable;
use glam::Affine3A;
use model_reviewer::command::Command;
use model_reviewer::session::Session;
use model_reviewer_core::math::Aabb;
use model_reviewer_core::review::ReviewState;
use model_reviewer_core::scene::{Model, ModelStats, Node, NodeId};
use model_reviewer_core::texture::Textures;

fn node(name: &str, parent: Option<NodeId>, subtree_end: u32, depth: u32) -> Node {
    Node {
        name: name.to_owned(),
        gltf_index: subtree_end,
        parent,
        subtree_end,
        depth,
        local: Affine3A::IDENTITY,
        world: Affine3A::IDENTITY,
        draws: 0..0,
        world_aabb: Aabb::empty(),
    }
}

fn install(session: &mut Session, nodes: Vec<Node>) {
    let count = nodes.len() as u32;
    let model = Arc::new(Model {
        textures: Textures::default(),
        nodes,
        draws: Vec::new(),
        primitives: Vec::new(),
        bounds: Aabb::empty(),
        stats: ModelStats {
            nodes: count,
            ..ModelStats::default()
        },
        warnings: Vec::new(),
        source: Default::default(),
    });
    session.review = Some(ReviewState::new(&model));
    session.set_model(model);
}

fn family() -> Session {
    let mut session = Session::default();
    install(
        &mut session,
        vec![
            node("assembly", None, 3, 0),
            node("arm", Some(NodeId(0)), 3, 1),
            node("arm_tip", Some(NodeId(1)), 3, 2),
        ],
    );
    session
}

fn harness(session: Session) -> egui_kittest::Harness<'static, Session> {
    harness_with_step(session, None)
}

/// `step_dt` を渡すと、1回の更新で進む時刻を変える（ダブルクリックは、2回のクリックの間が
/// 短くないと成り立たない）。
fn harness_with_step(
    session: Session,
    step_dt: Option<f32>,
) -> egui_kittest::Harness<'static, Session> {
    let mut builder = egui_kittest::Harness::builder();
    if let Some(dt) = step_dt {
        builder = builder.with_step_dt(dt);
    }
    builder
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_size(egui::vec2(320.0, 360.0))
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, session| {
                let mut commands = Vec::new();
                model_reviewer::ui::tree::show(ui, session, &mut commands);
                for command in commands {
                    session.apply(command);
                }
            },
            session,
        )
}

#[test]
fn hiding_a_parent_keeps_each_child_flag_until_show_all() {
    let mut session = family();
    session.apply(Command::SetVisible {
        node: NodeId(0),
        visible: false,
    });
    let visibility = &session.review.as_ref().unwrap().visibility;
    assert!(!visibility.effective(NodeId(0)));
    assert!(!visibility.effective(NodeId(1)));
    assert!(!visibility.effective(NodeId(2)));
    assert!(visibility.own(NodeId(1)));
    assert!(visibility.own(NodeId(2)));
    assert!(session.unsaved());
    let dirty = session.take_scene_dirty();
    assert!(dirty.instances);
    assert!(!dirty.selection);

    session.mark_saved();
    session.apply(Command::SetVisible {
        node: NodeId(2),
        visible: false,
    });
    assert!(!session.review.as_ref().unwrap().visibility.own(NodeId(2)));
    session.take_scene_dirty();

    session.apply(Command::SetVisible {
        node: NodeId(0),
        visible: true,
    });
    let visibility = &session.review.as_ref().unwrap().visibility;
    assert!(visibility.own(NodeId(0)));
    assert!(visibility.effective(NodeId(1)));
    assert!(!visibility.own(NodeId(2)));
    assert!(!visibility.effective(NodeId(2)));

    session.mark_saved();
    session.apply(Command::ShowAll);
    let visibility = &session.review.as_ref().unwrap().visibility;
    assert!(visibility.own(NodeId(2)) && visibility.effective(NodeId(2)));
    assert!(session.unsaved());
    assert!(session.take_scene_dirty().instances);

    session.mark_saved();
    session.apply(Command::ShowAll);
    assert!(!session.unsaved());
    assert!(!session.take_scene_dirty().any());

    session.apply(Command::SetVisible {
        node: NodeId(1),
        visible: false,
    });
    session.take_scene_dirty();
    session.mark_saved();
    session.apply(Command::SetVisible {
        node: NodeId(1),
        visible: false,
    });
    assert!(!session.unsaved());
    assert!(!session.take_scene_dirty().any());

    session.apply(Command::HideSelected);
    assert!(!session.unsaved());

    session.apply(Command::Select(Some(NodeId(1))));
    assert!(!session.unsaved());
    let dirty = session.take_scene_dirty();
    assert!(dirty.selection);
    assert!(!dirty.instances);
    session.apply(Command::Select(Some(NodeId(1))));
    assert!(!session.take_scene_dirty().any());

    session.apply(Command::SetVisible {
        node: NodeId(9),
        visible: false,
    });
    assert!(!session.take_scene_dirty().any());
}

#[test]
fn tree_paints_only_the_rows_on_screen_and_scrolls_to_a_selection() {
    const MANY: u32 = 100_000;
    let mut nodes = Vec::with_capacity(MANY as usize);
    for index in 0..MANY {
        let name = if index == 80_000 { "target-row" } else { "n" };
        nodes.push(node(name, None, index + 1, 0));
    }
    let mut session = Session::default();
    install(&mut session, nodes);
    let painted = Rc::new(Cell::new(0usize));
    let painted_ui = Rc::clone(&painted);
    let mut harness = egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_size(egui::vec2(280.0, 240.0))
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            move |ui, session| {
                let mut commands = Vec::new();
                painted_ui.set(model_reviewer::ui::tree::show(ui, session, &mut commands));
                for command in commands {
                    session.apply(command);
                }
            },
            session,
        );
    let rows = painted.get();
    assert!(rows > 0, "行が描かれていません");
    assert!(
        rows.saturating_mul(100) < MANY as usize,
        "画面分を超えて {rows} 行描いています"
    );
    assert_eq!(harness.query_all_by_label("n").count(), rows);
    assert!(harness.query_by_label("target-row").is_none());

    harness.state_mut().selection = Some(NodeId(80_000));
    harness.step();
    harness.get_by_label("target-row");
    let rows = painted.get();
    assert!(rows > 0 && rows.saturating_mul(100) < MANY as usize);
}

#[test]
fn eye_hides_descendants_and_show_all_restores_them() {
    let mut harness = harness(family());
    harness.get_by_label("表示 assembly").click();
    harness.step();
    harness.step();
    harness.get_by_label("親により非表示 arm");
    harness.get_by_label("親により非表示 arm_tip");
    assert!(harness.state().selection.is_none());
    assert!(harness.state().unsaved());

    harness.get_by_label("すべて表示").click();
    harness.step();
    harness.step();
    harness.get_by_label("表示 arm");
    harness.get_by_label("表示 arm_tip");
    assert!(
        harness
            .state()
            .review
            .as_ref()
            .unwrap()
            .visibility
            .effective(NodeId(2))
    );
}

#[test]
fn a_self_hidden_row_stays_distinct_when_its_parent_is_hidden() {
    let mut session = family();
    session.apply(Command::SetVisible {
        node: NodeId(2),
        visible: false,
    });
    session.apply(Command::SetVisible {
        node: NodeId(0),
        visible: false,
    });
    let harness = harness(session);
    harness.get_by_label("非表示 arm_tip");
    harness.get_by_label("親により非表示 arm");
    assert!(harness.query_by_label("親により非表示 arm_tip").is_none());
}

#[test]
fn choosing_a_row_selects_it_and_collapsing_hides_its_children() {
    let mut harness = harness(family());
    harness.get_by_label("arm").click();
    harness.step();
    assert_eq!(harness.state().selection, Some(NodeId(1)));
    assert!(!harness.state().unsaved());

    harness.get_by_label("開閉 assembly").click();
    harness.step();
    harness.step();
    assert!(harness.query_by_label("arm").is_none());
    harness.get_by_label("assembly");
}

#[test]
fn fitted_list_keeps_the_top_row_when_the_last_row_is_selected() {
    let mut harness = harness(family());
    harness.get_by_label("assembly");
    harness.state_mut().selection = Some(NodeId(2));
    harness.step();
    let top = harness.get_by_label("assembly").rect().top();
    let selected = harness.get_by_label("arm_tip").rect().top();
    assert!(selected > top, "収まる一覧なのに先頭がずれています");
}

#[test]
fn offscreen_row_scrolls_into_view_without_jumping_to_the_top() {
    const MANY: u32 = 40;
    let mut nodes = Vec::new();
    for index in 0..MANY {
        nodes.push(node(&format!("row-{index}"), None, index + 1, 0));
    }
    let mut session = Session::default();
    install(&mut session, nodes);
    let mut harness = egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_size(egui::vec2(280.0, 280.0))
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, session| {
                let mut commands = Vec::new();
                model_reviewer::ui::tree::show(ui, session, &mut commands);
                for command in commands {
                    session.apply(command);
                }
            },
            session,
        );
    harness.get_by_label("row-0");
    let hidden = (0..MANY)
        .find(|index| {
            harness
                .query_by_label(format!("row-{index}").as_str())
                .is_none()
        })
        .expect("画面外の行がありません");
    assert!(hidden >= 3, "比較できる手前の行がありません");
    harness.state_mut().selection = Some(NodeId(hidden));
    harness.step();
    let target_label = format!("row-{hidden}");
    let target = harness.get_by_label(target_label.as_str()).rect().top();
    let earlier = harness.get_by_label("row-2").rect().top();
    assert!(target > earlier, "選択行を先頭へ送っています");
}

/// 開閉の記憶は部品の鍵で持つ。前に部品が入って並びがずれても、畳んだ部品が畳まれたまま。
#[test]
fn collapsed_rows_follow_the_part_when_the_order_shifts() {
    use model_reviewer_core::doc::Place;

    let mut harness = harness(family());
    harness.get_by_label("開閉 arm").click();
    harness.step();
    harness.step();
    assert!(harness.query_by_label("arm_tip").is_none());

    let session = harness.state_mut();
    let doc = session.doc.as_mut().expect("文書");
    let root = doc.key(NodeId(0)).unwrap();
    let arm = doc.key(NodeId(1)).unwrap();
    let (_, piece) = doc.duplicate_subtree(arm).unwrap();
    let before_arm = Place {
        parent: Some(root),
        next_sibling: Some(arm),
    };
    doc.insert_subtree(before_arm, piece).unwrap();
    let review = ReviewState::new(&*doc);
    session.review = Some(review);
    harness.step();
    harness.step();

    // 並び: assembly, arm コピー, arm_tip（コピーの子・開いている）, arm（畳んだまま）。
    let tip = harness.get_by_label("arm_tip").rect().center().y;
    let original = harness.get_by_label("arm").rect().center().y;
    let copy = harness.get_by_label("arm コピー").rect().center().y;
    assert!(
        copy < tip && tip < original,
        "畳んだ部品が並びの番号に付いていった: コピー {copy} 子 {tip} 元 {original}"
    );
}

#[test]
fn list_follows_duplicate_delete_and_undo_through_commands() {
    let mut harness = harness(family());
    // arm を畳む。複製（元の直後）と削除と取り消しの後も、畳んだのは同じ arm のまま。
    harness.get_by_label("開閉 arm").click();
    harness.step();
    harness.step();
    harness.state_mut().apply(Command::Select(Some(NodeId(1))));
    harness.state_mut().apply(Command::DuplicateSelected);
    harness.step();
    harness.step();
    assert_eq!(harness.state().selection, Some(NodeId(3)), "複製が選ばれる");
    assert!(harness.query_by_label("arm コピー").is_some());
    assert_eq!(
        harness.query_all_by_label("arm_tip").count(),
        1,
        "元は畳んだまま・複製の子は開いている"
    );

    // 元の arm を消すと、行も消える。
    harness.state_mut().apply(Command::Select(Some(NodeId(1))));
    harness.state_mut().apply(Command::DeleteSelected);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("arm").is_none());
    assert!(harness.query_by_label("arm コピー").is_some());

    // 取り消すと戻り、畳んだ状態も戻る。
    harness.state_mut().apply(Command::Undo);
    harness.step();
    harness.step();
    assert_eq!(harness.state().selection, Some(NodeId(1)));
    let original = harness.get_by_label("arm").rect().center().y;
    let copy = harness.get_by_label("arm コピー").rect().center().y;
    assert!(original < copy, "元が先、複製が後");
    assert_eq!(harness.query_all_by_label("arm_tip").count(), 1);
    harness.state_mut().apply(Command::Undo);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("arm コピー").is_none());
    assert_eq!(harness.state().doc.as_ref().unwrap().nodes().len(), 3);
}

// ---- 名前を変える（ダブルクリックか F2 の合図で始め、Enter で確定、Esc で戻す）

/// 行をダブルクリックする。
fn double_click_row(harness: &mut egui_kittest::Harness<'static, Session>, label: &str) {
    // 前のクリックから間を空ける（続けて押すと、3回目・4回目のクリックに数えられる）。
    for _ in 0..40 {
        harness.step();
    }
    let pos = harness.get_by_label(label).rect().center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    // 2回のクリックを、続けた2回の更新で送る（試験台の1回の更新は 1/60 秒にしてある）。
    for _ in 0..2 {
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.step();
    }
    harness.step();
    harness.step();
}

fn name_of(harness: &egui_kittest::Harness<'static, Session>, id: u32) -> String {
    use model_reviewer_core::scene::SceneRead;
    harness
        .state()
        .doc
        .as_ref()
        .unwrap()
        .name(NodeId(id))
        .to_owned()
}

fn retype(harness: &mut egui_kittest::Harness<'static, Session>, text: &str) {
    assert!(
        harness.ctx.text_edit_focused(),
        "名前の入力欄に入力位置がある"
    );
    // 全部を選んでから打つと、前の名前を置き換える。
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    harness.event(egui::Event::Text(text.to_owned()));
    harness.step();
}

#[test]
fn double_click_renames_and_enter_commits() {
    let mut harness = harness_with_step(desk(), Some(1.0 / 60.0));
    double_click_row(&mut harness, "脚B");
    // 1回目のクリックで、その行が選ばれている。
    assert_eq!(harness.state().selection, Some(NodeId(3)));
    retype(&mut harness, "  右の脚  ");
    harness.key_press(egui::Key::Enter);
    harness.step();
    harness.step();
    // 前後の空白は落ちる。履歴の1回分になり、形の編集として未書き出しになる。
    assert_eq!(name_of(&harness, 3), "右の脚");
    assert_eq!(harness.state().history.len(), 1);
    assert!(harness.state().doc_unsaved());
    assert!(!harness.ctx.text_edit_focused());
    harness.get_by_label("右の脚");
    // 取り消しとやり直し。
    harness.state_mut().apply(Command::Undo);
    assert_eq!(name_of(&harness, 3), "脚B");
    harness.state_mut().apply(Command::Redo);
    assert_eq!(name_of(&harness, 3), "右の脚");
}

#[test]
fn escape_and_empty_names_keep_the_old_name() {
    let mut harness = harness_with_step(desk(), Some(1.0 / 60.0));
    // 合図（F2 が置くもの）で、基準の部品の行の入力が始まる。
    harness.state_mut().apply(Command::Select(Some(NodeId(4))));
    let request = egui::Id::unique(model_reviewer::ui::ids::PARTS_RENAME_REQUEST);
    harness.ctx.data_mut(|data| data.insert_temp(request, true));
    harness.step();
    harness.step();
    retype(&mut harness, "書きかけ");
    // 入力位置を手放す（Esc や、欄の外のクリック）と、名前は変わらない。
    harness
        .ctx
        .memory_mut(|memory| memory.surrender_focus(egui::Id::unique("parts.rename")));
    harness.step();
    harness.step();
    assert_eq!(name_of(&harness, 4), "脚C");
    assert!(harness.state().history.is_empty());
    harness.get_by_label("脚C");

    // Esc のキーでも戻る。入力欄は消え、行の表示に戻る。
    double_click_row(&mut harness, "脚C");
    assert!(harness.ctx.text_edit_focused());
    // 始めたときは今の名前が全部選ばれていて、打った字が置き換える。
    harness.event(egui::Event::Text("打ちかけ".to_owned()));
    harness.step();
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(!harness.ctx.text_edit_focused());
    assert_eq!(name_of(&harness, 4), "脚C");
    assert!(harness.state().history.is_empty());
    harness.get_by_label("脚C");

    // 始めたときに全部が選ばれているので、打った字だけが新しい名前になる。
    double_click_row(&mut harness, "脚C");
    harness.event(egui::Event::Text("左の脚".to_owned()));
    harness.step();
    harness.key_press(egui::Key::Enter);
    harness.step();
    harness.step();
    assert_eq!(name_of(&harness, 4), "左の脚");
    harness.state_mut().apply(Command::Undo);
    assert_eq!(name_of(&harness, 4), "脚C");
    assert!(harness.state().history.is_empty());

    // 空（空白だけ）の名前は受け付けず、理由を出す。
    double_click_row(&mut harness, "脚C");
    retype(&mut harness, "   ");
    harness.key_press(egui::Key::Enter);
    harness.step();
    harness.step();
    assert_eq!(name_of(&harness, 4), "脚C");
    assert!(harness.state().history.is_empty());
    assert_eq!(
        harness.state().status_text,
        model_reviewer::session::tree::EMPTY_NAME
    );
    // 同じ名前なら、履歴に積まない。
    harness.state_mut().apply(Command::Rename {
        node: NodeId(4),
        name: "脚C".to_owned(),
    });
    assert!(harness.state().history.is_empty());
}

// ---- 複数の行の選択（Cmd とクリックで足す・外す、Shift とクリックで範囲）

/// 0 台 ├1 脚A（2 先A）├3 脚B ├4 脚C └5 棚
fn desk() -> Session {
    let mut session = Session::default();
    install(
        &mut session,
        vec![
            node("台", None, 6, 0),
            node("脚A", Some(NodeId(0)), 3, 1),
            node("先A", Some(NodeId(1)), 3, 2),
            node("脚B", Some(NodeId(0)), 4, 1),
            node("脚C", Some(NodeId(0)), 5, 1),
            node("棚", Some(NodeId(0)), 6, 1),
        ],
    );
    session
}

/// 行を、修飾キーを付けて押す。
fn click_row(
    harness: &mut egui_kittest::Harness<'static, Session>,
    label: &str,
    modifiers: egui::Modifiers,
) {
    let pos = harness.get_by_label(label).rect().center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        });
    }
    harness.step();
    harness.step();
}

fn picked(harness: &egui_kittest::Harness<'static, Session>) -> Vec<u32> {
    harness
        .state()
        .picked_sorted()
        .iter()
        .map(|id| id.0)
        .collect()
}

#[test]
fn command_click_adds_and_removes_a_row() {
    let mut harness = harness(desk());
    click_row(&mut harness, "脚A", egui::Modifiers::NONE);
    assert_eq!(picked(&harness), vec![1]);
    click_row(&mut harness, "脚C", egui::Modifiers::COMMAND);
    click_row(&mut harness, "棚", egui::Modifiers::COMMAND);
    assert_eq!(picked(&harness), vec![1, 4, 5]);
    assert_eq!(harness.state().selection, Some(NodeId(5)));
    // 複数の間は、基準の行を言葉で見分けられる（色と印だけに頼らない）。
    harness.get_by_label("棚（基準）");
    harness.get_by_label("脚C");
    // もう一度押すと外れ、基準は1つ前に選んだ行へ移る。
    click_row(&mut harness, "棚（基準）", egui::Modifiers::COMMAND);
    assert_eq!(picked(&harness), vec![1, 4]);
    harness.get_by_label("脚C（基準）");
    // 素のクリックは、その行だけにする。1個のときは今までどおり（「基準」と付かない）。
    click_row(&mut harness, "脚B", egui::Modifiers::NONE);
    assert_eq!(picked(&harness), vec![3]);
    harness.get_by_label("脚B");
    assert!(harness.query_by_label("脚B（基準）").is_none());
}

#[test]
fn shift_click_selects_the_visible_rows_in_between() {
    let mut harness = harness(desk());
    click_row(&mut harness, "脚A", egui::Modifiers::NONE);
    click_row(&mut harness, "脚C", egui::Modifiers::SHIFT);
    // 脚A から 脚C までの見えている行。押した行が基準になる。
    assert_eq!(picked(&harness), vec![1, 2, 3, 4]);
    assert_eq!(harness.state().selection, Some(NodeId(4)));
    // 上へ向かっても同じ。
    click_row(&mut harness, "棚", egui::Modifiers::NONE);
    click_row(&mut harness, "脚B", egui::Modifiers::SHIFT);
    assert_eq!(picked(&harness), vec![3, 4, 5]);
    assert_eq!(harness.state().selection, Some(NodeId(3)));
    // 畳んだ行の子孫は、行として数えない（親が選ばれていれば、親と一緒に動く）。
    click_row(&mut harness, "脚A", egui::Modifiers::NONE);
    harness.get_by_label("開閉 脚A").click();
    harness.step();
    harness.step();
    click_row(&mut harness, "脚B", egui::Modifiers::NONE);
    click_row(&mut harness, "脚A", egui::Modifiers::SHIFT);
    assert_eq!(picked(&harness), vec![1, 3]);
    // 基準が無ければ、その行だけを選ぶ。
    harness.state_mut().apply(Command::Select(None));
    harness.step();
    click_row(&mut harness, "脚C", egui::Modifiers::SHIFT);
    assert_eq!(picked(&harness), vec![4]);
}

// ---- 行のドラッグ（親の付け替え）

fn center_of(harness: &egui_kittest::Harness<'static, Session>, label: &str) -> egui::Pos2 {
    harness.get_by_label(label).rect().center()
}

/// 行を押して `to` まで運ぶ（まだ離さない）。少しずつ動かして、クリックでなくドラッグにする。
fn carry_row(harness: &mut egui_kittest::Harness<'static, Session>, label: &str, to: egui::Pos2) {
    let from = center_of(harness, label);
    harness.event(egui::Event::PointerMoved(from));
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    for step in 1..=4 {
        let pos = from + (to - from) * (step as f32 / 4.0);
        harness.event(egui::Event::PointerMoved(pos));
        harness.step();
    }
    harness.step();
}

fn drop_at(harness: &mut egui_kittest::Harness<'static, Session>, pos: egui::Pos2) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
    harness.step();
}

fn cursor(harness: &egui_kittest::Harness<'static, Session>) -> egui::CursorIcon {
    harness.output().platform_output.cursor_icon
}

/// 行きがけ順の「名前<親の名前」。
fn outline(harness: &egui_kittest::Harness<'static, Session>) -> Vec<String> {
    let doc = harness.state().doc.as_ref().unwrap();
    doc.nodes()
        .iter()
        .map(|node| match node.parent {
            Some(parent) => format!("{}<{}", node.name, doc.nodes()[parent.0 as usize].name),
            None => node.name.to_string(),
        })
        .collect()
}

#[test]
fn dragging_a_row_onto_another_row_moves_it_inside() {
    let mut harness = harness(desk());
    let before = outline(&harness);
    let to = center_of(&harness, "棚");
    carry_row(&mut harness, "脚B", to);
    // 運んでいる間は、文書を変えない。落とせる行の上では、掴んだ手の形になる。
    assert_eq!(outline(&harness), before);
    assert_eq!(cursor(&harness), egui::CursorIcon::Grabbing);
    drop_at(&mut harness, to);
    assert_eq!(
        outline(&harness),
        ["台", "脚A<台", "先A<脚A", "脚C<台", "棚<台", "脚B<棚"]
    );
    assert_eq!(
        harness.state().status_text,
        "部品 1 個を「棚」の中へ移しました"
    );
    assert_eq!(harness.state().history.len(), 1);
    // ドラッグは選択を変えない（運んだ行を選んでいなかった）。
    assert!(picked(&harness).is_empty());
    // 離した後は、ドラッグが終わっている（ポインタを動かしても何も起きない）。
    let elsewhere = center_of(&harness, "脚A");
    harness.event(egui::Event::PointerMoved(elsewhere));
    harness.step();
    harness.step();
    assert_eq!(harness.state().history.len(), 1);
    harness.state_mut().apply(Command::Undo);
    harness.step();
    assert_eq!(outline(&harness), before);
}

#[test]
fn rows_inside_the_carried_part_are_not_drop_targets() {
    let mut harness = harness(desk());
    let before = outline(&harness);
    // 自分の子へ。
    let to = center_of(&harness, "先A");
    carry_row(&mut harness, "脚A", to);
    assert_eq!(cursor(&harness), egui::CursorIcon::NoDrop);
    drop_at(&mut harness, to);
    assert_eq!(outline(&harness), before);
    assert!(harness.state().history.is_empty());
    // 自分へ（少し動かして同じ行の中で離す）。
    let own = center_of(&harness, "脚C");
    carry_row(&mut harness, "脚C", own + egui::vec2(30.0, 2.0));
    assert_eq!(cursor(&harness), egui::CursorIcon::NoDrop);
    drop_at(&mut harness, own + egui::vec2(30.0, 2.0));
    assert_eq!(outline(&harness), before);
    assert!(harness.state().history.is_empty());
    // 選んだ行をまとめて運ぶときは、選んだ行のどれも落とし先にならない。
    click_row(&mut harness, "脚B", egui::Modifiers::NONE);
    click_row(&mut harness, "棚", egui::Modifiers::COMMAND);
    let to = center_of(&harness, "棚（基準）");
    carry_row(&mut harness, "脚B", to);
    assert_eq!(cursor(&harness), egui::CursorIcon::NoDrop);
    drop_at(&mut harness, to);
    assert_eq!(outline(&harness), before);
    assert!(harness.state().history.is_empty());
    assert_eq!(picked(&harness), vec![3, 5]);
}

#[test]
fn dropping_on_the_heading_moves_to_the_top_level_and_a_selection_moves_together() {
    let mut harness = harness(desk());
    // 「部品」の見出しへ落とすと、一番上の階層へ出る。
    let top = center_of(&harness, "部品");
    carry_row(&mut harness, "先A", top);
    assert_eq!(cursor(&harness), egui::CursorIcon::Grabbing);
    drop_at(&mut harness, top);
    assert_eq!(
        outline(&harness),
        ["台", "脚A<台", "脚B<台", "脚C<台", "棚<台", "先A"]
    );
    assert_eq!(
        harness.state().status_text,
        "部品 1 個を一番上の階層へ出しました"
    );
    // 選んだ行のどれかを運ぶと、選んだ行の全部が動く。選択は同じ部品のまま。
    click_row(&mut harness, "脚B", egui::Modifiers::NONE);
    click_row(&mut harness, "脚C", egui::Modifiers::COMMAND);
    let to = center_of(&harness, "先A");
    carry_row(&mut harness, "脚B", to);
    drop_at(&mut harness, to);
    assert_eq!(
        outline(&harness),
        ["台", "脚A<台", "棚<台", "先A", "脚B<先A", "脚C<先A"]
    );
    assert_eq!(
        harness.state().status_text,
        "部品 2 個を「先A」の中へ移しました"
    );
    assert_eq!(picked(&harness), vec![4, 5]);
    assert_eq!(harness.state().history.len(), 2);
}

/// 一覧に加えて、キーの振り分けも通す（Esc が、一覧と選択の解除の両方へ届かないことを確かめる）。
fn harness_with_keys(session: Session) -> egui_kittest::Harness<'static, Session> {
    egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_size(egui::vec2(320.0, 360.0))
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, session| {
                let mut commands = Vec::new();
                model_reviewer::ui::tree::show(ui, session, &mut commands);
                commands.extend(model_reviewer::shortcut_commands(ui.ctx(), session));
                for command in commands {
                    session.apply(command);
                }
            },
            session,
        )
}

#[test]
fn escape_cancels_a_row_drag_and_keeps_the_selection() {
    let mut harness = harness_with_keys(desk());
    let before = outline(&harness);
    click_row(&mut harness, "脚B", egui::Modifiers::NONE);
    click_row(&mut harness, "棚", egui::Modifiers::COMMAND);
    assert_eq!(picked(&harness), vec![3, 5]);
    let to = center_of(&harness, "脚A");
    carry_row(&mut harness, "脚B", to);
    assert_eq!(cursor(&harness), egui::CursorIcon::Grabbing);
    // Esc は運ぶのをやめるだけ。選択は外さない。
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert_eq!(picked(&harness), vec![3, 5]);
    assert_ne!(cursor(&harness), egui::CursorIcon::Grabbing);
    drop_at(&mut harness, to);
    assert_eq!(outline(&harness), before);
    assert!(harness.state().history.is_empty());
    assert_eq!(picked(&harness), vec![3, 5]);
    // 運んでいる間に選択が変わったら（キーで全部を選んだ、など）、運ぶのをやめる。
    carry_row(&mut harness, "脚B", to);
    harness.state_mut().apply(Command::SelectAll);
    harness.step();
    drop_at(&mut harness, to);
    assert_eq!(outline(&harness), before);
    assert!(harness.state().history.is_empty());
    // 運んでいない間の Esc は、今までどおり選択を外す。
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(picked(&harness).is_empty());
}

#[test]
fn the_gap_between_rows_belongs_to_a_row_and_dropping_inside_itself_gives_the_reason() {
    let mut harness = harness(desk());
    // 行と行のすき間で離しても、一番上の階層へは出ない（すき間は、近い方の行に入る）。
    let row = harness.get_by_label("脚C").rect();
    let gap = egui::pos2(row.center().x, row.max.y + 0.75);
    assert!(
        gap.y < harness.get_by_label("棚").rect().min.y,
        "すき間が無い"
    );
    carry_row(&mut harness, "脚B", gap);
    assert_eq!(cursor(&harness), egui::CursorIcon::Grabbing);
    drop_at(&mut harness, gap);
    assert_eq!(
        outline(&harness),
        ["台", "脚A<台", "先A<脚A", "脚C<台", "脚B<脚C", "棚<台"]
    );
    harness.state_mut().apply(Command::Undo);
    harness.step();
    // 自分の子へ落としたときは、理由を出す（要件4.3）。
    let to = center_of(&harness, "先A");
    carry_row(&mut harness, "脚A", to);
    drop_at(&mut harness, to);
    assert_eq!(
        harness.state().status_text,
        "「脚A」を、自分の中へは移せません"
    );
    assert!(harness.state().history.is_empty());
    // 掴んだ行そのものへ戻して離すのは、やめる操作。何も出さない。
    harness.state_mut().status_text.clear();
    let own = center_of(&harness, "脚C") + egui::vec2(30.0, 2.0);
    carry_row(&mut harness, "脚C", own);
    drop_at(&mut harness, own);
    assert_eq!(harness.state().status_text, "");
}

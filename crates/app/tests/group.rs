//! まとめる・ばらす・親の付け替えを `Command` の列で確かめる。GPUと画面は使わない。
//!
//! 見本の部品: 0 assembly ├1 base ├2 axle_front（3 wheel_FL・4 wheel_FR）├5 axle_rear
//! （6 wheel_RL・7 wheel_RR・8 spare）├9 arm（10 arm_tip）└11 lamp。
//! どの操作も見た目を変えない。部品の `world` はビット単位で同じまま、を全部の試験で確かめる。

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec3};
use model_reviewer::command::Command;
use model_reviewer::session::tree::{DRAFT_BLOCKS_MOVE, GROUP_NAME};
use model_reviewer::session::{Draft, Session};
use model_reviewer_core::gizmo::decompose;
use model_reviewer_core::identity::{ModelIdentity, ModelRef};
use model_reviewer_core::pick::PickIndex;
use model_reviewer_core::review::ReviewState;
use model_reviewer_core::scene::{NodeId, SceneRead};

const VIEW: [u32; 2] = [1100, 720];

fn session_of(bytes: &[u8]) -> Session {
    let model = Arc::new(model_reviewer_gltf::load_glb(bytes).expect("試験用のGLB"));
    let mut session = Session::default();
    session.review = Some(ReviewState::new(&model));
    session.model_ref = Some(ModelRef {
        file_name: "sample.glb".to_owned(),
        path: "sample.glb".into(),
        relative_path: None,
        identity: ModelIdentity::from_bytes(bytes),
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

fn sample_session() -> Session {
    session_of(&model_reviewer_testdata::sample_glb())
}

/// 文書と表示の設定の全部（変形はビット単位で比べられる形）。
fn snapshot(session: &Session) -> String {
    let doc = session.doc.as_ref().unwrap();
    let mut out = String::new();
    for (index, node) in doc.nodes().iter().enumerate() {
        out.push_str(&format!(
            "{node:?} {:?} {:?}\n",
            bits(&node.local),
            doc.draws(NodeId(index as u32))
        ));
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

fn bits(m: &Affine3A) -> [u32; 12] {
    m.to_cols_array().map(f32::to_bits)
}

/// 名前ごとの `world`（ビット）。名前の順に並べる。まとめ役は数えない。
fn worlds(session: &Session) -> Vec<(String, [u32; 12])> {
    let doc = session.doc.as_ref().unwrap();
    let mut out: Vec<_> = doc
        .nodes()
        .iter()
        .filter(|node| &*node.name != GROUP_NAME)
        .map(|node| (node.name.to_string(), bits(&node.world)))
        .collect();
    out.sort();
    out
}

/// 行きがけ順の「名前<親の名前」。並びと親子を1行で比べる。
fn outline(session: &Session) -> Vec<String> {
    let doc = session.doc.as_ref().unwrap();
    doc.nodes()
        .iter()
        .map(|node| match node.parent {
            Some(parent) => format!("{}<{}", node.name, doc.name(parent)),
            None => node.name.to_string(),
        })
        .collect()
}

fn id(session: &Session, name: &str) -> NodeId {
    let doc = session.doc.as_ref().unwrap();
    let at = doc
        .nodes()
        .iter()
        .position(|node| &*node.name == name)
        .unwrap_or_else(|| panic!("部品「{name}」が無い"));
    NodeId(at as u32)
}

fn picked_names(session: &Session) -> Vec<String> {
    let doc = session.doc.as_ref().unwrap();
    session
        .picked_sorted()
        .iter()
        .map(|id| doc.name(*id).to_owned())
        .collect()
}

fn select(session: &mut Session, ids: &[u32]) {
    session.apply(Command::Select(None));
    for id in ids {
        session.apply(Command::SelectToggle(NodeId(*id)));
    }
}

/// `world` が「親の `world` × `local`」と 1e-5 の内で合う（親の付け替えで `local` を作り直した後）。
fn assert_worlds_consistent(session: &Session) {
    let doc = session.doc.as_ref().unwrap();
    for node in doc.nodes() {
        let parent = node
            .parent
            .map_or(Affine3A::IDENTITY, |id| doc.node(id).unwrap().world);
        let expected = (parent * node.local).to_cols_array();
        for (a, b) in node.world.to_cols_array().iter().zip(expected) {
            assert!((a - b).abs() <= 1e-5, "{}: {a} と {b}", node.name);
        }
    }
}

#[test]
fn group_puts_the_roots_under_one_new_part_and_undo_redo_restore_bits() {
    let mut session = sample_session();
    select(&mut session, &[3, 11]);
    let before = snapshot(&session);
    let worlds_before = worlds(&session);
    session.apply(Command::Group);
    assert_eq!(session.status_text, "部品 2 個をまとめました");
    // まとめ役は、共通の祖先（assembly）の子で、最初の根を含む枝（axle_front）の直前に入る。
    assert_eq!(
        outline(&session),
        [
            "assembly",
            "base<assembly",
            "まとめ<assembly",
            "wheel_FL<まとめ",
            "lamp<まとめ",
            "axle_front<assembly",
            "wheel_FR<axle_front",
            "axle_rear<assembly",
            "wheel_RL<axle_rear",
            "wheel_RR<axle_rear",
            "spare<axle_rear",
            "arm<assembly",
            "arm_tip<arm",
        ]
    );
    let doc = session.doc.as_ref().unwrap();
    assert!(doc.draws(NodeId(2)).is_empty(), "まとめ役は形を持たない");
    assert_eq!(
        bits(&doc.node(NodeId(2)).unwrap().local),
        bits(&Affine3A::IDENTITY)
    );
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    // 後は、まとめ役だけを選ぶ。履歴は1回分。
    assert_eq!(picked_names(&session), [GROUP_NAME]);
    assert_eq!(session.selection, Some(NodeId(2)));
    assert_eq!(session.history.len(), 1);
    assert!(session.doc_unsaved());
    let grouped = snapshot(&session);

    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), before, "取り消しでビット単位に戻る");
    assert_eq!(picked_names(&session), ["wheel_FL", "lamp"]);
    session.apply(Command::Redo);
    assert_eq!(snapshot(&session), grouped);
    assert_eq!(picked_names(&session), [GROUP_NAME]);
    assert_eq!(worlds(&session), worlds_before);
}

#[test]
fn group_uses_the_roots_only_and_works_at_the_top_level() {
    // 親と子を両方選んでも、まとめるのは親だけ（子は親に付いて行く）。
    let mut session = sample_session();
    select(&mut session, &[9, 10]);
    let worlds_before = worlds(&session);
    session.apply(Command::Group);
    assert_eq!(session.status_text, "部品 1 個をまとめました");
    let outline_now = outline(&session);
    assert_eq!(
        outline_now[9..12],
        ["まとめ<assembly", "arm<まとめ", "arm_tip<arm"]
    );
    assert_eq!(worlds(&session), worlds_before);

    // 一番上の部品をまとめると、まとめ役も一番上に入る。
    let mut session = sample_session();
    select(&mut session, &[0]);
    session.apply(Command::Group);
    assert_eq!(outline(&session)[..2], ["まとめ", "assembly<まとめ"]);
    assert_eq!(session.doc.as_ref().unwrap().node_count(), 13);
    assert_eq!(worlds(&session), worlds_before);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), snapshot(&sample_session()));

    // 何も選んでいなければ、理由を出して何もしない。
    let mut session = sample_session();
    session.apply(Command::Group);
    assert_eq!(session.status_text, "まとめる部品を選んでください");
    assert!(session.history.is_empty());
}

#[test]
fn ungroup_takes_the_children_out_and_removes_the_group() {
    let mut session = sample_session();
    let original = snapshot(&session);
    let worlds_before = worlds(&session);
    select(&mut session, &[3, 11]);
    session.apply(Command::Group);
    let grouped = snapshot(&session);
    // まとめた直後は、まとめ役が選ばれている。そのままばらす。
    session.apply(Command::Ungroup);
    assert_eq!(session.status_text, "ばらして、部品 2 個を出しました");
    // 子は、まとめ役のあった場所に、順のまま出る。
    assert_eq!(
        outline(&session)[..6],
        [
            "assembly",
            "base<assembly",
            "wheel_FL<assembly",
            "lamp<assembly",
            "axle_front<assembly",
            "wheel_FR<axle_front",
        ]
    );
    assert_eq!(session.doc.as_ref().unwrap().node_count(), 12);
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    assert_eq!(picked_names(&session), ["wheel_FL", "lamp"]);
    assert_eq!(session.history.len(), 2);
    let ungrouped = snapshot(&session);

    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), grouped);
    assert_eq!(picked_names(&session), [GROUP_NAME]);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), original);
    session.apply(Command::Redo);
    session.apply(Command::Redo);
    assert_eq!(snapshot(&session), ungrouped);
    assert_eq!(worlds(&session), worlds_before);
}

#[test]
fn ungroup_works_on_opened_groups_and_on_several_at_once() {
    // 開いたファイルに元からあった、形を持たない親（axle_front と axle_rear）を2つともばらす。
    let mut session = sample_session();
    let original = snapshot(&session);
    let worlds_before: Vec<_> = worlds(&session)
        .into_iter()
        .filter(|(name, _)| !name.starts_with("axle"))
        .collect();
    select(&mut session, &[2, 5]);
    session.apply(Command::Ungroup);
    assert_eq!(session.status_text, "ばらして、部品 5 個を出しました");
    assert_eq!(
        outline(&session),
        [
            "assembly",
            "base<assembly",
            "wheel_FL<assembly",
            "wheel_FR<assembly",
            "wheel_RL<assembly",
            "wheel_RR<assembly",
            "spare<assembly",
            "arm<assembly",
            "arm_tip<arm",
            "lamp<assembly",
        ]
    );
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    assert_eq!(
        picked_names(&session),
        ["wheel_FL", "wheel_FR", "wheel_RL", "wheel_RR", "spare"]
    );
    assert_eq!(session.history.len(), 1, "2つをばらしても、履歴は1回分");
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), original);
    assert_eq!(picked_names(&session), ["axle_front", "axle_rear"]);
}

#[test]
fn move_into_reparents_one_row_or_the_whole_selection() {
    let mut session = sample_session();
    let original = snapshot(&session);
    let worlds_before = worlds(&session);
    // 選んでいない行を運ぶと、その行だけが動く。選択は変わらない。
    select(&mut session, &[3]);
    session.apply(Command::MoveInto {
        node: NodeId(11),
        into: Some(NodeId(5)),
    });
    assert_eq!(
        session.status_text,
        "部品 1 個を「axle_rear」の中へ移しました"
    );
    assert_eq!(
        outline(&session)[5..],
        [
            "axle_rear<assembly",
            "wheel_RL<axle_rear",
            "wheel_RR<axle_rear",
            "spare<axle_rear",
            "lamp<axle_rear",
            "arm<assembly",
            "arm_tip<arm",
        ]
    );
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    assert_eq!(picked_names(&session), ["wheel_FL"]);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), original);

    // 選んだ行を運ぶと、選んだ部品（根の全部）が一緒に動く。
    select(&mut session, &[3, 6]);
    session.apply(Command::MoveInto {
        node: NodeId(3),
        into: Some(NodeId(11)),
    });
    assert_eq!(session.status_text, "部品 2 個を「lamp」の中へ移しました");
    assert_eq!(
        outline(&session)[7..],
        [
            "arm<assembly",
            "arm_tip<arm",
            "lamp<assembly",
            "wheel_FL<lamp",
            "wheel_RL<lamp",
        ]
    );
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    assert_eq!(picked_names(&session), ["wheel_FL", "wheel_RL"]);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), original);
    assert_eq!(picked_names(&session), ["wheel_FL", "wheel_RL"]);
    session.apply(Command::Redo);
    assert_eq!(picked_names(&session), ["wheel_FL", "wheel_RL"]);
    assert_eq!(worlds(&session), worlds_before);
    session.apply(Command::Undo);

    // 一番上の階層へ出す。
    session.apply(Command::Select(None));
    session.apply(Command::MoveInto {
        node: NodeId(3),
        into: None,
    });
    assert_eq!(session.status_text, "部品 1 個を一番上の階層へ出しました");
    assert_eq!(outline(&session)[10..], ["lamp<assembly", "wheel_FL"]);
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
    session.apply(Command::Undo);
    assert_eq!(snapshot(&session), original);

    // すでにその場所（行き先の子の末尾）にあれば、何もしない。履歴にも積まない。
    let steps = session.history.len();
    let can_redo = session.history.can_redo();
    session.apply(Command::MoveInto {
        node: NodeId(11),
        into: Some(NodeId(0)),
    });
    assert_eq!(session.status_text, "すでにその場所にあります");
    assert_eq!(snapshot(&session), original);
    assert_eq!(session.history.len(), steps);
    assert_eq!(session.history.can_redo(), can_redo);
}

#[test]
fn hidden_parts_notes_and_a_draft_follow_the_parts() {
    let mut session = sample_session();
    session.apply(Command::SetVisible {
        node: NodeId(11),
        visible: false,
    });
    session.draft = Some(Draft {
        node: NodeId(3),
        local_pos: Vec3::ZERO,
        local_normal: Vec3::Y,
        text: String::new(),
    });
    session.apply(Command::CommitDraft {
        text: "前の車輪".to_owned(),
    });
    // 書きかけの注釈は、動かさない部品（arm_tip）に置く。
    session.draft = Some(Draft {
        node: NodeId(10),
        local_pos: Vec3::ZERO,
        local_normal: Vec3::Y,
        text: "書きかけ".to_owned(),
    });
    select(&mut session, &[3, 11]);
    session.apply(Command::Group);
    assert_eq!(session.status_text, "部品 2 個をまとめました");
    let check = |session: &Session| {
        let doc = session.doc.as_ref().unwrap();
        let review = session.review.as_ref().unwrap();
        let hidden: Vec<&str> = review
            .visibility
            .hidden_own()
            .map(|id| doc.name(id))
            .collect();
        assert_eq!(hidden, ["lamp"]);
        assert_eq!(review.annotations.len(), 1);
        assert_eq!(doc.name(review.annotations[0].node), "wheel_FL");
        let draft = session.draft.as_ref().expect("書きかけは残る");
        assert_eq!(doc.name(draft.node), "arm_tip");
        assert_eq!(draft.text, "書きかけ");
    };
    check(&session);
    session.apply(Command::Ungroup);
    check(&session);
    session.apply(Command::Undo);
    session.apply(Command::Undo);
    check(&session);
    assert_eq!(id(&session, "lamp"), NodeId(11));
}

/// 断る操作を試し、理由が出て、文書・表示の設定・履歴が変わらないことを確かめる。
fn refused(session: &mut Session, command: Command, reason: &str) {
    let before = snapshot(session);
    let steps = session.history.len();
    let can_redo = session.history.can_redo();
    let picked = picked_names(session);
    let what = format!("{command:?}");
    session.apply(command);
    assert!(
        session.status_text.contains(reason),
        "{what}: 「{}」に「{reason}」が無い",
        session.status_text
    );
    assert_eq!(snapshot(session), before, "{what}");
    assert_eq!(session.history.len(), steps, "{what}");
    assert_eq!(session.history.can_redo(), can_redo, "{what}");
    assert_eq!(picked_names(session), picked, "{what}");
}

fn move_into(node: u32, into: Option<u32>) -> Command {
    Command::MoveInto {
        node: NodeId(node),
        into: into.map(NodeId),
    }
}

#[test]
fn moving_into_itself_or_a_descendant_is_refused() {
    let mut session = sample_session();
    refused(
        &mut session,
        move_into(2, Some(2)),
        "「axle_front」を、自分の中へは移せません",
    );
    refused(
        &mut session,
        move_into(2, Some(3)),
        "「axle_front」を、自分の中へは移せません",
    );
    refused(
        &mut session,
        move_into(0, Some(10)),
        "「assembly」を、自分の中へは移せません",
    );
    // 選んだ部品のどれかへ落としても同じ（運ぶのは、選んだ部品の全部）。
    select(&mut session, &[3, 11]);
    refused(
        &mut session,
        move_into(3, Some(11)),
        "「lamp」を、自分の中へは移せません",
    );
}

#[test]
fn shapes_that_cannot_be_kept_are_refused() {
    let mut session = sample_session();
    // arm は、回してから軸ごとに違う倍率（1・2・1）で伸ばしてある。向きの違う部品を中へ入れると
    // 形が傾くので断る。
    refused(
        &mut session,
        move_into(11, Some(9)),
        "「lamp」は移せません。軸ごとに倍率の違う部品が間にあり、形を保てません",
    );
    // ランプを斜めに回す。base は軸ごとに倍率が違う（2・0.2・1.2）ので、その下でも形が傾く。
    session.apply(Command::Select(Some(NodeId(11))));
    let local = session
        .doc
        .as_ref()
        .unwrap()
        .node(NodeId(11))
        .unwrap()
        .local;
    let mut trs = decompose(&local).expect("分けられる");
    trs.rotation = Quat::from_rotation_z(0.5) * trs.rotation;
    session.apply(Command::CommitLocal(trs));
    assert_eq!(session.history.len(), 1);
    refused(
        &mut session,
        move_into(11, Some(1)),
        "「lamp」は移せません。軸ごとに倍率の違う部品が間にあり、形を保てません",
    );
    // 1つでも当たれば、全部をやめる。
    select(&mut session, &[3, 11]);
    refused(&mut session, move_into(3, Some(1)), "形を保てません");
    // 回していない部品（spare は base と同じ向き）なら、同じ親の下へ移せる。
    session.apply(Command::Select(None));
    let worlds_before = worlds(&session);
    session.apply(move_into(8, Some(1)));
    assert_eq!(session.status_text, "部品 1 個を「base」の中へ移しました");
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);

    // 大きさ 0 の親の下へは移せない（逆行列が無い）。
    let mut session = sample_session();
    let doc = session.doc.as_mut().unwrap();
    let key = doc.key(NodeId(9)).unwrap();
    doc.set_local(key, Affine3A::from_scale(Vec3::new(1.0, 0.0, 1.0)))
        .unwrap();
    refused(
        &mut session,
        move_into(11, Some(9)),
        "大きさが 0 の部品「arm」の下へは移せません",
    );
}

#[test]
fn parts_driven_by_bones_or_animation_keep_their_parent() {
    // rich: root（body（hand）・arm（skinned）・joint・skewed）。arm はアニメーションの対象、
    // skinned は皮、joint は骨。
    let mut session = session_of(&model_reviewer_testdata::rich_glb());
    let arm = id(&session, "arm").0;
    let body = id(&session, "body").0;
    // 骨のノードは名前を持たない。arm と skinned の次（skewed の直前）に並ぶ。
    let joint = id(&session, "skewed").0 - 1;
    assert!(joint > id(&session, "skinned").0);
    let skinned = id(&session, "skinned").0;
    let hand = id(&session, "hand").0;
    let root = id(&session, "root").0;
    refused(
        &mut session,
        move_into(arm, Some(body)),
        "「arm」は骨やアニメーションで動く部品なので、親を替えられません",
    );
    refused(
        &mut session,
        move_into(joint, None),
        "は骨やアニメーションで動く部品なので、親を替えられません",
    );
    refused(
        &mut session,
        move_into(skinned, Some(body)),
        "「skinned」は骨やアニメーションで動く部品",
    );
    select(&mut session, &[arm]);
    refused(
        &mut session,
        Command::Group,
        "「arm」は骨やアニメーションで動く部品",
    );
    // 子に替えられない部品があるまとめ役は、ばらせない。
    select(&mut session, &[root]);
    refused(
        &mut session,
        Command::Ungroup,
        "骨やアニメーションで動く部品",
    );
    // 動く部品の中へ入れると、その動きを新しく継ぐ（書き出した GLB の再生で一緒に動く）。断る。
    session.apply(Command::Select(None));
    refused(
        &mut session,
        move_into(hand, Some(arm)),
        "「hand」は移せません。骨やアニメーションで動く部品の中と外をまたぐと",
    );
    // 替えられない部品を含む部分木ごと動かすのは、中の親子が変わらないので通る。
    // ここでは、替えられる部品（hand）を別の親へ移す。
    session.apply(Command::Select(None));
    let worlds_before = worlds(&session);
    session.apply(move_into(hand, Some(root)));
    assert_eq!(session.status_text, "部品 1 個を「root」の中へ移しました");
    assert_eq!(worlds(&session), worlds_before);
    assert_worlds_consistent(&session);
}

/// 2つのシーンが同じ枝を使うファイルでは、その枝の中の親子を変えると、編集していないシーン
/// からも部品が消える・現れる。足す・消す・移す・まとめるを断る。位置と色は変えられる。
#[test]
fn branches_shared_with_another_scene_keep_their_structure() {
    let mut session = session_of(&model_reviewer_testdata::rich_shared_scene_glb());
    let hand = id(&session, "hand").0;
    let root = id(&session, "root").0;
    let skewed = id(&session, "skewed").0;
    let reason = "は、このファイルのほかのシーンでも使われています";
    session.apply(Command::Select(None));
    refused(&mut session, move_into(hand, Some(root)), reason);
    refused(&mut session, move_into(hand, None), reason);
    select(&mut session, &[skewed]);
    refused(&mut session, Command::DeleteSelected, reason);
    refused(&mut session, Command::DuplicateSelected, reason);
    refused(&mut session, Command::Group, reason);
    // root は、ほかのシーンの根でもある。まとめ役の中へ入れると、そのシーンは親のある部品を
    // 根に持つことになる（子の並びを変える部品は無いので、上の理由には当たらない）。
    select(&mut session, &[root]);
    refused(
        &mut session,
        Command::Group,
        "「root」は、このファイルのほかのシーンの最上位の部品です",
    );
    // 位置を変えるのは構造を変えない。
    let local = session.doc.as_ref().unwrap().nodes()[skewed as usize].local;
    session.apply(Command::Select(Some(NodeId(hand))));
    let mut trs =
        decompose(&session.doc.as_ref().unwrap().nodes()[hand as usize].local).expect("分けられる");
    trs.translation += Vec3::X;
    session.apply(Command::CommitLocal(trs));
    assert_eq!(session.history.len(), 1);
    assert_eq!(
        session.doc.as_ref().unwrap().nodes()[skewed as usize].local,
        local
    );
    // 枝を共有しないファイルでは、今までどおり。
    let mut session = session_of(&model_reviewer_testdata::rich_glb());
    let skewed = id(&session, "skewed").0;
    select(&mut session, &[skewed]);
    session.apply(Command::DuplicateSelected);
    assert_eq!(session.history.len(), 1);
}

#[test]
fn ungroup_refuses_shapes_empty_and_hidden_groups() {
    let mut session = sample_session();
    session.apply(Command::Ungroup);
    assert_eq!(session.status_text, "ばらす部品を選んでください");
    assert!(session.history.is_empty());
    select(&mut session, &[1]);
    refused(
        &mut session,
        Command::Ungroup,
        "「base」は形を持つ部品なので、ばらせません",
    );
    // 1つでも断る条件に当たれば、全部をやめる（axle_front はばらせるが、base が当たる）。
    select(&mut session, &[1, 2]);
    refused(
        &mut session,
        Command::Ungroup,
        "「base」は形を持つ部品なので、ばらせません",
    );
    // 非表示のまとめ役をばらすと、中の部品が黙って見えるようになる。先に表示してもらう。
    session.apply(Command::SetVisible {
        node: NodeId(5),
        visible: false,
    });
    select(&mut session, &[5]);
    refused(
        &mut session,
        Command::Ungroup,
        "「axle_rear」は非表示なので、ばらせません",
    );
    session.apply(Command::SetVisible {
        node: NodeId(5),
        visible: true,
    });
    // 中の部品が無いまとめ役。
    select(&mut session, &[11]);
    session.apply(Command::Group);
    session.apply(Command::Select(None));
    let lamp = id(&session, "lamp").0;
    session.apply(move_into(lamp, Some(0)));
    let group = id(&session, GROUP_NAME).0;
    select(&mut session, &[group]);
    refused(
        &mut session,
        Command::Ungroup,
        "「まとめ」には中の部品が無いので、ばらせません",
    );
}

#[test]
fn a_draft_inside_the_moved_parts_blocks_the_move() {
    let mut session = sample_session();
    session.draft = Some(Draft {
        node: NodeId(6),
        local_pos: Vec3::ZERO,
        local_normal: Vec3::Y,
        text: "書きかけ".to_owned(),
    });
    // 書きかけのある部品そのもの、その親、その親をばらす、のどれも断る。
    refused(&mut session, move_into(6, Some(11)), DRAFT_BLOCKS_MOVE);
    refused(&mut session, move_into(5, Some(11)), DRAFT_BLOCKS_MOVE);
    select(&mut session, &[6, 11]);
    refused(&mut session, Command::Group, DRAFT_BLOCKS_MOVE);
    select(&mut session, &[5]);
    refused(&mut session, Command::Ungroup, DRAFT_BLOCKS_MOVE);
    assert_eq!(session.draft.as_ref().unwrap().node, NodeId(6));
    // 書きかけの外の部品は動かせる。
    session.apply(Command::Select(None));
    session.apply(move_into(3, Some(11)));
    assert_eq!(session.status_text, "部品 1 個を「lamp」の中へ移しました");
}

//! 部品の表の操作: 名前の変更、まとめる、ばらす、親の付け替え。
//!
//! 約束: 成り立たない操作は、確かめを全部済ませてから断る（文書に触る前に理由を出す）。
//! まとめる・ばらす・行のドラッグは、どれも `Edit::MoveNodes` で表す。見た目を保つ `local` と
//! 断る条件は `core::reparent` が決める。

use std::sync::Arc;
use std::time::Instant;

use model_reviewer_core::doc::{Document, NodeKey, Place};
use model_reviewer_core::history::{Edit, Step};
use model_reviewer_core::reparent;
use model_reviewer_core::scene::{NodeId, SceneRead};

use super::Session;
use crate::ui::status::grouped;

/// 空の名前を入れようとしたときの文。
pub const EMPTY_NAME: &str = "名前を入力してください（空の名前は付けられません）";
/// 書きかけの注釈が、動かす部分木の中にあるときの文（削除と同じ決まり）。
pub const DRAFT_BLOCKS_MOVE: &str =
    "書きかけの注釈があるため動かせません。先に注釈を登録するか取り消してください";
/// まとめ役の名前。
pub const GROUP_NAME: &str = "まとめ";

/// 部品の名前を変える。前後の空白は落とす。空なら受け付けず、理由を出す。同じ名前なら
/// 何もしない（履歴に積まない）。
pub(super) fn rename(session: &mut Session, node: NodeId, name: &str) {
    if session.block_edit_if_locked() {
        return;
    }
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let Some(current) = doc.node(node) else {
        return;
    };
    let name = name.trim();
    if name.is_empty() {
        session.status_text = EMPTY_NAME.to_owned();
        return;
    }
    if &*current.name == name {
        return;
    }
    let key = current.key;
    let edit = Edit::Rename {
        key,
        before: Arc::clone(&current.name),
        after: Arc::from(name),
    };
    let message = format!("名前を「{name}」に変えました");
    if super::edit::execute(session, Step::new("名前の変更", vec![edit], Some(key))).is_some()
    {
        session.status_text = message;
    }
}

/// 書きかけの注釈が、`roots` の部分木のどれかの中にあるか。
fn draft_inside(session: &Session, doc: &Document, roots: &[NodeId]) -> bool {
    session.draft.as_ref().is_some_and(|draft| {
        roots
            .iter()
            .any(|root| doc.subtree(*root).contains(&draft.node.0))
    })
}

/// 選んだ部品（根の全部）を、新しい空の部品（まとめ役）の子にする。見た目は変えない。
/// まとめ役は、根の全部に共通する一番近い祖先の子で、最初の根を含む枝の直前に入る。
/// 履歴の1回分は「まとめ役の挿入 → 根の全部の付け替え」。後は、まとめ役だけを選ぶ。
pub(super) fn group(session: &mut Session) {
    if session.block_edit_if_locked() {
        return;
    }
    let roots = session.selection_roots();
    if roots.is_empty() {
        session.status_text = "まとめる部品を選んでください".to_owned();
        return;
    }
    let started = Instant::now();
    // 確かめを全部済ませてから、文書に触る。
    let (ancestor, branch, mut moved) = {
        let Some(doc) = session.doc.as_ref() else {
            return;
        };
        let Some((ancestor, branch)) = reparent::group_place(doc, &roots) else {
            return;
        };
        let moved = match reparent::into_new_group(doc, &roots, ancestor) {
            Ok(moved) => moved,
            Err(refusal) => {
                session.status_text = refusal.message_ja();
                return;
            }
        };
        if draft_inside(session, doc, &roots) {
            session.status_text = DRAFT_BLOCKS_MOVE.to_owned();
            return;
        }
        (ancestor, branch, moved)
    };
    let Some(doc) = session.doc.as_mut() else {
        return;
    };
    let place = Place {
        parent: ancestor.and_then(|id| doc.key(id)),
        next_sibling: doc.key(branch),
    };
    let Ok((place, piece)) = doc.empty_piece(GROUP_NAME, place) else {
        session.status_text = "まとめられませんでした".to_owned();
        return;
    };
    let Some(group_key) = piece.root_key() else {
        return;
    };
    // まとめ役は、どの根よりも前に入る。付け替えの時点では、根の番号が1つ後ろへずれている。
    for m in &mut moved {
        m.from_at += 1;
    }
    let count = moved.len();
    let before = session.picked.keys(doc);
    let to = Place {
        parent: Some(group_key),
        next_sibling: None,
    };
    let step = Step::new(
        "まとめる",
        vec![
            Edit::Insert { at: place, piece },
            Edit::MoveNodes { to, moved },
        ],
        Some(group_key),
    )
    .with_selection(before);
    if super::edit::execute(session, step).is_none() {
        return;
    }
    if let Some(id) = session.doc.as_ref().and_then(|doc| doc.id_of(group_key)) {
        super::parts::set_single(session, Some(id));
        session.selected_annotation = None;
    }
    session.metrics.edit_commit = Some(started.elapsed());
    session.status_text = format!("部品 {} 個をまとめました", grouped(count as u64));
}

/// 選んだまとめ役（根の全部）をばらす。子を、まとめ役の直前へ出してから、空になったまとめ役を
/// 取り除く。1つでも断る条件に当たれば、全部をやめる。後は、出てきた子の全部を選ぶ。
pub(super) fn ungroup(session: &mut Session) {
    if session.block_edit_if_locked() {
        return;
    }
    let roots = session.selection_roots();
    if roots.is_empty() {
        session.status_text = "ばらす部品を選んでください".to_owned();
        return;
    }
    let started = Instant::now();
    let (Some(doc), Some(review)) = (session.doc.as_ref(), session.review.as_ref()) else {
        return;
    };
    let mut plans = Vec::with_capacity(roots.len());
    for &root in roots.iter() {
        let moved = match reparent::out_of_group(doc, root) {
            Ok(moved) => moved,
            Err(refusal) => {
                session.status_text = refusal.message_ja();
                return;
            }
        };
        if !review.visibility.own(root) {
            // 非表示のまとめ役をばらすと、中の部品が黙って見えるようになる。
            session.status_text = format!(
                "「{}」は非表示なので、ばらせません。先に表示してください",
                doc.name(root)
            );
            return;
        }
        plans.push((root, moved));
    }
    if draft_inside(session, doc, &roots) {
        session.status_text = DRAFT_BLOCKS_MOVE.to_owned();
        return;
    }
    let before = session.picked.keys(doc);
    let mut edits = Vec::with_capacity(plans.len() * 2);
    let mut children: Vec<NodeKey> = Vec::new();
    // 後ろのまとめ役から順にばらす。前のまとめ役と、その子の番号は、後ろの変更でずれない。
    for (root, moved) in plans.into_iter().rev() {
        let Some(key) = doc.key(root) else {
            return;
        };
        let Some(remove) = Edit::remove_request(doc, key) else {
            return;
        };
        let to = Place {
            parent: doc.parent(root).and_then(|id| doc.key(id)),
            next_sibling: Some(key),
        };
        children.splice(0..0, moved.iter().map(|m| m.key));
        edits.push(Edit::MoveNodes { to, moved });
        edits.push(remove);
    }
    let count = children.len();
    let select = children.last().copied();
    let step = Step::new("ばらす", edits, select)
        .with_selection(before)
        .with_selection_after(children.clone());
    if super::edit::execute(session, step).is_none() {
        return;
    }
    super::parts::select_keys(session, &children, select);
    session.selected_annotation = None;
    session.metrics.edit_commit = Some(started.elapsed());
    session.status_text = format!("ばらして、部品 {} 個を出しました", grouped(count as u64));
}

/// 行のドラッグ。`node`（運んだ行）が選択に入っていれば根の全部を、入っていなければその行だけを、
/// `into` の子の末尾（`None` は最上位の末尾）へ移す。見た目は変えない。
pub(super) fn move_into(session: &mut Session, node: NodeId, into: Option<NodeId>) {
    if session.block_edit_if_locked() {
        return;
    }
    let roots: Vec<NodeId> = if session.is_picked(node) {
        session.selection_roots().to_vec()
    } else {
        vec![node]
    };
    let started = Instant::now();
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    if doc.node(node).is_none() || into.is_some_and(|id| doc.node(id).is_none()) {
        return;
    }
    let moved = match reparent::into_parent(doc, &roots, into) {
        Ok(moved) => moved,
        Err(refusal) => {
            session.status_text = refusal.message_ja();
            return;
        }
    };
    if draft_inside(session, doc, &roots) {
        session.status_text = DRAFT_BLOCKS_MOVE.to_owned();
        return;
    }
    // すでに行き先の子の末尾に、この順で並んでいれば、何も変わらない（履歴に積まない）。
    let end = into.map_or(doc.node_count() as u32, |id| doc.subtree(id).end);
    let nexts = roots.iter().skip(1).map(|next| next.0).chain([end]);
    let in_place = roots.iter().all(|root| doc.parent(*root) == into)
        && roots
            .iter()
            .zip(nexts)
            .all(|(root, next)| doc.subtree(*root).end == next);
    if in_place {
        session.status_text = "すでにその場所にあります".to_owned();
        return;
    }
    let count = moved.len();
    let target = into.map(|id| doc.name(id).to_owned());
    let to = Place {
        parent: into.and_then(|id| doc.key(id)),
        next_sibling: None,
    };
    // 取り消しの後は、基準の部品（無ければ運んだ部品）を選ぶ。
    let select = session
        .selection
        .and_then(|id| doc.key(id))
        .or_else(|| moved.first().map(|m| m.key));
    let step = Step::new("親の付け替え", vec![Edit::MoveNodes { to, moved }], select);
    if super::edit::execute(session, step).is_none() {
        return;
    }
    session.metrics.edit_commit = Some(started.elapsed());
    let count = grouped(count as u64);
    session.status_text = match target {
        Some(name) => format!("部品 {count} 個を「{name}」の中へ移しました"),
        None => format!("部品 {count} 個を一番上の階層へ出しました"),
    };
}

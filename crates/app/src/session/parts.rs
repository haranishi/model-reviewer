//! 部品の選択と表示。表示が変わったときだけインスタンスを汚し、選択では未保存にしない。
//!
//! 約束: 選択を書き換える口は `set_selection` の1つ。`Session.selection`（基準の部品）と
//! `Session.picked`（集合）を一緒に替え、選択の版を進め、描画へ渡す範囲を作り直す。ほかの所で
//! `selection` へ直に書くと、集合と食い違う（`Session::apply` の終わりの確かめで落ちる）。

use std::ops::Range;
use std::sync::Arc;

use model_reviewer_core::doc::NodeKey;
use model_reviewer_core::history::{Edit, Step};
use model_reviewer_core::scene::{NodeId, SceneRead};
use model_reviewer_core::selection::SelectionSet;

use super::Session;

/// 描画へ渡す選択の範囲。選択か部品の表が変わったときに `refresh_ranges` が作る。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectionRanges {
    /// 作ったときの選択の版・文書の版・部品の数（控えが今も合うかの確かめ）。
    pub rev: u64,
    pub doc_rev: u64,
    pub nodes: usize,
    /// 描画の定数で送る範囲（根の部分木の範囲のうち一番広い1つ）。
    pub selected: Option<Range<u32>>,
    /// 残りの範囲（インスタンスの印で送る）。選択が1つの範囲にまとまれば空。
    pub others: Arc<[Range<u32>]>,
    /// 基準の部品の部分木の範囲。
    pub primary: Option<Range<u32>>,
    /// 選んだ部品のうち、祖先が選ばれていないもの（番号の昇順）。操作はこれに当てる。
    pub roots: Arc<[NodeId]>,
}

/// 選択を替える唯一の口。変わらなければ何もしない。
pub(super) fn set_selection(session: &mut Session, picked: SelectionSet) {
    if session.picked == picked && session.selection == picked.primary() {
        return;
    }
    session.selection = picked.primary();
    session.picked = picked;
    session.selection_rev = session.selection_rev.wrapping_add(1);
    session.color_cache.set(None);
    session.texture_cache.set(None);
    refresh_ranges(session);
    session.scene_dirty.selection = true;
}

/// 試験が `Session.selection` へ直に書いた値を、基準1個の集合として受け入れる。
pub(crate) fn adopt_direct_selection(session: &mut Session) {
    if session.picked.primary() != session.selection {
        let mut single = SelectionSet::default();
        single.set_single(session.selection);
        set_selection(session, single);
    }
}

/// 描画へ渡す選択の範囲を作り直す。選択を替えたときと、文書を書き換えたときに呼ぶ。
pub(super) fn refresh_ranges(session: &mut Session) {
    let rev = session.selection_rev;
    let doc_rev = session.history.doc_rev();
    let Some(doc) = session.doc.as_ref() else {
        session.selection_ranges = SelectionRanges {
            rev,
            doc_rev,
            ..SelectionRanges::default()
        };
        return;
    };
    let ranges = session.picked.ranges(doc);
    let (selected, others) = model_reviewer_render::plan::split_selection(&ranges);
    let primary = session
        .picked
        .primary()
        .filter(|id| (id.0 as usize) < doc.node_count())
        .map(|id| doc.subtree(id));
    // 残りが空のときは、空の `Arc` を使い回す（確保しない）。
    let others: Arc<[Range<u32>]> = if others.is_empty() {
        Arc::default()
    } else {
        others.into()
    };
    session.selection_ranges = SelectionRanges {
        rev,
        doc_rev,
        nodes: doc.node_count(),
        selected,
        others,
        primary,
        roots: session.picked.roots(doc).into(),
    };
}

/// 集合を1個（または空）にする。選択中の注釈には触れない（注釈の操作と、開く・復元が使う）。
pub(super) fn set_single(session: &mut Session, id: Option<NodeId>) {
    let mut picked = SelectionSet::default();
    picked.set_single(id);
    set_selection(session, picked);
}

fn valid(session: &Session, id: NodeId) -> bool {
    session
        .doc
        .as_ref()
        .is_some_and(|doc| (id.0 as usize) < doc.node_count())
}

/// 1個だけを選ぶ、または選択を外す。
pub fn select(session: &mut Session, id: Option<NodeId>) {
    let ok = match id {
        Some(id) => valid(session, id),
        None => session.doc.is_some(),
    };
    if !ok || (session.selection == id && session.picked.len() <= 1) {
        return;
    }
    let mut picked = SelectionSet::default();
    picked.set_single(id);
    set_selection(session, picked);
    session.selected_annotation = None;
}

/// 選択に足す（基準になる）。すでに選ばれていれば外す（基準は1つ前に選んだ部品へ移る）。
pub fn toggle(session: &mut Session, id: NodeId) {
    if !valid(session, id) {
        return;
    }
    let mut picked = session.picked.clone();
    picked.toggle(id);
    set_selection(session, picked);
    session.selected_annotation = None;
}

/// 並びをまとめて選ぶ（一覧の範囲選択）。表に無い番号は落とす。基準が表に無ければ何もしない。
pub fn select_rows(session: &mut Session, ids: Vec<NodeId>, primary: NodeId) {
    if !valid(session, primary) {
        return;
    }
    let ids: Vec<NodeId> = ids.into_iter().filter(|id| valid(session, *id)).collect();
    let mut picked = SelectionSet::default();
    picked.set_many(ids, primary);
    set_selection(session, picked);
    session.selected_annotation = None;
}

/// 見えている部品（実効の表示が「表示」）を全部選ぶ。基準は、今の基準が見えていればそのまま、
/// 見えていなければ最後の部品。
pub fn select_all(session: &mut Session) {
    let (Some(doc), Some(review)) = (session.doc.as_ref(), session.review.as_ref()) else {
        return;
    };
    let ids: Vec<NodeId> = (0..doc.node_count() as u32)
        .map(NodeId)
        .filter(|id| review.visibility.effective(*id))
        .collect();
    let Some(&last) = ids.last() else {
        // 見えない部品を選んだままにしない（続く削除や複製が、見えない部品に当たる）。
        set_selection(session, SelectionSet::default());
        session.selected_annotation = None;
        session.status_text = "選べる部品がありません".to_owned();
        return;
    };
    let primary = session
        .selection
        .filter(|id| ids.binary_search(id).is_ok())
        .unwrap_or(last);
    let count = ids.len();
    let mut picked = SelectionSet::default();
    picked.set_many(ids, primary);
    set_selection(session, picked);
    session.selected_annotation = None;
    session.status_text = format!(
        "部品 {} 個を選びました",
        crate::ui::status::grouped(count as u64)
    );
}

/// 鍵の並びを選ぶ（構造を変えた後の引き直し）。文書に無い鍵は落とす。`primary` が残っていれば
/// 基準にする。
pub(super) fn select_keys(session: &mut Session, keys: &[NodeKey], primary: Option<NodeKey>) {
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let mut picked = SelectionSet::from_keys(doc, keys);
    if let Some(id) = primary.and_then(|key| doc.id_of(key))
        && picked.primary() != Some(id)
    {
        if picked.contains(id) {
            picked.toggle(id);
        }
        picked.toggle(id);
    }
    set_selection(session, picked);
}

pub fn set_visible(session: &mut Session, node: NodeId, visible: bool) {
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let Some(key) = doc.key(node) else {
        return;
    };
    let Some(before) = session
        .review
        .as_ref()
        .map(|review| review.visibility.own(node))
    else {
        return;
    };
    if before == visible {
        return;
    }
    let label = if visible { "表示" } else { "非表示" };
    let step = Step::new(
        label,
        vec![Edit::SetVisible {
            key,
            before,
            after: visible,
        }],
        Some(key),
    );
    super::edit::execute(session, step);
}

/// 選択を非表示にする。根が2つ以上なら、根ごとの非表示を履歴の1回分にまとめる。
pub fn hide_selected(session: &mut Session) {
    let roots = session.selection_roots();
    if let [only] = &*roots {
        set_visible(session, *only, false);
        return;
    }
    let (Some(doc), Some(review)) = (session.doc.as_ref(), session.review.as_ref()) else {
        return;
    };
    let edits: Vec<Edit> = roots
        .iter()
        .filter(|id| review.visibility.own(**id))
        .filter_map(|id| doc.key(*id))
        .map(|key| Edit::SetVisible {
            key,
            before: true,
            after: false,
        })
        .collect();
    if edits.is_empty() {
        return;
    }
    let count = edits.len();
    let primary = session.selection.and_then(|id| doc.key(id));
    let step = Step::new("非表示", edits, primary).with_selection(session.picked.keys(doc));
    if super::edit::execute(session, step).is_some() {
        session.status_text = format!(
            "部品 {} 個を非表示にしました",
            crate::ui::status::grouped(count as u64)
        );
    }
}

pub fn show_all(session: &mut Session) {
    let (Some(doc), Some(review)) = (session.doc.as_ref(), session.review.as_ref()) else {
        return;
    };
    let hidden: Vec<NodeKey> = review
        .visibility
        .hidden_own()
        .filter_map(|id| doc.key(id))
        .collect();
    if hidden.is_empty() {
        return;
    }
    let step = Step::new("すべて表示", vec![Edit::ShowAll { hidden }], None);
    super::edit::execute(session, step);
}

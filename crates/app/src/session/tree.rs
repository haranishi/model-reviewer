//! 部品の表の操作: 名前の変更。
//!
//! 約束: 成り立たない操作は、確かめを全部済ませてから断る（文書に触る前に理由を出す）。

use std::sync::Arc;

use model_reviewer_core::history::{Edit, Step};
use model_reviewer_core::scene::NodeId;

use super::Session;

/// 空の名前を入れようとしたときの文。
pub const EMPTY_NAME: &str = "名前を入力してください（空の名前は付けられません）";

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

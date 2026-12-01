//! 選んだ部品の集合。画面にも GPU にも依存しない。
//!
//! 持つのは利用者が押した部品だけで、子孫は入れない（子孫5万個の親を選んでも1件）。操作の対象は
//! 「根」（選んだ部品のうち、祖先が選ばれていないもの）で、移動・複製・削除・色・画像・書き出しが
//! 同じ `roots` を使う。親と子が両方選ばれていても、操作が当たるのは親だけである。
//!
//! 番号（`NodeId`）で持つのは、読む側（描画・一覧・当たり判定）が番号で動くからである。部品の表の
//! 構造が変わる前後だけ、`keys` と `from_keys` で鍵に直して引き直す。

use std::ops::Range;

use crate::doc::{Document, NodeKey};
use crate::scene::{NodeId, SceneRead};

/// 選んだ順の並び。最後が基準の部品。重複は無い。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionSet {
    order: Vec<NodeId>,
    /// `order` と同じ中身の昇順。`contains` の二分探索に使う。
    sorted: Vec<NodeId>,
}

impl SelectionSet {
    /// 基準の部品（最後に選んだ部品）。
    pub fn primary(&self) -> Option<NodeId> {
        self.order.last().copied()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// 選んだ順。
    pub fn iter(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.order.iter().copied()
    }

    /// 番号の昇順。
    pub fn sorted(&self) -> &[NodeId] {
        &self.sorted
    }

    /// 選ばれているか（選択の数の対数の手間）。
    pub fn contains(&self, id: NodeId) -> bool {
        self.sorted.binary_search(&id).is_ok()
    }

    /// 1個だけを選ぶ、または空にする。
    pub fn set_single(&mut self, id: Option<NodeId>) {
        self.order.clear();
        self.order.extend(id);
        self.sorted.clone_from(&self.order);
    }

    /// 選ばれていなければ足して基準にする。選ばれていれば外す（基準は1つ前に選んだ部品へ移る）。
    pub fn toggle(&mut self, id: NodeId) {
        match self.sorted.binary_search(&id) {
            Ok(at) => {
                self.sorted.remove(at);
                self.order.retain(|other| *other != id);
            }
            Err(at) => {
                self.sorted.insert(at, id);
                self.order.push(id);
            }
        }
    }

    /// 並びをまとめて置き換える（範囲と「全部」）。重複は先の1つを残し、`primary` を基準にする
    /// （並びに無ければ足す）。
    pub fn set_many(&mut self, ids: Vec<NodeId>, primary: NodeId) {
        let mut sorted = ids.clone();
        sorted.push(primary);
        sorted.sort_unstable();
        sorted.dedup();
        let mut seen = vec![false; sorted.len()];
        let mut order = Vec::with_capacity(sorted.len());
        for id in ids {
            if id == primary {
                continue;
            }
            if let Ok(at) = sorted.binary_search(&id)
                && !std::mem::replace(&mut seen[at], true)
            {
                order.push(id);
            }
        }
        order.push(primary);
        self.order = order;
        self.sorted = sorted;
    }

    /// 祖先が選ばれていない部品。番号の昇順。表の外の番号は入れない。
    pub fn roots(&self, scene: &impl SceneRead) -> Vec<NodeId> {
        let count = scene.node_count() as u32;
        let mut roots = Vec::new();
        let mut covered = 0u32;
        for &id in &self.sorted {
            if id.0 >= count {
                break;
            }
            // 行きがけ順なので、子孫は祖先の直後の `[id, subtree_end)` に入る。
            if id.0 >= covered {
                roots.push(id);
                covered = scene.subtree_end(id);
            }
        }
        roots
    }

    /// 根の部分木の番号の範囲。昇順で重ならず、隣り合う範囲は1つにつなぐ。
    pub fn ranges(&self, scene: &impl SceneRead) -> Vec<Range<u32>> {
        let mut ranges: Vec<Range<u32>> = Vec::new();
        for root in self.roots(scene) {
            let end = scene.subtree_end(root);
            match ranges.last_mut() {
                Some(last) if last.end == root.0 => last.end = end,
                _ => ranges.push(root.0..end),
            }
        }
        ranges
    }

    /// 基準の部品を含む根（基準が、選ばれた親の子孫なら、その親）。
    pub fn primary_root(&self, scene: &impl SceneRead) -> Option<NodeId> {
        let primary = self.primary()?;
        self.roots(scene)
            .into_iter()
            .rev()
            .find(|root| root.0 <= primary.0 && primary.0 < scene.subtree_end(*root))
    }

    /// 選んだ順の鍵。部品の表の構造を変える前に控える。
    pub fn keys(&self, doc: &Document) -> Vec<NodeKey> {
        self.order.iter().filter_map(|id| doc.key(*id)).collect()
    }

    /// 鍵の並びから引き直す。文書に無い鍵は落とす。最後に残った鍵が基準になる。
    pub fn from_keys(doc: &Document, keys: &[NodeKey]) -> Self {
        let mut set = Self::default();
        for key in keys {
            if let Some(id) = doc.id_of(*key)
                && !set.contains(id)
            {
                set.toggle(id);
            }
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::sample;

    fn ids(values: &[u32]) -> Vec<NodeId> {
        values.iter().copied().map(NodeId).collect()
    }

    fn picked(values: &[u32]) -> SelectionSet {
        let mut set = SelectionSet::default();
        for id in ids(values) {
            set.toggle(id);
        }
        set
    }

    #[test]
    fn toggle_adds_as_primary_and_removal_falls_back() {
        let mut set = SelectionSet::default();
        assert_eq!(set.primary(), None);
        set.toggle(NodeId(3));
        set.toggle(NodeId(1));
        set.toggle(NodeId(2));
        assert_eq!(set.primary(), Some(NodeId(2)));
        assert_eq!(set.iter().collect::<Vec<_>>(), ids(&[3, 1, 2]));
        assert_eq!(set.sorted(), ids(&[1, 2, 3]));
        // 基準を外すと、1つ前に選んだ部品が基準になる。
        set.toggle(NodeId(2));
        assert_eq!(set.primary(), Some(NodeId(1)));
        assert!(!set.contains(NodeId(2)));
        // 基準でない部品を外しても、基準は変わらない。
        set.toggle(NodeId(3));
        assert_eq!(set.primary(), Some(NodeId(1)));
        set.toggle(NodeId(1));
        assert!(set.is_empty());
        assert_eq!(set.primary(), None);
    }

    #[test]
    fn set_single_replaces_everything() {
        let mut set = picked(&[0, 3]);
        set.set_single(Some(NodeId(2)));
        assert_eq!(set.iter().collect::<Vec<_>>(), ids(&[2]));
        assert!(set.contains(NodeId(2)) && !set.contains(NodeId(0)));
        set.set_single(None);
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
    }

    #[test]
    fn set_many_dedups_and_puts_the_primary_last() {
        let mut set = SelectionSet::default();
        set.set_many(ids(&[2, 1, 2, 3, 1]), NodeId(1));
        assert_eq!(set.iter().collect::<Vec<_>>(), ids(&[2, 3, 1]));
        assert_eq!(set.primary(), Some(NodeId(1)));
        // 並びに無い基準は足す。
        set.set_many(ids(&[0]), NodeId(3));
        assert_eq!(set.iter().collect::<Vec<_>>(), ids(&[0, 3]));
        assert_eq!(set.sorted(), ids(&[0, 3]));
    }

    #[test]
    fn roots_drop_selected_descendants() {
        // 見本: 0「台」の下に 1・2、根の並びに 3。
        let doc = sample();
        assert_eq!(picked(&[1, 0]).roots(&doc), ids(&[0]));
        assert_eq!(picked(&[2, 1]).roots(&doc), ids(&[1, 2]));
        assert_eq!(picked(&[3, 2, 0]).roots(&doc), ids(&[0, 3]));
        assert_eq!(picked(&[]).roots(&doc), ids(&[]));
        // 表の外の番号は入れない。
        assert_eq!(picked(&[9, 3]).roots(&doc), ids(&[3]));
    }

    #[test]
    fn ranges_are_ascending_disjoint_and_merged() {
        let doc = sample();
        // 親と子: 親の部分木1つ。
        assert_eq!(picked(&[1, 0]).ranges(&doc), vec![0..3]);
        // 隣り合う兄弟はつなぐ。
        assert_eq!(picked(&[2, 1]).ranges(&doc), vec![1..3]);
        // 離れていれば2つ。
        assert_eq!(picked(&[3, 1]).ranges(&doc), vec![1..2, 3..4]);
        // 部分木と直後の根もつなぐ。
        assert_eq!(picked(&[3, 0]).ranges(&doc), vec![0..4]);
        assert!(picked(&[]).ranges(&doc).is_empty());
    }

    #[test]
    fn primary_root_is_the_selected_ancestor() {
        let doc = sample();
        // 基準 1 は、選ばれた親 0 の子。
        assert_eq!(picked(&[0, 3, 1]).primary_root(&doc), Some(NodeId(0)));
        assert_eq!(picked(&[3, 1]).primary_root(&doc), Some(NodeId(1)));
        assert_eq!(picked(&[]).primary_root(&doc), None);
    }

    #[test]
    fn keys_survive_a_structure_change_and_drop_removed_parts() {
        let mut doc = sample();
        let set = picked(&[3, 1, 2]);
        let keys = set.keys(&doc);
        assert_eq!(keys, vec![NodeKey(3), NodeKey(1), NodeKey(2)]);
        // 脚A（番号 1）を取り除くと、後ろの番号が1つずつ前へずれる。
        doc.remove_subtree(NodeKey(1)).unwrap();
        let back = SelectionSet::from_keys(&doc, &keys);
        assert_eq!(back.iter().collect::<Vec<_>>(), ids(&[2, 1]));
        assert_eq!(back.primary(), Some(NodeId(1)));
        assert_eq!(doc.key(NodeId(1)), Some(NodeKey(2)));
        // 同じ鍵が2回あっても1件。
        let twice = SelectionSet::from_keys(&doc, &[NodeKey(3), NodeKey(3)]);
        assert_eq!(twice.len(), 1);
    }
}

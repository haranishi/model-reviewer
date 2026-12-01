//! まとめた構造変更。2個以上の部分木の削除・挿入・親の付け替えを、1回の作り直しで行う。
//!
//! 1個ずつ行うと、1回ごとに後ろの部品と鍵の表を書き直すので、部品10万個で 1,000 個を動かすと
//! 秒の単位になる。ここでは新しい並びを1回で作り、親の番号・部分木の終わり・描画の範囲・鍵の表を
//! 1回の走査で付け直す。行きがけ順では、深さの並びだけで木の形が決まることを使う。手間は部品の
//! 数に比例し、動かす数にはよらない。
//!
//! 約束: 確かめを全部済ませてから書き換える。断るときは文書を1ビットも変えない。
//!
//! 付け替えは、部品の `world` と外形に触れない（変えるのは `local`・親・深さ・並びだけ）。見た目を
//! 保つ操作なので、`world` は移す前と1ビットも違わないのが正しく、取り消した後の文書も元と
//! ビット単位で等しくなる。`world` を「親の `world` × `local`」で作り直すと、丸めで最後の桁が動く。

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use glam::Affine3A;

use super::{DocError, DocNode, Document, NodeKey, Place, Subtree};
use crate::math::Aabb;
use crate::scene::{Draw, NodeId, SceneRead};

/// `Batch::new_of_old` で、消えた部品を表す値。
pub const GONE: u32 = u32::MAX;

/// まとめた変更の結果。`new_of_old[古い番号]` が新しい番号（消えた部品は `GONE`）。
#[derive(Clone, Debug, PartialEq)]
pub struct Batch<T> {
    pub value: T,
    pub new_of_old: Vec<u32>,
}

/// 取り除いた（または足す）部分木と、その場所。`at` は、部分木が入っている側の文書での根の番号
/// （削除なら取り除く前、挿入なら入れた後）。`parent` は根の親の鍵。
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub at: u32,
    pub parent: Option<NodeKey>,
    pub piece: Subtree,
}

/// 親を付け替える部分木1つ。`from_at` と `from_parent` は移す前の根の番号と親、`before` と
/// `after` は移す前後の `local`。子孫の数によらず同じ大きさ。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    pub key: NodeKey,
    pub from_at: u32,
    pub from_parent: Option<NodeKey>,
    pub before: Affine3A,
    pub after: Affine3A,
}

/// 新しい並びに継ぐ部分木。`nodes` の深さは根を 0 とした相対値、`draws` の範囲は `draws` の中の
/// 相対値。親の番号と部分木の終わりは、継ぐときに付け直す。
struct Graft {
    /// 作り直した後の文書での根の番号。
    at: u32,
    parent: Option<NodeKey>,
    nodes: Vec<DocNode>,
    draws: Vec<Draw>,
    /// 文書の中から動かす部分木なら、いまの根の番号（番号の付け替えの表に入れる）。
    old_start: Option<u32>,
}

impl Document {
    /// 名前を替え、前の名前を返す。
    pub fn set_name(&mut self, key: NodeKey, name: Arc<str>) -> Result<Arc<str>, DocError> {
        let id = self.id_of(key).ok_or(DocError::UnknownKey(key))?;
        Ok(std::mem::replace(&mut self.nodes[id.0 as usize].name, name))
    }

    /// 形状を持たない部品1個（まとめ役）からなる部分木を作る。文書は変えない（入れるのは
    /// `insert_subtree`）。変形は単位行列で、`world` は親と同じになる。
    pub fn empty_piece(&mut self, name: &str, place: Place) -> Result<(Place, Subtree), DocError> {
        self.resolve(place)?;
        let parent_world = place
            .parent
            .and_then(|key| self.id_of(key))
            .map_or(Affine3A::IDENTITY, |id| self.nodes[id.0 as usize].world);
        let key = self.allocate_key();
        let node = DocNode {
            key,
            name: Arc::from(name),
            parent: None,
            subtree_end: 1,
            depth: 0,
            local: Affine3A::IDENTITY,
            world: parent_world * Affine3A::IDENTITY,
            draws: 0..0,
            world_aabb: Aabb::empty(),
            template: None,
            opened_node: None,
        };
        Ok((
            place,
            Subtree {
                nodes: vec![node],
                draws: Vec::new(),
                visible_own: vec![true],
                annotations: Vec::new(),
            },
        ))
    }

    /// 2個以上（1個でもよい）の部分木を1回の作り直しで取り除く。`roots` は、互いに重ならない
    /// 部分木の根（同じ鍵が2回ある、根が別の根の中にある、鍵が無い、のどれかなら断る）。
    /// 返す `Cut` は番号の昇順。`piece` の表示の設定と注釈は空（`ReviewState` を持つ側が埋める）。
    pub fn remove_subtrees(&mut self, roots: &[NodeKey]) -> Result<Batch<Vec<Cut>>, DocError> {
        let ranges = self.disjoint_ranges(roots.iter().copied())?;
        let cuts: Vec<Cut> = ranges
            .iter()
            .map(|range| Cut {
                at: range.start,
                parent: self.parent_key(range.start),
                piece: self.copy_piece(range),
            })
            .collect();
        let bases = self.check(&ranges, &[])?;
        let new_of_old = self.rebuild(&ranges, Vec::new(), &bases);
        Ok(Batch {
            value: cuts,
            new_of_old,
        })
    }

    /// `remove_subtrees` の逆。`cuts` は `at` の昇順で、`at` は入れた後の文書での根の番号。
    /// 部分木の `world`・`world_aabb` はそのまま使う。断ったときは `cuts` を返す。
    pub fn insert_subtrees(&mut self, cuts: Vec<Cut>) -> Result<Batch<()>, (DocError, Vec<Cut>)> {
        if let Err(error) = self.check_foreign(&cuts) {
            return Err((error, cuts));
        }
        let mut extras = Vec::with_capacity(cuts.len());
        let grafts: Vec<Graft> = cuts
            .into_iter()
            .map(|cut| {
                extras.push((cut.piece.visible_own, cut.piece.annotations));
                Graft {
                    at: cut.at,
                    parent: cut.parent,
                    nodes: cut.piece.nodes,
                    draws: cut.piece.draws,
                    old_start: None,
                }
            })
            .collect();
        match self.check(&[], &grafts) {
            Ok(bases) => Ok(Batch {
                value: (),
                new_of_old: self.rebuild(&[], grafts, &bases),
            }),
            Err(error) => {
                let cuts = grafts
                    .into_iter()
                    .zip(extras)
                    .map(|(graft, (visible_own, annotations))| Cut {
                        at: graft.at,
                        parent: graft.parent,
                        piece: Subtree {
                            nodes: graft.nodes,
                            draws: graft.draws,
                            visible_own,
                            annotations,
                        },
                    })
                    .collect();
                Err((error, cuts))
            }
        }
    }

    /// 部分木の親を付け替える。前向きは、`moved` の部分木（`from_at` の昇順）を、並びの順のまま
    /// `to` へ続けて置き、根の `local` を `after` にする。逆向きは、それぞれを `from_at` と
    /// `from_parent` へ戻し、`local` を `before` にする。`world` と外形には触れない。
    ///
    /// 断るのは、鍵が無い、部分木が重なる、`from_at`・`from_parent` がいまの文書と合わない
    /// （前向き）、行き先が動かす部分木の中にある、行き先の次の兄弟も一緒に動く、行列が有限で
    /// ない、のどれか。断るときは何も変えない。
    pub fn move_subtrees(
        &mut self,
        to: Place,
        moved: &[Moved],
        forward: bool,
    ) -> Result<Batch<()>, DocError> {
        if moved
            .iter()
            .any(|m| !m.before.is_finite() || !m.after.is_finite())
        {
            return Err(DocError::NonFinite);
        }
        if moved
            .windows(2)
            .any(|pair| pair[0].from_at >= pair[1].from_at)
        {
            return Err(DocError::InvalidPiece);
        }
        let ranges = self.disjoint_ranges(moved.iter().map(|m| m.key))?;
        // `disjoint_ranges` は番号の昇順に並べる。`moved` と同じ順でなければ、形が食い違っている。
        for (range, m) in ranges.iter().zip(moved) {
            if self.nodes[range.start as usize].key != m.key {
                return Err(DocError::InvalidPiece);
            }
        }
        let mut grafts = Vec::with_capacity(moved.len());
        if forward {
            for (range, m) in ranges.iter().zip(moved) {
                if range.start != m.from_at || self.parent_key(range.start) != m.from_parent {
                    return Err(DocError::InvalidPiece);
                }
            }
            let inside = |id: u32| ranges.iter().any(|range| range.contains(&id));
            let parent = match to.parent {
                Some(key) => Some(self.id_of(key).ok_or(DocError::InvalidPlace)?),
                None => None,
            };
            if parent.is_some_and(|id| inside(id.0)) {
                return Err(DocError::InvalidPlace);
            }
            let point = self.resolve(to)?;
            if to.next_sibling.is_some() && inside(point) {
                return Err(DocError::InvalidPlace);
            }
            let before_point: u32 = ranges
                .iter()
                .filter(|range| range.end <= point)
                .map(|range| range.end - range.start)
                .sum();
            let mut at = point - before_point;
            for (range, m) in ranges.iter().zip(moved) {
                let len = range.end - range.start;
                grafts.push(self.own_graft(range, at, to.parent, m.after));
                at += len;
            }
        } else {
            for (range, m) in ranges.iter().zip(moved) {
                grafts.push(self.own_graft(range, m.from_at, m.from_parent, m.before));
            }
        }
        let bases = self.check(&ranges, &grafts)?;
        Ok(Batch {
            value: (),
            new_of_old: self.rebuild(&ranges, grafts, &bases),
        })
    }

    /// 鍵の部分木の範囲を番号の昇順で返す。同じ鍵が2回あるか、部分木が重なれば断る。
    fn disjoint_ranges(
        &self,
        keys: impl Iterator<Item = NodeKey>,
    ) -> Result<Vec<Range<u32>>, DocError> {
        let mut ranges = Vec::new();
        for key in keys {
            let id = self.id_of(key).ok_or(DocError::UnknownKey(key))?;
            ranges.push(self.subtree(id));
        }
        if ranges.is_empty() {
            return Err(DocError::InvalidPiece);
        }
        ranges.sort_unstable_by_key(|range| range.start);
        if ranges.windows(2).any(|pair| pair[1].start < pair[0].end) {
            return Err(DocError::InvalidPiece);
        }
        Ok(ranges)
    }

    fn parent_key(&self, index: u32) -> Option<NodeKey> {
        self.nodes[index as usize]
            .parent
            .map(|parent| self.nodes[parent.0 as usize].key)
    }

    /// 部分木の写し（相対値。`remove_subtree` が返すものと同じ形）。
    fn copy_piece(&self, range: &Range<u32>) -> Subtree {
        let start = range.start as usize;
        let end = range.end as usize;
        let root_depth = self.nodes[start].depth;
        let draw_start = self.nodes[start].draws.start;
        let draw_end = self.draw_cursor(end);
        let nodes = self.nodes[start..end]
            .iter()
            .enumerate()
            .map(|(offset, node)| {
                let mut node = node.clone();
                node.parent = if offset == 0 {
                    None
                } else {
                    node.parent.map(|parent| NodeId(parent.0 - range.start))
                };
                node.subtree_end -= range.start;
                node.depth -= root_depth;
                node.draws = node.draws.start - draw_start..node.draws.end - draw_start;
                node
            })
            .collect();
        Subtree {
            nodes,
            draws: self.draws[draw_start as usize..draw_end as usize].to_vec(),
            visible_own: Vec::new(),
            annotations: Vec::new(),
        }
    }

    /// 文書の中の部分木を、別の場所へ継ぐ形にする。根の `local` を差し替える。
    fn own_graft(
        &self,
        range: &Range<u32>,
        at: u32,
        parent: Option<NodeKey>,
        local: Affine3A,
    ) -> Graft {
        let mut piece = self.copy_piece(range);
        piece.nodes[0].local = local;
        Graft {
            at,
            parent,
            nodes: piece.nodes,
            draws: piece.draws,
            old_start: Some(range.start),
        }
    }

    /// 外から入れる部分木の中身（形・鍵・形状と貼り方の参照・数）を確かめる。
    fn check_foreign(&self, cuts: &[Cut]) -> Result<(), DocError> {
        if cuts.is_empty() {
            return Err(DocError::InvalidPiece);
        }
        let primitive_count = self.primitive_count();
        let mut seen = HashSet::new();
        let mut nodes = self.nodes.len() as u64;
        let mut draws = self.draws.len() as u64;
        for cut in cuts {
            if !cut.piece.is_well_formed() {
                return Err(DocError::InvalidPiece);
            }
            if cut.piece.draws.iter().any(|draw| {
                draw.prim.0 as usize >= primitive_count
                    || draw.tex.is_some_and(|id| self.tex_use(id).is_none())
            }) {
                return Err(DocError::InvalidPiece);
            }
            for node in &cut.piece.nodes {
                if self.index_of.contains_key(&node.key) || !seen.insert(node.key) {
                    return Err(DocError::InvalidPiece);
                }
            }
            nodes += cut.piece.nodes.len() as u64;
            draws += cut.piece.draws.len() as u64;
        }
        if nodes > u64::from(u32::MAX) || draws > u64::from(u32::MAX) {
            return Err(DocError::TooLarge);
        }
        Ok(())
    }

    /// 作り直した後の並びが木として正しいかを、文書を変えずに確かめる。`drop` は取り除く範囲
    /// （昇順で重ならない部分木）、`grafts` は継ぐ部分木。返すのは、継ぐ部分木ごとの根の深さ。
    ///
    /// 確かめること: 継ぐ場所が昇順で並びの中にある。残る部品の親が変わらない。継ぐ根の親が
    /// `parent` の鍵である（親が取り除かれていたり、場所が部分木の途中だったりすれば合わない）。
    fn check(&self, drop: &[Range<u32>], grafts: &[Graft]) -> Result<Vec<u32>, DocError> {
        let mut bases = Vec::with_capacity(grafts.len());
        // いま出している部品の祖先の鍵（深さ順）。
        let mut open: Vec<NodeKey> = Vec::new();
        let mut next_drop = 0;
        let mut next_graft = 0;
        let mut old = 0u32;
        let mut at = 0u32;
        let count = self.nodes.len() as u32;
        loop {
            if let Some(graft) = grafts.get(next_graft)
                && graft.at == at
            {
                let base = match graft.parent {
                    Some(key) => {
                        let id = self.id_of(key).ok_or(DocError::InvalidPlace)?;
                        self.nodes[id.0 as usize].depth + 1
                    }
                    None => 0,
                };
                if (open.len() as u32) < base {
                    return Err(DocError::InvalidPlace);
                }
                open.truncate(base as usize);
                if open.last().copied() != graft.parent {
                    return Err(DocError::InvalidPlace);
                }
                for node in &graft.nodes {
                    let depth = (base + node.depth) as usize;
                    if open.len() < depth {
                        return Err(DocError::InvalidPiece);
                    }
                    open.truncate(depth);
                    open.push(node.key);
                }
                bases.push(base);
                at = at
                    .checked_add(graft.nodes.len() as u32)
                    .ok_or(DocError::TooLarge)?;
                next_graft += 1;
                continue;
            }
            if let Some(range) = drop.get(next_drop)
                && range.start == old
            {
                old = range.end;
                next_drop += 1;
                continue;
            }
            if old >= count {
                break;
            }
            let node = &self.nodes[old as usize];
            let depth = node.depth as usize;
            if open.len() < depth {
                return Err(DocError::InvalidPlace);
            }
            open.truncate(depth);
            if open.last().copied() != self.parent_key(old) {
                return Err(DocError::InvalidPlace);
            }
            open.push(node.key);
            old += 1;
            at += 1;
        }
        if next_graft != grafts.len() {
            return Err(DocError::InvalidPlace);
        }
        Ok(bases)
    }

    /// `check` を通った並びへ作り直す。返すのは番号の付け替えの表（古い番号 → 新しい番号）。
    fn rebuild(&mut self, drop: &[Range<u32>], grafts: Vec<Graft>, bases: &[u32]) -> Vec<u32> {
        let old_nodes = std::mem::take(&mut self.nodes);
        let old_draws = std::mem::take(&mut self.draws);
        let mut new_of_old = vec![GONE; old_nodes.len()];
        let grafted: usize = grafts.iter().map(|graft| graft.nodes.len()).sum();
        let dropped: usize = drop.iter().map(|range| range.len()).sum();
        let mut nodes: Vec<DocNode> = Vec::with_capacity(old_nodes.len() + grafted - dropped);
        let mut draws: Vec<Draw> = Vec::with_capacity(old_draws.len());
        // いま出している部品の祖先の番号（深さ順）。閉じるときに部分木の終わりを入れる。
        let mut open: Vec<u32> = Vec::new();
        let mut place = |mut node: DocNode,
                         depth: u32,
                         own: &[Draw],
                         nodes: &mut Vec<DocNode>,
                         draws: &mut Vec<Draw>| {
            let index = nodes.len() as u32;
            while open.len() > depth as usize {
                if let Some(closed) = open.pop() {
                    nodes[closed as usize].subtree_end = index;
                }
            }
            let start = draws.len() as u32;
            draws.extend_from_slice(own);
            node.parent = open.last().copied().map(NodeId);
            node.depth = depth;
            node.draws = start..draws.len() as u32;
            open.push(index);
            nodes.push(node);
        };
        let mut grafts = grafts.into_iter().zip(bases).peekable();
        let mut next_drop = 0;
        let mut olds = old_nodes.into_iter().enumerate().peekable();
        loop {
            if let Some((graft, _)) = grafts.peek()
                && graft.at as usize == nodes.len()
            {
                let Some((graft, base)) = grafts.next() else {
                    break;
                };
                for (offset, node) in graft.nodes.into_iter().enumerate() {
                    if let Some(start) = graft.old_start {
                        new_of_old[start as usize + offset] = nodes.len() as u32;
                    }
                    if node.key.0 >= self.next_key {
                        self.next_key = node.key.0 + 1;
                    }
                    let own = node.draws.start as usize..node.draws.end as usize;
                    let depth = base + node.depth;
                    place(node, depth, &graft.draws[own], &mut nodes, &mut draws);
                }
                continue;
            }
            let Some((index, _)) = olds.peek() else {
                break;
            };
            if let Some(range) = drop.get(next_drop)
                && range.start as usize == *index
            {
                for _ in range.clone() {
                    olds.next();
                }
                next_drop += 1;
                continue;
            }
            let Some((index, node)) = olds.next() else {
                break;
            };
            new_of_old[index] = nodes.len() as u32;
            let own = node.draws.start as usize..node.draws.end as usize;
            let depth = node.depth;
            place(node, depth, &old_draws[own], &mut nodes, &mut draws);
        }
        let end = nodes.len() as u32;
        for closed in open {
            nodes[closed as usize].subtree_end = end;
        }
        self.index_of.clear();
        self.index_of.reserve(nodes.len());
        for (index, node) in nodes.iter().enumerate() {
            self.index_of.insert(node.key, index as u32);
        }
        self.nodes = nodes;
        self.draws = draws;
        self.recompute_bounds();
        new_of_old
    }
}

//! 親の付け替えの計算。文書を変えずに、移した後の `local` と、断る理由を返す。
//!
//! まとめる・ばらす・行のドラッグは、どれも「いくつかの部分木を、1つの場所へ、並びの順のまま
//! 移す」である。ここでは見た目（`world`）を保つ `local` を作り、成り立たない場合を全部ここで
//! 断る。呼ぶ側は、返った並びをそのまま `Edit::MoveNodes` に入れる。
//!
//! - 新しい親が今の親と同じ行列を持つなら、計算せずに今の `local` を使う（1ビットも変えない）。
//! - そうでなければ「新しい親の `world` の逆行列 × 今の `world`」。倍精度で計算して丸めを抑える。
//! - 移した後の `local` が位置・回転・大きさに分けられないなら断る（数値の欄と同じ判定）。数値の
//!   欄で直せない部品を、付け替えで新しく作らないための線である。

use std::sync::Arc;

use glam::{Affine3A, DAffine3, DMat3};

use crate::doc::{DocNode, Document, Moved, NodeKey, Subtree};
use crate::gizmo;
use crate::history::Edit;
use crate::scene::{NodeId, SceneRead};

/// 付け替え・ばらすを断る理由。名前は、当たった部品を1つ入れる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 移す部品が無い、または番号が文書に無い。
    Nothing,
    /// 行き先が、移す部品そのものか、その子孫。
    IntoItself { name: Arc<str> },
    /// 移した後の `local` が、位置・回転・大きさに分けられない。
    NotSeparable { name: Arc<str> },
    /// 新しい親の `world` が逆にできない（大きさ 0）。
    ZeroScaleParent { name: Arc<str> },
    /// 移した後の `local` を単精度に丸めると、今の場所に戻らない（親が遠すぎる・小さすぎる）。
    TooFar { name: Arc<str> },
    /// スキンを持つ・骨である・アニメーションの対象である。
    FixedParent { name: Arc<str> },
    /// 移すと、祖先（骨・アニメーションの対象）から継ぐ動きが変わる。
    InheritedMotion { name: Arc<str> },
    /// 移すと、1つのスキンの骨が共通の根を持たなくなる。
    SplitsSkin { name: Arc<str> },
    /// 移すと、中の骨が、スキンの指す骨組みの根（`skeleton`）の下から出る。
    LeavesSkeleton { name: Arc<str> },
    /// ばらす対象が形状を持つ。
    HasShape { name: Arc<str> },
    /// ばらす対象に子が無い。
    NoChildren { name: Arc<str> },
    /// ばらす対象が、描く形のほかのデータ（カメラ・線や点のメッシュ・拡張・`extras`）を持つ。
    HasData { name: Arc<str> },
}

impl Refusal {
    pub fn message_ja(&self) -> String {
        match self {
            Self::Nothing => "移す部品がありません".to_owned(),
            Self::IntoItself { name } => {
                format!("「{name}」を、自分の中へは移せません")
            }
            Self::NotSeparable { name } => format!(
                "「{name}」は移せません。軸ごとに倍率の違う部品が間にあり、形を保てません。親の拡大をそろえるか、部品の回転を戻してください"
            ),
            Self::ZeroScaleParent { name } => {
                format!("大きさが 0 の部品「{name}」の下へは移せません")
            }
            Self::TooFar { name } => format!(
                "「{name}」は移せません。行き先の親との離れ方か大きさの違いが大きすぎて、移した後の位置を正確に持てず、書き出すとずれます"
            ),
            Self::FixedParent { name } => {
                format!("「{name}」は骨やアニメーションで動く部品なので、親を替えられません")
            }
            Self::InheritedMotion { name } => format!(
                "「{name}」は移せません。骨やアニメーションで動く部品の中と外をまたぐと、再生したときの動きが変わります"
            ),
            Self::SplitsSkin { name } => format!(
                "「{name}」は移せません。中の骨が、同じスキンのほかの骨と別の枝に分かれ、書き出したファイルが読めなくなります"
            ),
            Self::LeavesSkeleton { name } => format!(
                "「{name}」は移せません。中の骨が、スキンの決めた骨組みの根の外へ出て、書き出したファイルが読めなくなります"
            ),
            Self::HasShape { name } => format!("「{name}」は形を持つ部品なので、ばらせません"),
            Self::NoChildren { name } => {
                format!("「{name}」には中の部品が無いので、ばらせません")
            }
            Self::HasData { name } => {
                format!("「{name}」は、カメラや線などのデータを持つ部品なので、ばらせません")
            }
        }
    }
}

/// 部品が「親を替えられないノード」か。開いたファイルの番号で調べる。複製は、元の部品の番号を
/// 引き継いで調べる。
pub fn is_fixed(doc: &Document, node: &DocNode) -> bool {
    listed(doc, node, &doc.base().source.fixed_parents)
}

/// 部品が、描く形のほかのデータ（カメラ・線や点のメッシュ・拡張・`extras`）を持つか。複製は、
/// 元のノードの中身を写して書き出すので、元の部品の番号で調べる。
pub fn has_data(doc: &Document, node: &DocNode) -> bool {
    listed(doc, node, &doc.base().source.payload_nodes)
}

/// 部品の、開いたファイルでの番号（複製は元の部品の番号）が `files`（昇順）にあるか。
fn listed(doc: &Document, node: &DocNode, files: &[u32]) -> bool {
    if files.is_empty() {
        return false;
    }
    let opened = node
        .opened_node
        .and_then(|id| doc.base().nodes.get(id.0 as usize))
        .map(|opened| opened.gltf_index);
    [opened, node.template]
        .into_iter()
        .flatten()
        .any(|file| files.binary_search(&file).is_ok())
}

/// 構造を変える操作（足す・消す・移す）が、開いたシーンのほかのシーンも使う部品の、子の並びを
/// 変えるなら、その部品の名前。共有するノードの `children` を変えると、編集していないシーン
/// から部品が消える・現れる。足した部品（ファイルに無い）は、ほかのシーンから届かない。
pub fn shared_parent_touched(doc: &Document, edits: &[Edit]) -> Option<Arc<str>> {
    let shared = &doc.base().source.other_scene_nodes;
    if shared.is_empty() {
        return None;
    }
    // ファイルにある部品そのものだけを見る。写しは新しいノードとして書き出すので、ほかのシーン
    // からは届かない（元の部品の番号を引き継いで調べると、写しの中の削除まで断ってしまう）。
    let hit = |key: Option<NodeKey>| -> Option<Arc<str>> {
        let id = doc.id_of(key?)?;
        let file = doc.file_index(id)?;
        let name = &doc.node(id)?.name;
        shared
            .binary_search(&file)
            .is_ok()
            .then(|| Arc::clone(name))
    };
    // 削除の依頼は、戻す場所がまだ埋まっていない。取り除く根の、いまの親を見る。
    let parent_of = |piece: &Subtree| -> Option<NodeKey> {
        let id = doc.id_of(piece.nodes.first()?.key)?;
        doc.key(doc.node(id)?.parent?)
    };
    edits.iter().find_map(|edit| match edit {
        Edit::Insert { at, .. } => hit(at.parent),
        Edit::InsertMany { cuts } => cuts.iter().find_map(|cut| hit(cut.parent)),
        Edit::Remove { piece, .. } => hit(parent_of(piece)),
        Edit::RemoveMany { cuts } => cuts.iter().find_map(|cut| hit(parent_of(&cut.piece))),
        Edit::MoveNodes { to, moved } => {
            hit(to.parent).or_else(|| moved.iter().find_map(|moved| hit(moved.from_parent)))
        }
        _ => None,
    })
}

/// 付け替えが、ほかのシーンの根である部品に親を付けるなら、その部品の名前。そのシーンは、親の
/// あるノードを根として持つことになり（glTF の決まりに反する）、移した後の `local` をそのまま
/// 読むので位置もずれる。最上位の中での並べ替えは親を付けないので通す。ファイルにある部品
/// そのものだけを見る（写しは新しいノードとして書き出すので、ほかのシーンの根ではない）。
pub fn other_scene_root_moved(doc: &Document, edits: &[Edit]) -> Option<Arc<str>> {
    let roots = &doc.base().source.other_scene_roots;
    if roots.is_empty() {
        return None;
    }
    edits.iter().find_map(|edit| match edit {
        Edit::MoveNodes { to, moved } if to.parent.is_some() => moved.iter().find_map(|moved| {
            let id = doc.id_of(moved.key)?;
            let file = doc.file_index(id)?;
            // もともと親がある部品は、ここで親を付けるわけではない。
            if moved.from_parent.is_some() || roots.binary_search(&file).is_err() {
                return None;
            }
            Some(Arc::clone(&doc.node(id)?.name))
        }),
        _ => None,
    })
}

/// `from`（その部品自身を含む）から上へたどって、最初に当たる「自分の変形が変わりうるノード」
/// （骨と、位置・回転・大きさのアニメーションの対象）。その下の部品は、この祖先の動きを継ぐ。
/// 付け替えの前後でこれが同じなら、継ぐ動きは変わらない（間の部品は動かず、移した後の `local`
/// が差を打ち消す）。モーフの重みだけが動くノードは、子孫の位置を変えないので数えない。
fn motion_source(doc: &Document, from: Option<NodeId>) -> Option<NodeId> {
    let mut at = from;
    while let Some(id) = at {
        let node = doc.node(id)?;
        if listed(doc, node, &doc.base().source.moving_nodes) {
            return Some(id);
        }
        at = node.parent;
    }
    None
}

/// `roots`（番号の昇順で、互いに重ならない部分木の根）を、`parent` の子（`None` は最上位）へ
/// 移すときの並び。`from_at` はいまの文書での番号。文書は変えない。
///
/// 1つでも断る条件に当たれば、全部をやめる。
pub fn into_parent(
    doc: &Document,
    roots: &[NodeId],
    parent: Option<NodeId>,
) -> Result<Vec<Moved>, Refusal> {
    plan(doc, roots, parent, false)
}

/// `into_parent` と同じ並びを、`parent` の子として新しく作るまとめ役の下へ移すものとして作る
/// （「まとめる」）。姿勢は `parent` の子と同じ（まとめ役は単位行列）。骨の検査だけが違い、
/// 移す根は全部、作る予定のまとめ役という1つの仮の親の下に集まるものとして見る。最上位に
/// 作るまとめ役へ、離れた枝の骨を一緒に入れても、骨は別々の根に分かれない。
pub fn into_new_group(
    doc: &Document,
    roots: &[NodeId],
    parent: Option<NodeId>,
) -> Result<Vec<Moved>, Refusal> {
    plan(doc, roots, parent, true)
}

fn plan(
    doc: &Document,
    roots: &[NodeId],
    parent: Option<NodeId>,
    grouped: bool,
) -> Result<Vec<Moved>, Refusal> {
    if roots.is_empty() {
        return Err(Refusal::Nothing);
    }
    let target = match parent {
        Some(id) => Some(doc.node(id).ok_or(Refusal::Nothing)?),
        None => None,
    };
    let target_world = target.map_or(Affine3A::IDENTITY, |node| node.world);
    // 動く祖先を持てるのは、開いたファイルに骨かアニメーションがあるときだけ。
    let motion = !doc.base().source.moving_nodes.is_empty();
    let target_motion = if motion {
        motion_source(doc, parent)
    } else {
        None
    };
    // 逆行列は、要るときに1回だけ作る。
    let mut inverse: Option<DAffine3> = None;
    let mut moved = Vec::with_capacity(roots.len());
    for &root in roots {
        let node = doc.node(root).ok_or(Refusal::Nothing)?;
        if parent.is_some_and(|to| doc.subtree(root).contains(&to.0)) {
            return Err(Refusal::IntoItself {
                name: Arc::clone(&node.name),
            });
        }
        if is_fixed(doc, node) {
            return Err(Refusal::FixedParent {
                name: Arc::clone(&node.name),
            });
        }
        if motion && node.parent != parent && motion_source(doc, node.parent) != target_motion {
            return Err(Refusal::InheritedMotion {
                name: Arc::clone(&node.name),
            });
        }
        let current_world = node
            .parent
            .and_then(|id| doc.node(id))
            .map_or(Affine3A::IDENTITY, |parent| parent.world);
        let after = if node.parent == parent || current_world == target_world {
            node.local
        } else {
            let inverse = match inverse {
                Some(inverse) => inverse,
                None => {
                    let made = invert(&target_world).ok_or_else(|| Refusal::ZeroScaleParent {
                        name: target.map_or_else(|| Arc::from(""), |node| Arc::clone(&node.name)),
                    })?;
                    *inverse.insert(made)
                }
            };
            let after = to_single(&(inverse * to_double(&node.world)));
            if !after.is_finite() || gizmo::decompose(&after).is_none() {
                return Err(Refusal::NotSeparable {
                    name: Arc::clone(&node.name),
                });
            }
            if !keeps_place(&target_world, &after, &node.world) {
                return Err(Refusal::TooFar {
                    name: Arc::clone(&node.name),
                });
            }
            after
        };
        moved.push(Moved {
            key: node.key,
            from_at: root.0,
            from_parent: node.parent.and_then(|id| doc.key(id)),
            before: node.local,
            after,
        });
    }
    skins_kept(doc, roots, parent, grouped)?;
    Ok(moved)
}

/// 最上位に作る予定のまとめ役を表す仮の番号（実在の部品の番号にならない）。
const NEW_GROUP: NodeId = NodeId(u32::MAX);

/// `roots`（番号の昇順）を `parent` の子へ移した後も、スキンごとに、骨が共通の根を持ち、
/// `skeleton` があればその下に残るか。glTF の決まりで、破ると書き出したファイルをほかの
/// ソフトが読めない。骨そのものは親を替えられないが、骨を含む枝ごと移すと破れる。もともと
/// 守れていないスキンは、ここでは止めない。ファイルにある部品だけを見る（写しは骨ではない）。
///
/// `grouped` は、`parent` の子として作るまとめ役の下へ移すとき。最上位に作るなら、移す根は
/// それぞれが最上位になるのではなく、まとめ役（`NEW_GROUP`）が共通の最上位になる。
fn skins_kept(
    doc: &Document,
    roots: &[NodeId],
    parent: Option<NodeId>,
    grouped: bool,
) -> Result<(), Refusal> {
    let skins = &doc.base().source.skins;
    if skins.is_empty() {
        return Ok(());
    }
    debug_assert!(roots.is_sorted());
    // 上へたどって、いまの最上位と、通った「移す根」を返す。
    let trace = |from: NodeId| -> (NodeId, Option<NodeId>) {
        let (mut at, mut carried) = (from, None);
        loop {
            if roots.binary_search(&at).is_ok() {
                carried = Some(at);
            }
            match doc.parent(at) {
                Some(up) => at = up,
                None => return (at, carried),
            }
        }
    };
    let name = |id: NodeId| -> Arc<str> {
        doc.node(id)
            .map_or_else(|| Arc::from(""), |node| Arc::clone(&node.name))
    };
    let target_top = parent.map(|id| trace(id).0);
    for skin in skins {
        let skeleton = skin.skeleton.and_then(|file| doc.find_file_index(file));
        // 最初の骨の（今の最上位、移した後の最上位、通った移す根）。
        let mut first: Option<(NodeId, NodeId, Option<NodeId>)> = None;
        let mut was_common = true;
        let mut split: Option<NodeId> = None;
        for &file in &skin.joints {
            let Some(joint) = doc.find_file_index(file) else {
                continue;
            };
            let (top, carried) = trace(joint);
            // 最上位へ移す根は、それ自身が最上位になる。
            let own_top = |root| if grouped { NEW_GROUP } else { root };
            let after = carried.map_or(top, |root| target_top.unwrap_or(own_top(root)));
            match first {
                None => first = Some((top, after, carried)),
                Some((first_top, first_after, first_carried)) => {
                    was_common &= top == first_top;
                    if after != first_after && split.is_none() {
                        split = carried.or(first_carried);
                    }
                }
            }
            let (Some(root), Some(skeleton)) = (carried, skeleton) else {
                continue;
            };
            // 骨組みの根ごと移すなら、中の関係は変わらない。
            if !doc.subtree(skeleton).contains(&joint.0) || doc.subtree(root).contains(&skeleton.0)
            {
                continue;
            }
            if !parent.is_some_and(|to| doc.subtree(skeleton).contains(&to.0)) {
                return Err(Refusal::LeavesSkeleton { name: name(root) });
            }
        }
        if let (true, Some(root)) = (was_common, split) {
            return Err(Refusal::SplitsSkin { name: name(root) });
        }
    }
    Ok(())
}

/// まとめ役 `group` の子の全部を、`group` の親の子へ出すときの並び。逆行列を使わず、
/// 「まとめ役の `local` × 子の `local`」で作る。まとめ役が単位行列なら、子の `local` は
/// 1ビットも変わらない。
pub fn out_of_group(doc: &Document, group: NodeId) -> Result<Vec<Moved>, Refusal> {
    let node = doc.node(group).ok_or(Refusal::Nothing)?;
    if !doc.draws(group).is_empty() {
        return Err(Refusal::HasShape {
            name: Arc::clone(&node.name),
        });
    }
    let children = children(doc, group);
    if children.is_empty() {
        return Err(Refusal::NoChildren {
            name: Arc::clone(&node.name),
        });
    }
    // 描く形が無くても、カメラや線のメッシュを持つノードは空のまとめ役ではない。
    if has_data(doc, node) {
        return Err(Refusal::HasData {
            name: Arc::clone(&node.name),
        });
    }
    if is_fixed(doc, node) {
        return Err(Refusal::FixedParent {
            name: Arc::clone(&node.name),
        });
    }
    let unchanged = node.local == Affine3A::IDENTITY;
    let outer_world = node
        .parent
        .and_then(|id| doc.node(id))
        .map_or(Affine3A::IDENTITY, |parent| parent.world);
    let mut moved = Vec::with_capacity(children.len());
    for &child_id in &children {
        let Some(child) = doc.node(child_id) else {
            return Err(Refusal::Nothing);
        };
        if is_fixed(doc, child) {
            return Err(Refusal::FixedParent {
                name: Arc::clone(&child.name),
            });
        }
        let after = if unchanged {
            child.local
        } else {
            let after = to_single(&(to_double(&node.local) * to_double(&child.local)));
            if !after.is_finite() || gizmo::decompose(&after).is_none() {
                return Err(Refusal::NotSeparable {
                    name: Arc::clone(&child.name),
                });
            }
            if !keeps_place(&outer_world, &after, &child.world) {
                return Err(Refusal::TooFar {
                    name: Arc::clone(&child.name),
                });
            }
            after
        };
        moved.push(Moved {
            key: child.key,
            from_at: child_id.0,
            from_parent: Some(node.key),
            before: child.local,
            after,
        });
    }
    // まとめ役が最上位で、骨が別々の子の中にあると、ばらした後は共通の根が無くなる。
    skins_kept(doc, &children, node.parent, false)?;
    Ok(moved)
}

/// まとめ役を置く場所。返すのは「根の全部に共通する一番近い祖先（無ければ `None`＝最上位）」と、
/// 「その子のうち、最初の根を含む枝」。まとめ役は、この枝の直前に入れる。根がみな同じ親を
/// 持つときは、その親と、最初の根になる。`roots` は番号の昇順。
pub fn group_place(doc: &Document, roots: &[NodeId]) -> Option<(Option<NodeId>, NodeId)> {
    let first = *roots.first()?;
    let last = *roots.last()?;
    doc.node(first)?;
    doc.node(last)?;
    let mut branch = first;
    let mut ancestor = doc.parent(first);
    while let Some(id) = ancestor {
        if doc.subtree(id).contains(&last.0) {
            break;
        }
        branch = id;
        ancestor = doc.parent(id);
    }
    Some((ancestor, branch))
}

/// 直接の子（番号の昇順）。
pub fn children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    let range = doc.subtree(parent);
    let mut out = Vec::new();
    let mut at = range.start + 1;
    while at < range.end {
        out.push(NodeId(at));
        at = doc.subtree_end(NodeId(at));
    }
    out
}

fn to_double(m: &Affine3A) -> DAffine3 {
    DAffine3 {
        matrix3: DMat3::from_cols(
            m.matrix3.x_axis.as_dvec3(),
            m.matrix3.y_axis.as_dvec3(),
            m.matrix3.z_axis.as_dvec3(),
        ),
        translation: m.translation.as_dvec3(),
    }
}

fn to_single(m: &DAffine3) -> Affine3A {
    Affine3A::from_mat3_translation(m.matrix3.as_mat3(), m.translation.as_vec3())
}

/// 単精度に丸めた `local` を親の `world` に掛け直すと、今の `world` に戻るか（要件4.8 の
/// 相対 1e-5）。書き出した GLB を開き直すと、位置はこの掛け直しで決まる。丸めた値だけを見ると、
/// 遠い親の下へ移した部品が、開き直したときにずれる。物差しは、位置の大きさと部品の軸の長さの
/// 大きい方（原点の近くの部品を、位置の桁だけで甘く見ない）。
fn keeps_place(parent_world: &Affine3A, local: &Affine3A, world: &Affine3A) -> bool {
    const TOLERANCE: f64 = 1.0e-5;
    let rebuilt = to_double(parent_world) * to_double(local);
    let want = to_double(world);
    let axes = [
        want.matrix3.x_axis,
        want.matrix3.y_axis,
        want.matrix3.z_axis,
    ];
    let size = axes.iter().map(|axis| axis.length()).fold(0.0, f64::max);
    let place = TOLERANCE * want.translation.length().max(size);
    let rebuilt_axes = [
        rebuilt.matrix3.x_axis,
        rebuilt.matrix3.y_axis,
        rebuilt.matrix3.z_axis,
    ];
    (rebuilt.translation - want.translation).length() <= place
        && axes
            .iter()
            .zip(rebuilt_axes)
            .all(|(axis, got)| (got - *axis).length() <= TOLERANCE * size)
}

/// 逆行列。行列式が 0（大きさ 0）か、逆行列が有限でなければ `None`。小さいだけの倍率は断らない
/// （移した後に位置を保てるかは、`keeps_place` が別に確かめる）。
fn invert(world: &Affine3A) -> Option<DAffine3> {
    let double = to_double(world);
    let det = double.matrix3.determinant();
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    let inverse = double.inverse();
    inverse.is_finite().then_some(inverse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Aabb;
    use crate::scene::{Draw, Model, ModelStats, Node, PrimId, Primitive, SourceFacts};
    use crate::texture::Textures;
    use glam::{Quat, Vec3};

    fn trs(t: [f32; 3], angle_z_deg: f32, s: [f32; 3]) -> Affine3A {
        Affine3A::from_scale_rotation_translation(
            Vec3::from(s),
            Quat::from_rotation_z(angle_z_deg.to_radians()),
            Vec3::from(t),
        )
    }

    /// 親の番号と `local` の並びから文書を作る（行きがけ順で渡す）。形状を持つのは `shaped`。
    fn doc_of(
        parts: &[(&str, Option<u32>, Affine3A)],
        shaped: &[u32],
        source: SourceFacts,
    ) -> Document {
        let mut nodes: Vec<Node> = Vec::new();
        let mut draws = Vec::new();
        for (index, (name, parent, local)) in parts.iter().enumerate() {
            let world = parent.map_or(*local, |p| nodes[p as usize].world * *local);
            let depth = parent.map_or(0, |p| nodes[p as usize].depth + 1);
            let start = draws.len() as u32;
            if shaped.contains(&(index as u32)) {
                draws.push(Draw {
                    prim: PrimId(0),
                    base_color: [0.5, 0.5, 0.5, 1.0],
                    tex: None,
                });
            }
            nodes.push(Node {
                name: (*name).to_owned(),
                gltf_index: index as u32,
                parent: parent.map(NodeId),
                subtree_end: index as u32 + 1,
                depth,
                local: *local,
                world,
                draws: start..draws.len() as u32,
                world_aabb: Aabb::empty(),
            });
        }
        // 部分木の終わりを、後ろから親へ伝える。
        for index in (0..nodes.len()).rev() {
            if let Some(parent) = nodes[index].parent {
                let end = nodes[index].subtree_end;
                let slot = &mut nodes[parent.0 as usize].subtree_end;
                *slot = (*slot).max(end);
            }
        }
        Document::new(Arc::new(Model {
            textures: Textures::default(),
            nodes,
            draws,
            primitives: vec![Primitive {
                vertices: Vec::new(),
                indices: Vec::new(),
                local_aabb: Aabb::empty(),
                has_normals: true,
            }],
            bounds: Aabb::empty(),
            stats: ModelStats::default(),
            warnings: Vec::new(),
            source,
        }))
    }

    /// 0 台（回して等倍に拡大）├1 脚（ずらして回す）│ └2 先 ├3 まとめ（単位行列）│ └4 中
    /// 5 棚（軸ごとに違う倍率）└6 札　7 つぶれ（大きさ 0）　8 斜め（回してある）
    fn sample(fixed: &[u32]) -> Document {
        sample_with(SourceFacts {
            fixed_parents: fixed.to_vec(),
            moving_nodes: fixed.to_vec(),
            ..SourceFacts::default()
        })
    }

    /// モーフの重みだけが動く部品（親は替えられないが、自分の変形は変わらない）の中と外を
    /// またぐ付け替えは、動きを変えないので通す。
    #[test]
    fn a_part_whose_only_motion_is_morph_weights_passes_no_motion_on() {
        let doc = sample_with(SourceFacts {
            fixed_parents: vec![1],
            ..SourceFacts::default()
        });
        assert!(matches!(
            into_parent(&doc, &[NodeId(1)], None),
            Err(Refusal::FixedParent { .. })
        ));
        assert!(into_parent(&doc, &[NodeId(2)], None).is_ok());
        assert!(into_parent(&doc, &[NodeId(8)], Some(NodeId(1))).is_ok());
    }

    /// 骨を含む枝を移して、1つのスキンの骨が共通の根を持たなくなる・骨組みの根の外へ出るなら
    /// 断る。骨が同じ根の下に残る移し方と、根ごとの移動は通す。
    #[test]
    fn joints_of_one_skin_keep_a_common_root() {
        use crate::scene::SkinJoints;
        let name = |text: &str| -> Arc<str> { Arc::from(text) };
        // 骨は「先」（脚の下）と「中」（まとめの下）。共通の根は「台」。
        let doc = sample_with(SourceFacts {
            fixed_parents: vec![2, 4],
            moving_nodes: vec![2, 4],
            skins: vec![SkinJoints {
                joints: vec![2, 4],
                skeleton: None,
            }],
            ..SourceFacts::default()
        });
        let split = Err(Refusal::SplitsSkin { name: name("脚") });
        assert_eq!(into_parent(&doc, &[NodeId(1)], None), split);
        assert_eq!(into_parent(&doc, &[NodeId(1)], Some(NodeId(8))), split);
        // 2本とも最上位へ出すと、別々の根になる（名前は、当たった枝のどちらか）。
        assert!(matches!(
            into_parent(&doc, &[NodeId(1), NodeId(3)], None),
            Err(Refusal::SplitsSkin { .. })
        ));
        assert!(matches!(
            out_of_group(&doc, NodeId(0)),
            Err(Refusal::SplitsSkin { .. })
        ));
        // 「まとめる」は、骨のある2本と別の根を、最上位に作る1つのまとめ役へ入れる。骨は
        // まとめ役の下にそろうので通す（直す前は、2本が別々の最上位になると数えて断った）。
        let together = [NodeId(1), NodeId(3), NodeId(8)];
        assert!(matches!(
            into_parent(&doc, &together, None),
            Err(Refusal::SplitsSkin { .. })
        ));
        assert!(into_new_group(&doc, &together, None).is_ok());
        // 骨のある枝の片方だけを最上位のまとめ役へ入れると、骨が分かれるので断る。
        assert_eq!(into_new_group(&doc, &[NodeId(1), NodeId(8)], None), split);
        assert!(into_parent(&doc, &[NodeId(1)], Some(NodeId(3))).is_ok());
        assert!(into_parent(&doc, &[NodeId(1), NodeId(3)], Some(NodeId(8))).is_ok());
        assert!(into_parent(&doc, &[NodeId(0)], Some(NodeId(8))).is_ok());
        assert!(into_parent(&doc, &[NodeId(8)], Some(NodeId(0))).is_ok());
        // 骨組みの根（台）が決まっているスキン。骨を含む枝は、その下から出せない。
        let doc = sample_with(SourceFacts {
            fixed_parents: vec![0, 2],
            skins: vec![SkinJoints {
                joints: vec![2],
                skeleton: Some(0),
            }],
            ..SourceFacts::default()
        });
        assert_eq!(
            into_parent(&doc, &[NodeId(1)], None),
            Err(Refusal::LeavesSkeleton { name: name("脚") })
        );
        assert!(into_parent(&doc, &[NodeId(1)], Some(NodeId(3))).is_ok());
        // もともと共通の根が無いスキン（先と札）は、ここでは止めない。
        let doc = sample_with(SourceFacts {
            fixed_parents: vec![2, 6],
            skins: vec![SkinJoints {
                joints: vec![2, 6],
                skeleton: None,
            }],
            ..SourceFacts::default()
        });
        assert!(into_parent(&doc, &[NodeId(1)], None).is_ok());
    }

    /// ほかのシーンも使う部品の写しは、新しいノードとして書き出す。写しの中の削除や付け替えは
    /// ほかのシーンに届かないので断らない。元の部品の中は、今までどおり断る。
    #[test]
    fn copies_of_a_shared_part_are_not_shared() {
        let mut doc = sample_with(SourceFacts {
            other_scene_nodes: vec![0, 1, 2, 3, 4],
            ..SourceFacts::default()
        });
        let removal = |doc: &Document, id: NodeId| {
            let key = doc.key(id).unwrap();
            let mut probe = doc.clone();
            let removed = probe.remove_subtree(key).unwrap();
            let edit = Edit::Remove {
                at: removed.place,
                piece: removed.piece,
            };
            shared_parent_touched(doc, &[edit])
        };
        assert_eq!(removal(&doc, NodeId(2)).as_deref(), Some("脚"));
        let key = doc.key(NodeId(0)).unwrap();
        let (place, piece) = doc.duplicate_subtree(key).unwrap();
        let copy_key = piece.root_key().unwrap();
        doc.insert_subtree(place, piece).unwrap();
        let copy = doc.id_of(copy_key).unwrap();
        // 写しの「脚」の下の「先」。
        let tip = NodeId(copy.0 + 2);
        assert_eq!(&*doc.node(tip).unwrap().name, "先");
        assert_eq!(removal(&doc, tip), None);
    }

    fn sample_with(source: SourceFacts) -> Document {
        doc_of(
            &[
                ("台", None, trs([1.0, 2.0, 3.0], 30.0, [2.0, 2.0, 2.0])),
                ("脚", Some(0), trs([0.5, 0.0, -1.0], 45.0, [1.0, 1.0, 1.0])),
                ("先", Some(1), trs([0.0, 0.25, 0.0], 0.0, [0.5, 0.5, 0.5])),
                ("まとめ", Some(0), Affine3A::IDENTITY),
                ("中", Some(3), trs([-0.0, 1.0, 0.0], 10.0, [1.0, 1.0, 1.0])),
                ("棚", None, trs([4.0, 0.0, 0.0], 0.0, [1.0, 3.0, 1.0])),
                ("札", Some(5), trs([0.0, 1.0, 0.0], 0.0, [1.0, 1.0, 1.0])),
                ("つぶれ", None, trs([0.0, 0.0, 0.0], 0.0, [1.0, 0.0, 1.0])),
                ("斜め", None, trs([9.0, 0.0, 0.0], 30.0, [1.0, 1.0, 1.0])),
            ],
            &[1, 2, 4, 5, 6, 8],
            source,
        )
    }

    /// カメラや線だけのメッシュを持つノードは、描く形が無くても空のまとめ役ではない。ばらすと
    /// そのノードがシーンから外れ、データに届かなくなる。
    #[test]
    fn nodes_that_carry_data_are_not_ungrouped() {
        let doc = sample_with(SourceFacts {
            payload_nodes: vec![3],
            ..SourceFacts::default()
        });
        assert_eq!(
            out_of_group(&doc, NodeId(3)),
            Err(Refusal::HasData {
                name: Arc::from("まとめ")
            })
        );
        assert!(
            Refusal::HasData {
                name: Arc::from("まとめ")
            }
            .message_ja()
            .contains("「まとめ」は、カメラや線などのデータを持つ部品なので、ばらせません")
        );
        // データを持たないまとめ役は、今までどおりばらせる。
        assert!(out_of_group(&sample(&[]), NodeId(3)).is_ok());
    }

    fn close(a: &Affine3A, b: &Affine3A) -> bool {
        let scale = b
            .to_cols_array()
            .iter()
            .fold(0.0f32, |acc, v| acc.max(v.abs()));
        a.to_cols_array()
            .iter()
            .zip(b.to_cols_array())
            .all(|(x, y)| (x - y).abs() <= 1.0e-6 * scale)
    }

    fn bits(m: &Affine3A) -> [u32; 12] {
        m.to_cols_array().map(f32::to_bits)
    }

    #[test]
    fn same_parent_matrix_keeps_local_bit_for_bit() {
        let doc = sample(&[]);
        // 同じ親へ（並びの末尾へ動くだけ）。
        let moved = into_parent(&doc, &[NodeId(1)], Some(NodeId(0))).unwrap();
        assert_eq!(bits(&moved[0].after), bits(&moved[0].before));
        // 単位行列のまとめ役の下から、その親の下へ。`−0` を含む行列も1ビットも変わらない。
        let moved = into_parent(&doc, &[NodeId(4)], Some(NodeId(0))).unwrap();
        assert_eq!(
            bits(&moved[0].after),
            bits(&doc.node(NodeId(4)).unwrap().local)
        );
        assert_eq!(moved[0].from_at, 4);
        assert_eq!(moved[0].from_parent, doc.key(NodeId(3)));
        // 逆向き（単位行列のまとめ役の下へ）も同じ。
        let moved = into_parent(&doc, &[NodeId(1)], Some(NodeId(3))).unwrap();
        assert_eq!(bits(&moved[0].after), bits(&moved[0].before));
        // ばらすときも、まとめ役が単位行列なら変わらない。
        let moved = out_of_group(&doc, NodeId(3)).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!(bits(&moved[0].after), bits(&moved[0].before));
        assert_eq!(moved[0].from_parent, doc.key(NodeId(3)));
    }

    #[test]
    fn world_is_kept_within_1e_6() {
        let doc = sample(&[]);
        // 最上位へ出す: local が今の world になる。
        let moved = into_parent(&doc, &[NodeId(1), NodeId(3)], None).unwrap();
        for (m, id) in moved.iter().zip([1u32, 3]) {
            let world = doc.node(NodeId(id)).unwrap().world;
            assert!(close(&m.after, &world), "{id}");
            assert_eq!(m.key, doc.key(NodeId(id)).unwrap());
        }
        // 別の親の下へ: 新しい親の world × 新しい local が、今の world と合う。
        for (root, parent) in [(8u32, 0u32), (8, 1), (6, 0), (2, 0), (4, 1)] {
            let moved = into_parent(&doc, &[NodeId(root)], Some(NodeId(parent))).unwrap();
            let parent_world = doc.node(NodeId(parent)).unwrap().world;
            let world = doc.node(NodeId(root)).unwrap().world;
            assert!(
                close(&(parent_world * moved[0].after), &world),
                "{root} → {parent}"
            );
            assert!(gizmo::decompose(&moved[0].after).is_some());
        }
        // ばらす: まとめ役の local × 子の local。最上位の「台」をばらすと、子の world になる。
        let moved = out_of_group(&doc, NodeId(0)).unwrap();
        assert_eq!(moved.len(), 2);
        for (m, id) in moved.iter().zip([1u32, 3]) {
            assert!(
                close(&m.after, &doc.node(NodeId(id)).unwrap().world),
                "{id}"
            );
            assert_eq!(m.from_at, id);
        }
    }

    #[test]
    fn refusals_name_a_part_and_cover_every_condition() {
        let doc = sample(&[]);
        let name = |text: &str| -> Arc<str> { Arc::from(text) };
        // 自分と、自分の子孫。
        for to in [0u32, 1, 2, 4] {
            assert_eq!(
                into_parent(&doc, &[NodeId(0)], Some(NodeId(to))),
                Err(Refusal::IntoItself { name: name("台") }),
                "{to}"
            );
        }
        // 軸ごとに倍率の違う親の下へ、回した部品を移すと、傾いた行列になる。
        assert_eq!(
            into_parent(&doc, &[NodeId(8)], Some(NodeId(5))),
            Err(Refusal::NotSeparable {
                name: name("斜め")
            })
        );
        // 回していない部品なら、同じ親の下へ移せる。
        assert!(into_parent(&doc, &[NodeId(6)], None).is_ok());
        // 大きさ 0 の親。
        assert_eq!(
            into_parent(&doc, &[NodeId(8)], Some(NodeId(7))),
            Err(Refusal::ZeroScaleParent {
                name: name("つぶれ")
            })
        );
        // 1つでも当たれば、全部をやめる。
        assert_eq!(
            into_parent(&doc, &[NodeId(6), NodeId(8)], Some(NodeId(5))),
            Err(Refusal::NotSeparable {
                name: name("斜め")
            })
        );
        assert_eq!(into_parent(&doc, &[], None), Err(Refusal::Nothing));
        assert_eq!(
            into_parent(&doc, &[NodeId(99)], None),
            Err(Refusal::Nothing)
        );
        // ばらす: 形を持つ部品と、子が無い部品。
        assert_eq!(
            out_of_group(&doc, NodeId(5)),
            Err(Refusal::HasShape { name: name("棚") })
        );
        assert_eq!(
            out_of_group(&doc, NodeId(7)),
            Err(Refusal::NoChildren {
                name: name("つぶれ")
            })
        );
        // どの理由も、部品の名前を入れた文になる。
        for refusal in [
            Refusal::IntoItself { name: name("台") },
            Refusal::NotSeparable { name: name("台") },
            Refusal::ZeroScaleParent { name: name("台") },
            Refusal::FixedParent { name: name("台") },
            Refusal::HasShape { name: name("台") },
            Refusal::NoChildren { name: name("台") },
        ] {
            assert!(refusal.message_ja().contains("「台」"), "{refusal:?}");
        }
    }

    #[test]
    fn a_very_small_parent_is_not_taken_for_zero_size() {
        // 一様に 1e-11 倍の親。行列式は 1e-33 だが、逆行列は有限で、位置も保てる。
        let small = Affine3A::from_scale(Vec3::splat(1.0e-11));
        let doc = doc_of(
            &[
                ("小さな親", None, small),
                ("部品", None, Affine3A::IDENTITY),
            ],
            &[1],
            SourceFacts::default(),
        );
        let moved = into_parent(&doc, &[NodeId(1)], Some(NodeId(0))).expect("移せる");
        let scale = moved[0].after.matrix3.x_axis.x;
        assert!((scale / 1.0e11 - 1.0).abs() < 1.0e-5, "{scale}");
        // 大きさ 0 の親は、今までどおり断る。
        let zero = Affine3A::from_scale(Vec3::new(1.0, 0.0, 1.0));
        let doc = doc_of(
            &[
                ("つぶれた親", None, zero),
                ("部品", None, Affine3A::IDENTITY),
            ],
            &[1],
            SourceFacts::default(),
        );
        assert!(into_parent(&doc, &[NodeId(1)], Some(NodeId(0))).is_err());
    }

    #[test]
    fn moves_that_cannot_hold_the_place_are_refused() {
        // 1億 m 離れた親。その下の座標は 8 m 刻みでしか持てない。
        let far = Affine3A::from_translation(Vec3::new(1.0e8, 0.0, 0.0));
        let near = Affine3A::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let doc = doc_of(
            &[
                ("遠い親", None, far),
                ("手前", None, near),
                ("原点", None, Affine3A::IDENTITY),
            ],
            &[1, 2],
            SourceFacts::default(),
        );
        // X = 1 の部品を移すと、新しい `local` は −100,000,000 に丸まり、開き直すと 1 m ずれる。
        assert_eq!(
            into_parent(&doc, &[NodeId(1)], Some(NodeId(0))),
            Err(Refusal::TooFar {
                name: Arc::from("手前")
            })
        );
        // 原点の部品は、丸めても同じ場所に戻るので移せる。
        let moved = into_parent(&doc, &[NodeId(2)], Some(NodeId(0))).unwrap();
        assert_eq!(moved[0].after.translation.x, -1.0e8);
        // 1つでも当たれば、全部をやめる。
        assert!(into_parent(&doc, &[NodeId(1), NodeId(2)], Some(NodeId(0))).is_err());
        let text = Refusal::TooFar {
            name: Arc::from("手前"),
        }
        .message_ja();
        assert!(text.contains("「手前」") && text.contains("ずれ"), "{text}");

        // ばらす: 遠いまとめ役の中の部品を外へ出すときも同じ。
        let group = Affine3A::from_translation(Vec3::new(-1.0e8, 0.0, 0.0));
        let child = Affine3A::from_translation(Vec3::new(1.0e8, 0.25, 0.0));
        let doc = doc_of(
            &[
                ("親", None, far),
                ("まとめ", Some(0), group),
                ("中", Some(1), child),
            ],
            &[2],
            SourceFacts::default(),
        );
        // 今のワールドは (1e8 + (−1e8 + 1e8), 0.25, 0) で、まとめ役を外した `local` は (0, 0.25, 0)。
        assert!(out_of_group(&doc, NodeId(1)).is_ok());
        let child = Affine3A::from_translation(Vec3::new(1.0e8 + 8.0, 0.25, 0.0));
        let group = Affine3A::from_scale(Vec3::splat(1.000_000_1));
        let doc = doc_of(
            &[("まとめ", None, group), ("中", Some(0), child)],
            &[1],
            SourceFacts::default(),
        );
        assert!(
            out_of_group(&doc, NodeId(0)).is_ok(),
            "相対 1e-5 より小さいずれは通す"
        );
    }

    #[test]
    fn fixed_parents_refuse_but_their_descendants_move() {
        // ファイルの番号 1（脚）と 4（中）は、親を替えられない。
        let mut doc = sample(&[1, 4]);
        let name = |text: &str| -> Arc<str> { Arc::from(text) };
        assert_eq!(
            into_parent(&doc, &[NodeId(1)], None),
            Err(Refusal::FixedParent { name: name("脚") })
        );
        // 子孫は、同じ「動く祖先」の下でなら移せる。外へ出すと、継いでいた動きが無くなる。
        assert_eq!(
            into_parent(&doc, &[NodeId(2)], None),
            Err(Refusal::InheritedMotion { name: name("先") })
        );
        assert_eq!(
            into_parent(&doc, &[NodeId(2)], Some(NodeId(0))),
            Err(Refusal::InheritedMotion { name: name("先") })
        );
        // 外から中へ入れると、動きを新しく継ぐ。これも断る（動く部品の子孫の中へも）。
        assert_eq!(
            into_parent(&doc, &[NodeId(8)], Some(NodeId(1))),
            Err(Refusal::InheritedMotion {
                name: name("斜め")
            })
        );
        assert_eq!(
            into_parent(&doc, &[NodeId(8)], Some(NodeId(2))),
            Err(Refusal::InheritedMotion {
                name: name("斜め")
            })
        );
        // 動く部品を含まない所どうしは、今までどおり移せる。
        assert!(into_parent(&doc, &[NodeId(6)], None).is_ok());
        // 祖先を移すのもよい（替えられない部品の親は変わらない）。
        assert!(into_parent(&doc, &[NodeId(0)], Some(NodeId(8))).is_ok());
        // ばらすと子の親が替わるので、子が替えられないなら断る。
        assert_eq!(
            out_of_group(&doc, NodeId(3)),
            Err(Refusal::FixedParent { name: name("中") })
        );
        // 複製は、元の部品の番号を引き継いで調べる。
        let key = doc.key(NodeId(1)).unwrap();
        let (place, piece) = doc.duplicate_subtree(key).unwrap();
        let copy_key = piece.root_key().unwrap();
        doc.insert_subtree(place, piece).unwrap();
        let copy = doc.id_of(copy_key).unwrap();
        assert!(is_fixed(&doc, doc.node(copy).unwrap()));
        assert!(matches!(
            into_parent(&doc, &[copy], None),
            Err(Refusal::FixedParent { .. })
        ));
        assert!(!is_fixed(&doc, doc.node(NodeId(0)).unwrap()));
    }

    #[test]
    fn group_goes_under_the_nearest_common_ancestor_before_the_first_branch() {
        let doc = sample(&[]);
        let place = |roots: &[u32]| {
            let roots: Vec<NodeId> = roots.iter().copied().map(NodeId).collect();
            group_place(&doc, &roots).map(|(a, b)| (a.map(|id| id.0), b.0))
        };
        // 同じ親を持つ根: その親の下の、最初の根の位置。
        assert_eq!(place(&[1, 3]), Some((Some(0), 1)));
        // 1個だけ: その親の下。
        assert_eq!(place(&[2]), Some((Some(1), 2)));
        // 親の違う根: 共通の祖先の子のうち、最初の根を含む枝の直前。
        assert_eq!(place(&[2, 4]), Some((Some(0), 1)));
        // 共通の祖先が無い: 最上位の、最初の根を含む枝の直前。
        assert_eq!(place(&[2, 6]), Some((None, 0)));
        assert_eq!(place(&[5, 8]), Some((None, 5)));
        assert_eq!(place(&[]), None);
        assert_eq!(children(&doc, NodeId(0)), vec![NodeId(1), NodeId(3)]);
        assert!(children(&doc, NodeId(8)).is_empty());
    }
}

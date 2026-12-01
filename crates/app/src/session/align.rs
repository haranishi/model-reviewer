//! そろえる・床に置く。移動量は `core::align` が外形から決め、ここは根ごとの `SetLocal` を
//! 並べた履歴の1回分にする。
//!
//! 外形は頂点から求める（`Document::subtree_exact_bounds`）。部品の箱を回した箱で合わせると、
//! 回した部品が床から浮く。
//!
//! 約束: 動かすのは位置だけ。`local` の回転と大きさの成分は1ビットも変えない。
//! 基準の部品（を含む根）は動かさない。どれも動かないときは、履歴に積まない。

use std::time::Instant;

use glam::Vec3;
use model_reviewer_core::align::{self, Anchor};
use model_reviewer_core::doc::Document;
use model_reviewer_core::history::{Edit, Step};
use model_reviewer_core::scene::{NodeId, SceneRead};
use model_reviewer_core::section::Axis;

use super::Session;
use crate::ui::status::grouped;

/// 床の高さ（シーンの Y）。
pub const FLOOR: f32 = 0.0;
/// 根が1つしか無いときの文。
pub const NEED_TWO: &str = "そろえるには、部品を2個以上選んでください";
/// 基準の部品に形が無いときの文。
pub const BASE_HAS_NO_SHAPE: &str = "基準の部品に形が無いため、そろえられません";
/// すでに合っているときの文。
pub const ALREADY_ALIGNED: &str = "すでにそろっています";
/// 床に置く部品に形が無いときの文。
pub const NOTHING_TO_DROP: &str = "形が無いため、床に置けません";
/// すでに床の上にあるときの文。
pub const ALREADY_ON_FLOOR: &str = "すでに床の上にあります";
/// 親の大きさが 0 で、位置を決められないときの文。
const PARENT_HAS_NO_SIZE: &str = "大きさが 0 の部品の中にあるため、動かせません";

/// 場所の呼び名（状態欄と、ボタンの説明に使う）。
pub fn anchor_name(axis: Axis, anchor: Anchor) -> &'static str {
    match (axis, anchor) {
        (_, Anchor::Center) => "中心",
        (Axis::X, Anchor::Min) => "左の端",
        (Axis::X, Anchor::Max) => "右の端",
        (Axis::Y, Anchor::Min) => "下の端",
        (Axis::Y, Anchor::Max) => "上の端",
        (Axis::Z, Anchor::Min) => "奥の端",
        (Axis::Z, Anchor::Max) => "手前の端",
    }
}

fn axis_letter(axis: Axis) -> &'static str {
    match axis {
        Axis::X => "X",
        Axis::Y => "Y",
        Axis::Z => "Z",
    }
}

/// ワールドでの移動量を、根ごとの `SetLocal` にする。位置だけを変える。動かない根は並べない。
/// 親の大きさが 0 で位置を決められない根があれば `None`（全部をやめる）。
fn edits_for(doc: &Document, roots: &[NodeId], offsets: &[Vec3]) -> Option<Vec<Edit>> {
    let mut edits = Vec::with_capacity(roots.len());
    for (&root, &offset) in roots.iter().zip(offsets) {
        if offset == Vec3::ZERO {
            continue;
        }
        let node = doc.node(root)?;
        let in_parent = match node.parent.and_then(|parent| doc.node(parent)) {
            Some(parent) => {
                // 倍精度で逆にする。小さいだけの倍率（1e-7 倍の親など）は断らない。
                let world = glam::DMat3::from_cols_array(
                    &glam::Mat3::from(parent.world.matrix3)
                        .to_cols_array()
                        .map(f64::from),
                );
                let det = world.determinant();
                if !det.is_finite() || det == 0.0 {
                    return None;
                }
                let moved = (world.inverse() * offset.as_dvec3()).as_vec3();
                if !moved.is_finite() {
                    return None;
                }
                glam::Vec3A::from(moved)
            }
            None => glam::Vec3A::from(offset),
        };
        let before = node.local;
        let mut after = before;
        after.translation += in_parent;
        if !after.is_finite() || !doc.keeps_finite(node.key, after) {
            return None;
        }
        if after != before {
            edits.push(Edit::SetLocal {
                key: node.key,
                before,
                after,
            });
        }
    }
    Some(edits)
}

/// `Command::Align`。基準の部品を含む根の外形へ、ほかの根の外形の同じ場所を合わせる。
pub(super) fn align(session: &mut Session, axis: Axis, anchor: Anchor) {
    if session.block_edit_if_locked() {
        return;
    }
    let roots = session.selection_roots();
    let started = Instant::now();
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    if roots.len() < 2 {
        session.status_text = NEED_TWO.to_owned();
        return;
    }
    // 基準は、基準の部品そのものか、それを含む根（親も選ばれているとき）。
    let base = session
        .selection
        .and_then(|id| {
            roots
                .iter()
                .copied()
                .find(|root| doc.subtree(*root).contains(&id.0))
        })
        .unwrap_or(roots[0]);
    let base_bounds = doc.subtree_exact_bounds(base);
    if base_bounds.is_empty() {
        session.status_text = BASE_HAS_NO_SHAPE.to_owned();
        return;
    }
    let others: Vec<NodeId> = roots.iter().copied().filter(|root| *root != base).collect();
    let bounds: Vec<_> = others
        .iter()
        .map(|id| doc.subtree_exact_bounds(*id))
        .collect();
    let offsets = align::align_offsets(base_bounds, &bounds, axis, anchor);
    let Some(edits) = edits_for(doc, &others, &offsets) else {
        session.status_text = PARENT_HAS_NO_SIZE.to_owned();
        return;
    };
    if edits.is_empty() {
        session.status_text = ALREADY_ALIGNED.to_owned();
        return;
    }
    let count = edits.len();
    let name = doc.name(base).to_owned();
    let primary = session.selection.and_then(|id| doc.key(id));
    let step = Step::new("そろえる", edits, primary);
    if super::edit::execute(session, step).is_none() {
        return;
    }
    session.metrics.edit_commit = Some(started.elapsed());
    session.status_text = format!(
        "部品 {} 個を、「{name}」の {} の{}にそろえました",
        grouped(count as u64),
        axis_letter(axis),
        anchor_name(axis, anchor)
    );
}

/// `Command::DropToFloor`。根それぞれの外形の下の端を、床の高さへ合わせる。
pub(super) fn drop_to_floor(session: &mut Session) {
    if session.block_edit_if_locked() {
        return;
    }
    let roots = session.selection_roots();
    let started = Instant::now();
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    if roots.is_empty() {
        session.status_text = "床に置く部品を選んでください".to_owned();
        return;
    }
    let bounds: Vec<_> = roots
        .iter()
        .map(|id| doc.subtree_exact_bounds(*id))
        .collect();
    if bounds.iter().all(|bounds| bounds.is_empty()) {
        session.status_text = NOTHING_TO_DROP.to_owned();
        return;
    }
    let offsets = align::floor_offsets(&bounds, FLOOR);
    let Some(edits) = edits_for(doc, &roots, &offsets) else {
        session.status_text = PARENT_HAS_NO_SIZE.to_owned();
        return;
    };
    if edits.is_empty() {
        session.status_text = ALREADY_ON_FLOOR.to_owned();
        return;
    }
    let count = edits.len();
    let primary = session.selection.and_then(|id| doc.key(id));
    let step = Step::new("床に置く", edits, primary);
    if super::edit::execute(session, step).is_none() {
        return;
    }
    session.metrics.edit_commit = Some(started.elapsed());
    session.status_text = format!("部品 {} 個を床に置きました", grouped(count as u64));
}

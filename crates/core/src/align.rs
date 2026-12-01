//! そろえる・床に置く。外形（ワールドの境界箱）から、部品ごとの移動量を決めるだけで、文書には
//! 触らない。
//!
//! 約束: 外形が空の部品（形状を持たない部品だけの枝）は動かさない。すでに合っている部品の
//! 移動量は、ちょうど 0 にする（丸めの分だけ動かして、履歴を増やさないため）。

use glam::Vec3;

use crate::math::Aabb;
use crate::section::Axis;

/// 外形のどこを合わせるか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// 小さい側の端。
    Min,
    /// 中心。
    Center,
    /// 大きい側の端。
    Max,
}

/// これより小さい差（外形の位置と大きさに対する比）は、合っているものとして扱う。単精度の
/// 外形は、動かして作り直すと最後の桁が動く。単精度の刻みの 4 倍にする（広く取ると、遠い所で
/// 表せる差まで「そろっている」と答える）。
const SAME: f32 = 4.0 * f32::EPSILON;

fn anchor_of(bounds: Aabb, axis: usize, anchor: Anchor) -> f32 {
    match anchor {
        Anchor::Min => bounds.min[axis],
        Anchor::Center => 0.5 * (bounds.min[axis] + bounds.max[axis]),
        Anchor::Max => bounds.max[axis],
    }
}

/// `from` を `to` へ動かす量。差が丸めの範囲なら 0。有限でなければ 0。
fn step(from: f32, to: f32, bounds: Aabb, axis: usize) -> f32 {
    let delta = to - from;
    let size = (bounds.max[axis] - bounds.min[axis]).abs();
    let scale = from.abs().max(to.abs()).max(size);
    if !delta.is_finite() || delta.abs() <= scale * SAME {
        0.0
    } else {
        delta
    }
}

/// `others` のそれぞれを、`base` の同じ場所へ合わせるための、ワールドでの移動量。動かすのは
/// `axis` の向きだけ。`base` か相手の外形が空なら、その部品の移動量は 0。
pub fn align_offsets(base: Aabb, others: &[Aabb], axis: Axis, anchor: Anchor) -> Vec<Vec3> {
    let axis = axis.index();
    others
        .iter()
        .map(|bounds| {
            let mut offset = Vec3::ZERO;
            if !base.is_empty() && !bounds.is_empty() {
                let to = anchor_of(base, axis, anchor);
                offset[axis] = step(anchor_of(*bounds, axis, anchor), to, *bounds, axis);
            }
            offset
        })
        .collect()
}

/// それぞれの外形の下の端（Y の小さい側）を、`floor` の高さへ合わせるための移動量。
pub fn floor_offsets(bounds: &[Aabb], floor: f32) -> Vec<Vec3> {
    bounds
        .iter()
        .map(|bounds| {
            let mut offset = Vec3::ZERO;
            if !bounds.is_empty() {
                offset.y = step(bounds.min.y, floor, *bounds, 1);
            }
            offset
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(min: [f32; 3], max: [f32; 3]) -> Aabb {
        Aabb {
            min: Vec3::from_array(min),
            max: Vec3::from_array(max),
        }
    }

    fn moved(bounds: Aabb, offset: Vec3) -> Aabb {
        Aabb {
            min: bounds.min + offset,
            max: bounds.max + offset,
        }
    }

    #[test]
    fn every_axis_and_anchor_meets_the_base() {
        let base = boxed([1.0, 2.0, 3.0], [5.0, 4.0, 9.0]);
        let others = [
            boxed([-3.0, -1.0, 0.0], [-2.0, 6.0, 0.5]),
            boxed([10.0, 10.0, 10.0], [14.0, 11.0, 30.0]),
        ];
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for anchor in [Anchor::Min, Anchor::Center, Anchor::Max] {
                let offsets = align_offsets(base, &others, axis, anchor);
                assert_eq!(offsets.len(), others.len());
                let i = axis.index();
                for (bounds, offset) in others.iter().zip(&offsets) {
                    // 動くのは、選んだ軸だけ。
                    for other in (0..3).filter(|other| *other != i) {
                        assert_eq!(offset[other], 0.0, "{axis:?} {anchor:?}");
                    }
                    let after = moved(*bounds, *offset);
                    let got = anchor_of(after, i, anchor);
                    let want = anchor_of(base, i, anchor);
                    assert!((got - want).abs() <= 1.0e-5, "{axis:?} {anchor:?}: {got}");
                    // 大きさは変わらない。
                    let size = (after.max - after.min) - (bounds.max - bounds.min);
                    assert!(size.abs().max_element() <= 1.0e-5);
                }
            }
        }
    }

    #[test]
    fn empty_bounds_do_not_move() {
        let base = boxed([0.0; 3], [1.0; 3]);
        let others = [Aabb::empty(), boxed([4.0; 3], [5.0; 3])];
        let offsets = align_offsets(base, &others, Axis::X, Anchor::Min);
        assert_eq!(offsets[0], Vec3::ZERO);
        assert_eq!(offsets[1], Vec3::new(-4.0, 0.0, 0.0));
        // 基準が空なら、どれも動かさない。
        let none = align_offsets(Aabb::empty(), &others, Axis::X, Anchor::Min);
        assert!(none.iter().all(|offset| *offset == Vec3::ZERO));
        assert_eq!(floor_offsets(&[Aabb::empty()], 0.0), [Vec3::ZERO]);
    }

    #[test]
    fn floor_puts_every_lower_end_on_the_floor() {
        let bounds = [
            boxed([0.0, 2.5, 0.0], [1.0, 3.0, 1.0]),
            boxed([3.0, -4.0, 3.0], [4.0, -1.0, 4.0]),
            boxed([6.0, 0.0, 6.0], [7.0, 1.0, 7.0]),
        ];
        let offsets = floor_offsets(&bounds, 0.0);
        assert_eq!(offsets[0], Vec3::new(0.0, -2.5, 0.0));
        assert_eq!(offsets[1], Vec3::new(0.0, 4.0, 0.0));
        assert_eq!(offsets[2], Vec3::ZERO);
        for (bounds, offset) in bounds.iter().zip(&offsets) {
            assert_eq!(moved(*bounds, *offset).min.y, 0.0);
        }
    }

    #[test]
    fn a_part_that_already_meets_the_base_gets_exactly_zero() {
        let base = boxed([100.0, 0.0, 0.0], [101.0, 1.0, 1.0]);
        // 丸めの分だけずれた外形（動かして作り直した後に起こる）。
        let near = boxed([100.00001, 0.0, 0.0], [103.0, 1.0, 1.0]);
        let offsets = align_offsets(base, &[near], Axis::X, Anchor::Min);
        assert_eq!(offsets, [Vec3::ZERO]);
        // 遠い所でも、単精度で表せる差は動かす（前は、X = 1,000,000 で 1 m の差を同じと見た）。
        let far_base = boxed([1.0e6, 0.0, 0.0], [1.0e6 + 2.0, 1.0, 1.0]);
        let far = boxed([1.0e6 + 1.0, 0.0, 0.0], [1.0e6 + 3.0, 1.0, 1.0]);
        let offsets = align_offsets(far_base, &[far], Axis::X, Anchor::Min);
        assert_eq!(offsets, [Vec3::new(-1.0, 0.0, 0.0)]);
        // 0 の近くでは、外形の大きさを物差しにする。
        let low = boxed([0.0, 1.0e-7, 0.0], [1.0, 1.0, 1.0]);
        assert_eq!(floor_offsets(&[low], 0.0), [Vec3::ZERO]);
        // 小さなモデルでも、目に見える差は動かす。
        let tiny = boxed([0.0, 0.001, 0.0], [0.002, 0.003, 0.002]);
        assert_eq!(floor_offsets(&[tiny], 0.0), [Vec3::new(0.0, -0.001, 0.0)]);
    }
}

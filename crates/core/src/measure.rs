//! 2点の距離と、3点の角度・円。点は `(NodeKey, 部品の中の座標)` で持つので、部品を動かすと値が
//! 変わり、部品を削除すると計測が消える。値が出た次の点は新しい計測の1点目になる。保存せず、
//! 履歴にも入れない。
//!
//! 文書の読み方は「鍵 → いまのワールド行列」の1つだけなので、計算はその関数を受け取る形でも
//! 置いてある（`*_with`）。文書以外の表（試験の表など）でも同じ計算が使える。
//!
//! 角度と円は、ワールドの点を倍精度に直して計算する。同じ場所と一直線は、32ビットの座標で
//! 潰れた形を外すための線（3点の広がりの 1e-6 倍）で判定し、値を出さずに理由を返す。

use glam::{Affine3A, DVec3, Vec3};

use crate::doc::{Document, NodeKey};
use crate::scene::SceneRead;
use crate::snap::SnapKind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasurePoint {
    pub node: NodeKey,
    pub local: Vec3,
}

/// 計測の種類。角度は2点目を頂点にした角、円は3点を通る円。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeasureMode {
    #[default]
    Distance,
    Angle,
    Circle,
}

impl MeasureMode {
    /// 値が出るまでに置く点の数。
    pub fn points_needed(self) -> usize {
        match self {
            Self::Distance => 2,
            Self::Angle | Self::Circle => 3,
        }
    }
}

/// 3点から値が決まらない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureError {
    SamePlace,
    Collinear,
}

impl MeasureError {
    pub fn message(self) -> &'static str {
        match self {
            Self::SamePlace => "同じ場所が2回選ばれています",
            Self::Collinear => "3点が一直線に並んでいます",
        }
    }
}

/// 3点を通る円。`normal` は円の面の向き（長さ1）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub center: Vec3,
    pub diameter: f32,
    pub normal: Vec3,
}

impl Circle {
    /// 円周の上の点（`segments` 個。線分でつなぐと輪になる）。
    pub fn ring(&self, segments: usize) -> Vec<Vec3> {
        let u = self.normal.any_orthonormal_vector();
        let v = self.normal.cross(u);
        let radius = self.diameter * 0.5;
        (0..segments)
            .map(|i| {
                let t = std::f32::consts::TAU * i as f32 / segments.max(1) as f32;
                self.center + (u * t.cos() + v * t.sin()) * radius
            })
            .collect()
    }
}

/// 一直線のしきい値（2辺の向きが作る角の正弦）。
const DEGENERATE: f64 = 1.0e-6;

/// 同じ場所のしきい値。座標の大きさに対する、単精度の刻みの数倍。
const SAME_POINT: f64 = 4.0 * f32::EPSILON as f64;

/// 2点が、単精度で区別できないほど近いか。成分ごとに、その成分の大きさに対する刻みで比べる。
/// 一番大きい成分の刻みで全部を比べると、遠くにある部品の上の、小さい成分だけが違う2点
/// （x が 1,000,000 で z が 0 と 0.001 など。単精度で別の点）を同じ場所と見てしまう。
fn same_point(p: DVec3, q: DVec3) -> bool {
    (0..3).all(|axis| (p[axis] - q[axis]).abs() <= SAME_POINT * p[axis].abs().max(q[axis].abs()))
}

/// 3点が値を決められる並びかを確かめ、(a − b, c − b) を倍精度で返す。
/// 辺の長さの比では判定しない（1 mm と 2 km の辺が作る直角も、値が決まる）。
fn checked_arms(a: Vec3, b: Vec3, c: Vec3) -> Result<(DVec3, DVec3), MeasureError> {
    let (a, b, c) = (a.as_dvec3(), b.as_dvec3(), c.as_dvec3());
    let (ab, cb) = (a - b, c - b);
    // 有限でない入力は、値が決まらないものとして同じ場所に寄せる。
    let finite = a.is_finite() && b.is_finite() && c.is_finite();
    if !finite || same_point(a, b) || same_point(c, b) || same_point(a, c) {
        return Err(MeasureError::SamePlace);
    }
    let sine = ab.normalize().cross(cb.normalize()).length();
    if !sine.is_finite() || sine <= DEGENERATE {
        return Err(MeasureError::Collinear);
    }
    Ok((ab, cb))
}

/// `vertex` を頂点にした角度（度。0 より大きく 180 より小さい）。
pub fn angle_deg(a: Vec3, vertex: Vec3, c: Vec3) -> Result<f32, MeasureError> {
    let (u, v) = checked_arms(a, vertex, c)?;
    Ok(u.cross(v).length().atan2(u.dot(v)).to_degrees() as f32)
}

/// 3点を通る円。点を渡す順（クリックの順）が違っても、同じ3点なら結果は1ビットも変わらない。
///
/// 3点を座標の順に並べ直し、一番長い辺の向かいの点（一番大きい角）を頂点にして計算する。
/// 渡された2番目の点を頂点にすると、細長い三角形で、順によって「一直線」と断ったり通したり
/// する。向きも順で裏返るので、法線は、一番大きい成分が正になる向きにそろえる。
pub fn circle_through(a: Vec3, b: Vec3, c: Vec3) -> Result<Circle, MeasureError> {
    let mut points = [a, b, c];
    points.sort_by(|p, q| {
        p.x.total_cmp(&q.x)
            .then(p.y.total_cmp(&q.y))
            .then(p.z.total_cmp(&q.z))
    });
    let side = |p: Vec3, q: Vec3| (p.as_dvec3() - q.as_dvec3()).length_squared();
    let [p0, p1, p2] = points;
    let (far0, far1, far2) = (side(p1, p2), side(p0, p2), side(p0, p1));
    let (a, b, c) = if far0 >= far1 && far0 >= far2 {
        (p1, p0, p2)
    } else if far1 >= far2 {
        (p0, p1, p2)
    } else {
        (p0, p2, p1)
    };
    let (u, v) = checked_arms(a, b, c)?;
    // b を原点にした外心: ((|u|² v − |v|² u) × (u × v)) / (2 |u × v|²)。
    let n = u.cross(v);
    let offset =
        (v * u.length_squared() - u * v.length_squared()).cross(n) / (2.0 * n.length_squared());
    let center = b.as_dvec3() + offset;
    let normal = n.normalize();
    let lead = normal.abs().max_position();
    let circle = Circle {
        center: center.as_vec3(),
        diameter: (offset.length() * 2.0) as f32,
        normal: if normal[lead] < 0.0 { -normal } else { normal }.as_vec3(),
    };
    if circle.center.is_finite() && circle.diameter.is_finite() && circle.normal.is_finite() {
        Ok(circle)
    } else {
        Err(MeasureError::Collinear)
    }
}

/// 角度の弧の上の点（`vertex` から `radius` の所を、a の向きから c の向きへ。`segments + 1` 個）。
/// 角が決まらなければ空。
pub fn angle_arc(a: Vec3, vertex: Vec3, c: Vec3, radius: f32, segments: usize) -> Vec<Vec3> {
    let Ok(angle) = angle_deg(a, vertex, c) else {
        return Vec::new();
    };
    let u = (a - vertex).normalize();
    let axis = u.cross(c - vertex).normalize();
    let w = axis.cross(u);
    let angle = angle.to_radians();
    (0..=segments)
        .map(|i| {
            let t = angle * i as f32 / segments.max(1) as f32;
            vertex + (u * t.cos() + w * t.sin()) * radius
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measurement {
    pub first: Option<MeasurePoint>,
    pub second: Option<MeasurePoint>,
    /// 1点目と2点目が何に吸着したか。点が無い側は `Face`。
    pub kinds: [SnapKind; 2],
    pub mode: MeasureMode,
    /// 角度と円の3点目と、何に吸着したか。距離では使わない。
    pub third: Option<(MeasurePoint, SnapKind)>,
}

impl Measurement {
    /// 点を足す（面に置いた点として）。`push_with(point, SnapKind::Face)` と同じ。
    pub fn push(&mut self, point: MeasurePoint) {
        self.push_with(point, SnapKind::Face);
    }

    /// 点を、何に吸着したかと一緒に足す。値が出る数だけそろっていれば（距離は2点、角度と円は
    /// 3点）、新しい計測の1点目にする。有限でない座標は受け付けない。
    pub fn push_with(&mut self, point: MeasurePoint, kind: SnapKind) {
        if !point.local.is_finite() {
            return;
        }
        match (self.first, self.second, self.third) {
            (Some(_), None, _) => {
                self.second = Some(point);
                self.kinds[1] = kind;
            }
            (Some(_), Some(_), None) if self.mode != MeasureMode::Distance => {
                self.third = Some((point, kind));
            }
            _ => {
                self.first = Some(point);
                self.second = None;
                self.third = None;
                self.kinds = [kind, SnapKind::Face];
            }
        }
    }

    /// 種類を替える。置いた点は消す。同じ種類なら何もしない。
    pub fn set_mode(&mut self, mode: MeasureMode) {
        if self.mode != mode {
            *self = Self {
                mode,
                ..Self::default()
            };
        }
    }

    /// 置いた点（置いた順）と、何に吸着したか。
    pub fn placed(&self) -> Vec<(MeasurePoint, SnapKind)> {
        let pair = [self.first, self.second].into_iter().zip(self.kinds);
        pair.filter_map(|(point, kind)| Some((point?, kind)))
            .chain(self.third)
            .collect()
    }

    /// 2点目 − 1点目（ワールド）。距離の計測で2点がそろっていなければ `None`。
    pub fn delta(&self, doc: &Document) -> Option<Vec3> {
        self.delta_with(|key| world_of(doc, key))
    }

    pub fn delta_with(&self, world: impl Fn(NodeKey) -> Option<Affine3A>) -> Option<Vec3> {
        if self.mode != MeasureMode::Distance {
            return None;
        }
        let (first, second) = (self.first?, self.second?);
        let a = world(first.node)?.transform_point3(first.local);
        let b = world(second.node)?.transform_point3(second.local);
        let delta = b - a;
        delta.is_finite().then_some(delta)
    }

    /// 角度の計測で3点がそろっていれば、2点目を頂点にした角度か、決まらない理由。
    pub fn angle(&self, doc: &Document) -> Option<Result<f32, MeasureError>> {
        self.angle_with(|key| world_of(doc, key))
    }

    pub fn angle_with(
        &self,
        world: impl Fn(NodeKey) -> Option<Affine3A>,
    ) -> Option<Result<f32, MeasureError>> {
        let [a, b, c] = self.three_with(MeasureMode::Angle, world)?;
        Some(angle_deg(a, b, c))
    }

    /// 円の計測で3点がそろっていれば、3点を通る円か、決まらない理由。
    pub fn circle(&self, doc: &Document) -> Option<Result<Circle, MeasureError>> {
        self.circle_with(|key| world_of(doc, key))
    }

    pub fn circle_with(
        &self,
        world: impl Fn(NodeKey) -> Option<Affine3A>,
    ) -> Option<Result<Circle, MeasureError>> {
        let [a, b, c] = self.three_with(MeasureMode::Circle, world)?;
        Some(circle_through(a, b, c))
    }

    fn three_with(
        &self,
        mode: MeasureMode,
        world: impl Fn(NodeKey) -> Option<Affine3A>,
    ) -> Option<[Vec3; 3]> {
        if self.mode != mode {
            return None;
        }
        let at = |point: MeasurePoint| {
            let position = world(point.node)?.transform_point3(point.local);
            position.is_finite().then_some(position)
        };
        Some([at(self.first?)?, at(self.second?)?, at(self.third?.0)?])
    }

    /// 置いた点を消す。種類はそのまま。
    pub fn clear(&mut self) {
        *self = Self {
            mode: self.mode,
            ..Self::default()
        };
    }

    /// 点のワールド座標（そろっている分だけ）。部品が文書に無ければ、その点は無い。
    pub fn world_points(&self, doc: &Document) -> Vec<Vec3> {
        self.world_points_with(|key| world_of(doc, key))
    }

    /// 2点がそろっていれば距離。
    pub fn distance(&self, doc: &Document) -> Option<f32> {
        self.distance_with(|key| world_of(doc, key))
    }

    /// 文書に無くなった部品の点があれば計測を消す。消したら `true`。
    pub fn prune(&mut self, doc: &Document) -> bool {
        self.prune_with(|key| doc.id_of(key).is_some())
    }

    /// `world` は鍵からいまのワールド行列を返す（部品が無ければ `None`）。
    pub fn world_points_with(&self, world: impl Fn(NodeKey) -> Option<Affine3A>) -> Vec<Vec3> {
        self.placed()
            .into_iter()
            .filter_map(|(point, _)| {
                let position = world(point.node)?.transform_point3(point.local);
                position.is_finite().then_some(position)
            })
            .collect()
    }

    pub fn distance_with(&self, world: impl Fn(NodeKey) -> Option<Affine3A>) -> Option<f32> {
        if self.mode != MeasureMode::Distance {
            return None;
        }
        let (first, second) = (self.first?, self.second?);
        let a = world(first.node)?.transform_point3(first.local);
        let b = world(second.node)?.transform_point3(second.local);
        let distance = a.distance(b);
        distance.is_finite().then_some(distance)
    }

    /// `exists` は鍵の部品がいまの文書にあるか。
    pub fn prune_with(&mut self, exists: impl Fn(NodeKey) -> bool) -> bool {
        let gone = self
            .placed()
            .into_iter()
            .any(|(point, _)| !exists(point.node));
        if gone {
            self.clear();
        }
        gone
    }
}

fn world_of(doc: &Document, key: NodeKey) -> Option<Affine3A> {
    let id = doc.id_of(key)?;
    if id.0 as usize >= doc.node_count() {
        return None;
    }
    Some(*doc.world(id))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::units::{UnitLabel, format_distance};

    fn point(node: u64, local: Vec3) -> MeasurePoint {
        MeasurePoint {
            node: NodeKey(node),
            local,
        }
    }

    #[test]
    fn two_points_give_a_distance_and_a_third_starts_over() {
        let table: HashMap<NodeKey, Affine3A> = HashMap::from([
            (
                NodeKey(1),
                Affine3A::from_translation(Vec3::new(1.0, 0.0, 0.0)),
            ),
            (
                NodeKey(2),
                Affine3A::from_translation(Vec3::new(0.0, 0.0, 4.0)),
            ),
        ]);
        let world = |key: NodeKey| table.get(&key).copied();
        let mut measure = Measurement::default();
        assert_eq!(measure.distance_with(world), None);
        measure.push(point(1, Vec3::new(2.0, 0.0, 0.0)));
        assert_eq!(
            measure.world_points_with(world),
            vec![Vec3::new(3.0, 0.0, 0.0)]
        );
        assert_eq!(measure.distance_with(world), None);
        measure.push(point(2, Vec3::new(3.0, 0.0, 0.0)));
        // (3,0,0) と (3,0,4)。
        assert_eq!(measure.distance_with(world), Some(4.0));
        assert_eq!(measure.world_points_with(world).len(), 2);

        measure.push(point(2, Vec3::ZERO));
        assert_eq!(measure.first, Some(point(2, Vec3::ZERO)));
        assert_eq!(measure.second, None);
        measure.push(point(1, Vec3::new(f32::NAN, 0.0, 0.0)));
        assert_eq!(measure.second, None);
        measure.clear();
        assert_eq!(measure, Measurement::default());
    }

    #[test]
    fn moving_a_part_changes_the_distance_and_units_do_not() {
        let mut table: HashMap<NodeKey, Affine3A> = HashMap::from([
            (NodeKey(1), Affine3A::IDENTITY),
            (NodeKey(2), Affine3A::from_translation(Vec3::X)),
        ]);
        let mut measure = Measurement::default();
        measure.push(point(1, Vec3::ZERO));
        measure.push(point(2, Vec3::ZERO));
        let before = measure.distance_with(|key| table.get(&key).copied());
        assert_eq!(before, Some(1.0));
        table.insert(
            NodeKey(2),
            Affine3A::from_scale_rotation_translation(
                Vec3::splat(2.0),
                glam::Quat::from_rotation_y(0.7),
                Vec3::new(0.0, 2.5, 0.0),
            ),
        );
        let after = measure
            .distance_with(|key| table.get(&key).copied())
            .unwrap();
        assert!((after - 2.5).abs() < 1.0e-6, "{after}");
        let texts: Vec<String> = [UnitLabel::M, UnitLabel::Cm, UnitLabel::Mm]
            .into_iter()
            .map(|unit| format_distance(after, unit))
            .collect();
        assert_eq!(texts, ["2.500 m", "2.500 cm", "2.500 mm"]);
    }

    #[test]
    fn push_with_keeps_the_kinds_and_a_third_point_starts_over() {
        let mut measure = Measurement::default();
        assert_eq!(measure.kinds, [SnapKind::Face; 2]);
        measure.push_with(point(1, Vec3::ZERO), SnapKind::Vertex);
        assert_eq!(measure.kinds, [SnapKind::Vertex, SnapKind::Face]);
        measure.push_with(point(1, Vec3::X), SnapKind::Edge);
        assert_eq!(measure.kinds, [SnapKind::Vertex, SnapKind::Edge]);
        // 有限でない点は受け付けず、種類も変えない。
        measure.push_with(point(1, Vec3::splat(f32::INFINITY)), SnapKind::Vertex);
        assert_eq!(measure.kinds, [SnapKind::Vertex, SnapKind::Edge]);
        assert_eq!(measure.second, Some(point(1, Vec3::X)));
        // 3点目は新しい1点目。2点目の種類は面に戻る。
        measure.push_with(point(2, Vec3::Y), SnapKind::Edge);
        assert_eq!(measure.kinds, [SnapKind::Edge, SnapKind::Face]);
        assert_eq!(measure.second, None);
        // `push` は面として足す。
        measure.push(point(2, Vec3::Z));
        assert_eq!(measure.kinds, [SnapKind::Edge, SnapKind::Face]);
        measure.push(point(2, Vec3::ZERO));
        assert_eq!(measure.kinds, [SnapKind::Face, SnapKind::Face]);
    }

    #[test]
    fn delta_is_second_minus_first_and_follows_moved_parts() {
        let mut table: HashMap<NodeKey, Affine3A> = HashMap::from([
            (NodeKey(1), Affine3A::IDENTITY),
            (
                NodeKey(2),
                Affine3A::from_translation(Vec3::new(1.0, -2.0, 0.5)),
            ),
        ]);
        let mut measure = Measurement::default();
        measure.push(point(1, Vec3::new(0.5, 0.5, 0.5)));
        assert_eq!(measure.delta_with(|key| table.get(&key).copied()), None);
        measure.push(point(2, Vec3::ZERO));
        let delta = measure.delta_with(|key| table.get(&key).copied()).unwrap();
        // (1, −2, 0.5) − (0.5, 0.5, 0.5)。
        assert!(
            (delta - Vec3::new(0.5, -2.5, 0.0)).length() < 1.0e-6,
            "{delta}"
        );
        // 順を逆にすると符号が逆になる。
        let mut reversed = Measurement::default();
        reversed.push(point(2, Vec3::ZERO));
        reversed.push(point(1, Vec3::new(0.5, 0.5, 0.5)));
        let back = reversed.delta_with(|key| table.get(&key).copied()).unwrap();
        assert!((back + delta).length() < 1.0e-6);
        // 部品を動かすと差が変わる。
        table.insert(
            NodeKey(2),
            Affine3A::from_translation(Vec3::new(4.0, 0.5, 0.5)),
        );
        let moved = measure.delta_with(|key| table.get(&key).copied()).unwrap();
        assert!(
            (moved - Vec3::new(3.5, 0.0, 0.0)).length() < 1.0e-6,
            "{moved}"
        );
        // 部品が無ければ差も無い。
        assert_eq!(
            measure.delta_with(|key| (key == NodeKey(1)).then_some(Affine3A::IDENTITY)),
            None
        );
    }

    #[test]
    fn right_angle_is_90_and_equilateral_is_60() {
        let right = angle_deg(Vec3::X, Vec3::ZERO, Vec3::Y).unwrap();
        assert!((right - 90.0).abs() < 1.0e-4, "{right}");
        // 2点目が頂点。腕の長さは角度に効かない。
        let scaled = angle_deg(Vec3::X * 7.0, Vec3::ZERO, Vec3::Z * 0.01).unwrap();
        assert!((scaled - 90.0).abs() < 1.0e-4, "{scaled}");
        let (a, b, c) = (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.5, 0.75_f32.sqrt(), 0.0),
        );
        for [p, q, r] in [[a, b, c], [b, c, a], [c, a, b]] {
            let angle = angle_deg(p, q, r).unwrap();
            assert!((angle - 60.0).abs() < 1.0e-4, "{angle}");
        }
        // 原点から遠くても、差で計算するので値が保たれる。
        let far = Vec3::new(1000.0, -2000.0, 500.0);
        let obtuse = angle_deg(far + Vec3::X, far, far + Vec3::new(-1.0, 1.0, 0.0)).unwrap();
        assert!((obtuse - 135.0).abs() < 1.0e-3, "{obtuse}");
    }

    /// 同じ3点なら、渡す順が違っても、円（または断る理由）は1ビットも変わらない。細長い
    /// 三角形（近い2点と遠い1点）は、どの順でも円が決まる。
    #[test]
    fn circle_does_not_depend_on_the_order_of_the_points() {
        let orders = |p: [Vec3; 3]| {
            [
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
            ]
            .map(|[i, j, k]| circle_through(p[i], p[j], p[k]))
        };
        let bits = |circle: &Circle| {
            let c = circle.center.to_array().map(f32::to_bits);
            let n = circle.normal.to_array().map(f32::to_bits);
            (c, n, circle.diameter.to_bits())
        };
        let thin = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0e-5, 0.0, 0.0),
            Vec3::new(0.0, 500.0, 0.25),
        ];
        let skew = [
            Vec3::new(3.0, -1.0, 2.0),
            Vec3::new(-4.5, 0.25, 7.0),
            Vec3::new(0.5, 9.0, -6.0),
        ];
        for points in [thin, skew] {
            let all = orders(points);
            let first = all[0].as_ref().expect("円が決まる");
            for other in &all {
                assert_eq!(bits(other.as_ref().expect("円が決まる")), bits(first));
            }
        }
        // 一直線の3点は、どの順でも同じ理由で断る。
        let line = [
            Vec3::ZERO,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(3.0, 3.0, 0.0),
        ];
        for result in orders(line) {
            assert_eq!(result, Err(MeasureError::Collinear));
        }
        // 遠くにある部品の上の、小さい成分だけが違う2点は、別の点として扱う。
        let far = [
            Vec3::new(1.0e6, 0.0, 0.0),
            Vec3::new(1.0e6, 0.0, 1.0e-3),
            Vec3::new(1.0e6, 1.0e-3, 0.0),
        ];
        let circle = circle_through(far[0], far[1], far[2]).expect("別の3点");
        assert!((circle.diameter - 2.0f32.sqrt() * 1.0e-3).abs() < 1.0e-7);
        // 全部の成分が刻みの中なら、同じ場所。
        let same = Vec3::new(1.0e6 + 0.0625, 0.0, 0.0);
        assert_eq!(
            circle_through(far[0], same, far[2]),
            Err(MeasureError::SamePlace)
        );
    }

    #[test]
    fn circle_through_three_points_gives_diameter_center_and_normal() {
        // 中心 (2, −1, 3)、半径 2.5、面は Y に垂直。
        let center = Vec3::new(2.0, -1.0, 3.0);
        let at = |deg: f32| {
            let t = deg.to_radians();
            center + Vec3::new(t.cos(), 0.0, t.sin()) * 2.5
        };
        let circle = circle_through(at(10.0), at(130.0), at(250.0)).unwrap();
        assert!(
            (circle.diameter - 5.0).abs() < 1.0e-5,
            "{}",
            circle.diameter
        );
        assert!(
            (circle.center - center).length() < 1.0e-5,
            "{}",
            circle.center
        );
        assert!(
            (circle.normal.y.abs() - 1.0).abs() < 1.0e-6,
            "{}",
            circle.normal
        );
        // 点の順を替えても同じ円。近い3点でも同じ円。
        let again = circle_through(at(250.0), at(10.0), at(130.0)).unwrap();
        assert!((again.center - center).length() < 1.0e-5);
        let near = circle_through(at(0.0), at(20.0), at(40.0)).unwrap();
        assert!((near.diameter - 5.0).abs() < 1.0e-4, "{}", near.diameter);
        // 輪の点は、どれも中心から半径の所にあり、面の上にある。
        let ring = circle.ring(48);
        assert_eq!(ring.len(), 48);
        for p in ring {
            assert!(((p - center).length() - 2.5).abs() < 1.0e-5);
            assert!((p - center).dot(circle.normal).abs() < 1.0e-5);
        }
    }

    /// 辺の長さが大きく違っても、点が別の場所で、一直線でなければ値を出す。
    #[test]
    fn a_right_angle_between_a_short_and_a_long_arm_is_measured() {
        let (a, b, c) = (
            Vec3::new(0.001, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 2000.0),
        );
        let angle = angle_deg(a, b, c).unwrap();
        assert!((angle - 90.0).abs() < 1.0e-4, "{angle}");
        let circle = circle_through(a, b, c).unwrap();
        assert!(
            (circle.diameter - 2000.0).abs() < 1.0e-3,
            "{}",
            circle.diameter
        );
        // 座標の大きさに対して、単精度で区別できない2点は同じ場所。
        let far = Vec3::new(1.0e6, 0.0, 0.0);
        let beside = Vec3::new(1.0e6 + 0.0625, 0.0, 0.0);
        assert_eq!(angle_deg(far, beside, c), Err(MeasureError::SamePlace));
    }

    #[test]
    fn collinear_and_same_place_give_reasons_instead_of_values() {
        let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, -1.0, 0.5));
        // 一直線（間の点と、外の点）。角度も円も値を出さない。
        for c in [a.lerp(b, 0.5), a.lerp(b, 3.0)] {
            assert_eq!(angle_deg(a, b, c), Err(MeasureError::Collinear));
            assert_eq!(angle_deg(a, c, b), Err(MeasureError::Collinear));
            assert_eq!(circle_through(a, b, c), Err(MeasureError::Collinear));
        }
        // 同じ場所（どの2点でも）。
        let c = Vec3::new(0.0, 5.0, 0.0);
        for [p, q, r] in [[a, a, c], [a, c, a], [c, a, a], [a, a, a]] {
            assert_eq!(angle_deg(p, q, r), Err(MeasureError::SamePlace));
            assert_eq!(circle_through(p, q, r), Err(MeasureError::SamePlace));
        }
        assert_eq!(
            angle_deg(Vec3::splat(f32::NAN), a, b),
            Err(MeasureError::SamePlace)
        );
        assert_eq!(
            MeasureError::SamePlace.message(),
            "同じ場所が2回選ばれています"
        );
        assert_eq!(
            MeasureError::Collinear.message(),
            "3点が一直線に並んでいます"
        );
        assert!(angle_arc(a, b, a.lerp(b, 0.5), 1.0, 16).is_empty());
    }

    #[test]
    fn angle_arc_runs_from_the_first_arm_to_the_last() {
        let arc = angle_arc(Vec3::X * 3.0, Vec3::ZERO, Vec3::Y * 2.0, 0.5, 16);
        assert_eq!(arc.len(), 17);
        assert!((arc[0] - Vec3::X * 0.5).length() < 1.0e-6);
        assert!((arc[16] - Vec3::Y * 0.5).length() < 1.0e-6);
        assert!(arc.iter().all(|p| (p.length() - 0.5).abs() < 1.0e-6));
    }

    #[test]
    fn angle_and_circle_take_three_points_and_a_fourth_starts_over() {
        let world = |_: NodeKey| Some(Affine3A::IDENTITY);
        let mut measure = Measurement::default();
        measure.set_mode(MeasureMode::Angle);
        assert_eq!(MeasureMode::Angle.points_needed(), 3);
        measure.push_with(point(1, Vec3::X), SnapKind::Vertex);
        measure.push_with(point(1, Vec3::ZERO), SnapKind::Edge);
        assert_eq!(measure.angle_with(world), None);
        // 角度と円の間は、距離と差を出さない。
        assert_eq!(measure.distance_with(world), None);
        assert_eq!(measure.delta_with(world), None);
        measure.push_with(point(1, Vec3::Y), SnapKind::Face);
        let angle = measure.angle_with(world).unwrap().unwrap();
        assert!((angle - 90.0).abs() < 1.0e-4);
        assert_eq!(measure.circle_with(world), None, "種類が違えば出さない");
        assert_eq!(measure.world_points_with(world).len(), 3);
        let kinds: Vec<SnapKind> = measure.placed().into_iter().map(|(_, k)| k).collect();
        assert_eq!(kinds, [SnapKind::Vertex, SnapKind::Edge, SnapKind::Face]);
        // 4点目は新しい計測の1点目。種類は残る。
        measure.push(point(1, Vec3::Z));
        assert_eq!(measure.placed().len(), 1);
        assert_eq!(measure.mode, MeasureMode::Angle);
        // 消しても種類は残る。種類を替えると点が消える。
        measure.clear();
        assert_eq!(measure.mode, MeasureMode::Angle);
        measure.push(point(1, Vec3::X));
        measure.set_mode(MeasureMode::Angle);
        assert_eq!(measure.placed().len(), 1, "同じ種類なら何もしない");
        measure.set_mode(MeasureMode::Circle);
        assert!(measure.placed().is_empty());
        for p in [Vec3::X, Vec3::Y, -Vec3::X] {
            measure.push(point(1, p));
        }
        let circle = measure.circle_with(world).unwrap().unwrap();
        assert!((circle.diameter - 2.0).abs() < 1.0e-6);
        assert!(circle.center.length() < 1.0e-6);
        // 部品が無くなれば3点目でも計測が消える。
        measure.third = Some((point(9, Vec3::Z), SnapKind::Face));
        assert!(measure.prune_with(|key| key != NodeKey(9)));
        assert!(measure.placed().is_empty());
        assert_eq!(measure.mode, MeasureMode::Circle);
    }

    #[test]
    fn moving_a_part_changes_the_angle_and_the_circle() {
        let mut table: HashMap<NodeKey, Affine3A> = HashMap::from([
            (NodeKey(1), Affine3A::IDENTITY),
            (NodeKey(2), Affine3A::IDENTITY),
        ]);
        let mut measure = Measurement::default();
        measure.set_mode(MeasureMode::Angle);
        measure.push(point(1, Vec3::X));
        measure.push(point(1, Vec3::ZERO));
        measure.push(point(2, Vec3::Y));
        let before = measure
            .angle_with(|key| table.get(&key).copied())
            .unwrap()
            .unwrap();
        assert!((before - 90.0).abs() < 1.0e-4);
        // 3点目の部品を X へ 1 動かすと (1,1,0) になり、角は 45°。
        table.insert(NodeKey(2), Affine3A::from_translation(Vec3::X));
        let after = measure
            .angle_with(|key| table.get(&key).copied())
            .unwrap()
            .unwrap();
        assert!((after - 45.0).abs() < 1.0e-4, "{after}");

        let mut ring = Measurement::default();
        ring.set_mode(MeasureMode::Circle);
        for p in [Vec3::X, Vec3::Z, -Vec3::X] {
            ring.push(point(2, p));
        }
        let small = ring
            .circle_with(|key| table.get(&key).copied())
            .unwrap()
            .unwrap();
        assert!((small.diameter - 2.0).abs() < 1.0e-6);
        assert!((small.center - Vec3::X).length() < 1.0e-6);
        // 部品を3倍にすると直径も3倍。
        table.insert(NodeKey(2), Affine3A::from_scale(Vec3::splat(3.0)));
        let big = ring
            .circle_with(|key| table.get(&key).copied())
            .unwrap()
            .unwrap();
        assert!((big.diameter - 6.0).abs() < 1.0e-5, "{}", big.diameter);
        // 部品が無ければ値も無い。
        assert_eq!(ring.circle_with(|_| None), None);
    }

    #[test]
    fn removed_parts_clear_the_measurement() {
        let mut measure = Measurement::default();
        measure.push(point(1, Vec3::ZERO));
        measure.push(point(2, Vec3::ONE));
        assert!(!measure.prune_with(|_| true));
        assert!(measure.second.is_some());
        assert_eq!(
            measure.distance_with(|key| (key != NodeKey(2)).then_some(Affine3A::IDENTITY)),
            None
        );
        assert!(measure.prune_with(|key| key != NodeKey(2)));
        assert_eq!(measure, Measurement::default());
        assert!(!measure.prune_with(|_| false));
    }
}

//! 右のパネルの「計測」：種類のボタン（距離・角度・円）と値。距離は距離・ΔX・ΔY・ΔZ
//! （有効数字6桁）、角度は度で小数2桁、円は直径と中心。点が何に吸着したかも出す。
//! 「消す」で `ClearMeasure`、種類のボタンで `SetMeasureMode` を積む。
//! `Session` を読まず、入力用の構造体だけを受け取る。距離の入力（`MeasurePanelInput`）は
//! 第3段階のまま変えず、角度と円の分は `MeasureFigure` で別に渡す（`show_with`）。

use glam::Vec3;
use model_reviewer_core::measure::{Circle, MeasureError, MeasureMode};
use model_reviewer_core::snap::SnapKind;
use model_reviewer_core::units::Units;

use crate::command::Command;
use crate::theme;

use super::ids;
use super::reg;
use super::viewbar::{BandSide, Chip, chip};

/// 右のパネルの有効数字（要件2.3）。
pub const PANEL_DIGITS: u8 = 6;
/// 点が無いときの1行。
pub const NO_POINTS: &str = "表面を2回クリックすると距離が出ます";
/// 1点だけのときの1行。
pub const ONE_POINT: &str = "もう1点をクリックしてください";
/// 2点がそろったときに添える1行（6桁目は目安）。
pub const PRECISION_NOTE: &str = "値は単精度の範囲です";
/// 「消す」を押せないときの理由。
pub const NOTHING_TO_CLEAR: &str = "消す点がありません";
/// 角度と円で、点が無いときの1行（右のパネルの幅で折り返さない長さにする）。
pub const ANGLE_NO_POINTS: &str = "3回クリックで角度（2回目が頂点）";
pub const CIRCLE_NO_POINTS: &str = "円の縁を3回クリックすると直径が出ます";
/// 円の値に添える1行（要件6.5）。
pub const CIRCLE_NOTE: &str = "クリックした3点から計算した値です";
/// 種類のボタンの高さ。
pub const MODE_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasurePanelInput {
    /// 2点がそろっていれば距離（シーンの単位）。
    pub distance: Option<f32>,
    /// 2点目 − 1点目（ワールド、シーンの単位）。
    pub delta: Option<Vec3>,
    /// 置いた点の数（0〜2）。
    pub points: u8,
    /// 1点目と2点目が何に吸着したか。
    pub kinds: [SnapKind; 2],
    pub units: Units,
}

/// 計測の種類と、角度・円の分。既定は距離で、そのときは `MeasurePanelInput` だけを使う。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeasureFigure {
    pub mode: MeasureMode,
    /// 置いた点の数（0〜3）。角度と円のときに使う。
    pub points: u8,
    /// 3点目が何に吸着したか。
    pub third_kind: SnapKind,
    /// 3点がそろっていれば角度（度）か、決まらない理由。
    pub angle: Option<Result<f32, MeasureError>>,
    /// 3点がそろっていれば円（シーンの単位）か、決まらない理由。
    pub circle: Option<Result<Circle, MeasureError>>,
}

/// 吸着の種類の言葉（「頂点」「辺」「面」）。
pub fn kind_name(kind: SnapKind) -> &'static str {
    match kind {
        SnapKind::Vertex => "頂点",
        SnapKind::Edge => "辺",
        SnapKind::Face => "面",
    }
}

/// 種類の言葉と、ボタンの名前。
pub fn mode_name(mode: MeasureMode) -> &'static str {
    match mode {
        MeasureMode::Distance => "距離",
        MeasureMode::Angle => "角度",
        MeasureMode::Circle => "円",
    }
}

pub fn mode_id(mode: MeasureMode) -> &'static str {
    match mode {
        MeasureMode::Distance => ids::MEASURE_MODE_DISTANCE,
        MeasureMode::Angle => ids::MEASURE_MODE_ANGLE,
        MeasureMode::Circle => ids::MEASURE_MODE_CIRCLE,
    }
}

/// 角度の文字（度で小数2桁。「90.00°」）。有限でなければ「—」。
pub fn format_angle(degrees: f32) -> String {
    if degrees.is_finite() {
        format!("{degrees:.2}°")
    } else {
        "—".to_owned()
    }
}

/// 表に出す行（見出しと値）。2点がそろっていなければ距離と差の行は出さない。
/// 値が無いか有限でなければ「—」（0や架空の数を出さない。要件2.5）。
pub fn rows(input: &MeasurePanelInput) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let points = input.points.min(2);
    if points == 2 {
        let length = |value: Option<f32>| match value {
            Some(value) => input.units.format(value, PANEL_DIGITS),
            None => input.units.format(f32::NAN, PANEL_DIGITS),
        };
        rows.push(("距離", length(input.distance)));
        let delta = input.delta;
        rows.push(("ΔX", length(delta.map(|d| d.x))));
        rows.push(("ΔY", length(delta.map(|d| d.y))));
        rows.push(("ΔZ", length(delta.map(|d| d.z))));
    }
    if points >= 1 {
        rows.push(("1点目", kind_name(input.kinds[0]).to_owned()));
    }
    if points == 2 {
        rows.push(("2点目", kind_name(input.kinds[1]).to_owned()));
    }
    rows
}

/// 角度と円の行。値は3点がそろって決まったときだけ出す（決まらないときは `reason`）。
pub fn figure_rows(
    input: &MeasurePanelInput,
    figure: &MeasureFigure,
) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let length = |value: f32| input.units.format(value, PANEL_DIGITS);
    match figure.mode {
        MeasureMode::Distance => return self::rows(input),
        MeasureMode::Angle => {
            if let Some(Ok(angle)) = figure.angle {
                rows.push(("角度", format_angle(angle)));
            }
        }
        MeasureMode::Circle => {
            if let Some(Ok(circle)) = figure.circle {
                rows.push(("直径", length(circle.diameter)));
                rows.push(("中心 X", length(circle.center.x)));
                rows.push(("中心 Y", length(circle.center.y)));
                rows.push(("中心 Z", length(circle.center.z)));
            }
        }
    }
    let kinds = [input.kinds[0], input.kinds[1], figure.third_kind];
    let names = ["1点目", "2点目", "3点目"];
    for (name, kind) in names
        .into_iter()
        .zip(kinds)
        .take(usize::from(figure.points))
    {
        rows.push((name, kind_name(kind).to_owned()));
    }
    rows
}

/// 3点がそろっているのに値が決まらないときの理由。
pub fn reason(figure: &MeasureFigure) -> Option<&'static str> {
    let error = match figure.mode {
        MeasureMode::Distance => None,
        MeasureMode::Angle => figure.angle.and_then(Result::err),
        MeasureMode::Circle => figure.circle.and_then(Result::err),
    };
    error.map(MeasureError::message)
}

/// 点が足りないときの案内。足りていれば `None`。
pub fn guide(input: &MeasurePanelInput, figure: &MeasureFigure) -> Option<String> {
    let placed = match figure.mode {
        MeasureMode::Distance => input.points.min(2),
        _ => figure.points.min(3),
    };
    let left = (figure.mode.points_needed() as u8).saturating_sub(placed);
    match (figure.mode, placed, left) {
        (_, _, 0) => None,
        (MeasureMode::Distance, 0, _) => Some(NO_POINTS.to_owned()),
        (MeasureMode::Distance, _, _) => Some(ONE_POINT.to_owned()),
        (MeasureMode::Angle, 0, _) => Some(ANGLE_NO_POINTS.to_owned()),
        (MeasureMode::Circle, 0, _) => Some(CIRCLE_NO_POINTS.to_owned()),
        (_, _, left) => Some(format!("あと{left}点をクリックしてください")),
    }
}

/// 距離の計測として描く（種類のボタンは「距離」が選ばれた形になる）。
pub fn show(ui: &mut egui::Ui, input: &MeasurePanelInput, out: &mut Vec<Command>) {
    show_with(ui, input, &MeasureFigure::default(), out);
}

pub fn show_with(
    ui: &mut egui::Ui,
    input: &MeasurePanelInput,
    figure: &MeasureFigure,
    out: &mut Vec<Command>,
) {
    let placed = match figure.mode {
        MeasureMode::Distance => input.points,
        _ => figure.points,
    };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("計測").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let enabled = placed > 0;
            let button = ui.add_enabled(
                enabled,
                egui::Button::new("消す").min_size(egui::vec2(48.0, 24.0)),
            );
            let button = if enabled {
                button.on_hover_text("置いた計測の点を消します")
            } else {
                button.on_disabled_hover_text(NOTHING_TO_CLEAR)
            };
            reg(ids::MEASURE_CLEAR, &button);
            if button.clicked() {
                out.push(Command::ClearMeasure);
            }
        });
    });
    modes(ui, figure.mode, out);
    let guide = guide(input, figure);
    if let Some(text) = &guide {
        ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
    }
    if placed == 0 {
        return;
    }
    if let Some(reason) = reason(figure) {
        ui.label(egui::RichText::new(reason).color(theme::WARNING));
    }
    egui::Grid::new(ui.scope_id().with("measure_panel"))
        .num_columns(2)
        .spacing(egui::vec2(10.0, 4.0))
        .show(ui, |ui| {
            for (name, value) in figure_rows(input, figure) {
                ui.label(name);
                ui.label(value);
                ui.end_row();
            }
        });
    let note = match figure.mode {
        MeasureMode::Distance => (input.points >= 2).then_some(PRECISION_NOTE),
        MeasureMode::Angle => None,
        MeasureMode::Circle => matches!(figure.circle, Some(Ok(_))).then_some(CIRCLE_NOTE),
    };
    if let Some(note) = note {
        ui.label(
            egui::RichText::new(note)
                .size(theme::SMALL_SIZE)
                .color(theme::TEXT_WEAK),
        );
    }
}

/// 種類の3つのボタン。選ばれている種類を押しても何も積まない。
fn modes(ui: &mut egui::Ui, current: MeasureMode, out: &mut Vec<Command>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let list = [
            (MeasureMode::Distance, "2点の間の距離を測ります"),
            (MeasureMode::Angle, "3点の角度を測ります（2回目が角の頂点）"),
            (MeasureMode::Circle, "3点を通る円の直径と中心を出します"),
        ];
        for (mode, hint) in list {
            let response = chip(
                ui,
                &Chip {
                    label: mode_name(mode),
                    selected: current == mode,
                    enabled: true,
                    reason: None,
                    hint,
                    size: egui::vec2(52.0, MODE_HEIGHT),
                    band: BandSide::Bottom,
                },
                None,
            );
            // 読み上げの名前は「距離を測る」のようにする（値の行の見出し「距離」と区別する）。
            let selected = current == mode;
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    selected,
                    format!("{}を測る", mode_name(mode)),
                )
            });
            reg(mode_id(mode), &response);
            if response.clicked() && current != mode {
                out.push(Command::SetMeasureMode(mode));
            }
        }
    });
}

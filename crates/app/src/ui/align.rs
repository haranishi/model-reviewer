//! 右のパネルの「そろえる」（軸 3 × 場所 3 のボタン）と、「寸法」の見出しの行に置く「床に置く」。
//! `Session` を読まず、`AlignInput` だけを受け取り、`Command::Align`・`DropToFloor` を積む。
//!
//! 「床に置く」を見出しの行に重ねるのは、部品を1個選んだときのパネルの高さを変えないため
//! （一覧に見える行の数が変わると、行を名前で押す自動操作の手順が届かなくなる）。

use model_reviewer_core::align::Anchor;
use model_reviewer_core::section::Axis;

use crate::command::Command;
use crate::session::align::anchor_name;
use crate::theme;

use super::ids;
use super::reg;

/// 親と、その中の部品だけを選んでいるときの理由。
pub const ONE_ROOT: &str = "親と、その中の部品だけを選んでいるため、そろえる相手がありません";

const BUTTON: egui::Vec2 = egui::vec2(46.0, 22.0);
const FLOOR_SIZE: egui::Vec2 = egui::vec2(72.0, 20.0);

/// 入力。`picked` は選んだ部品の数、`roots` はそのうち祖先が選ばれていない部品の数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlignInput {
    pub picked: usize,
    pub roots: usize,
    /// 読み込みか書き出しの途中（押せない）。
    pub locked: bool,
}

const AXES: [(Axis, &str); 3] = [(Axis::X, "X"), (Axis::Y, "Y"), (Axis::Z, "Z")];
const ANCHORS: [(Anchor, &str); 3] = [
    (Anchor::Min, "min"),
    (Anchor::Center, "center"),
    (Anchor::Max, "max"),
];

/// ボタンの名前（`align.x.min` など）。
pub fn button_id(axis: Axis, anchor: Anchor) -> String {
    let axis = AXES[axis.index()].1.to_ascii_lowercase();
    let anchor = ANCHORS
        .iter()
        .find(|(candidate, _)| *candidate == anchor)
        .map_or("", |(_, name)| name);
    format!("{}.{axis}.{anchor}", ids::ALIGN)
}

/// ボタンの文字（X は左・中央・右、Y は下・中央・上、Z は奥・中央・手前）。
pub fn button_text(axis: Axis, anchor: Anchor) -> &'static str {
    match (axis, anchor) {
        (_, Anchor::Center) => "中央",
        (Axis::X, Anchor::Min) => "左",
        (Axis::X, Anchor::Max) => "右",
        (Axis::Y, Anchor::Min) => "下",
        (Axis::Y, Anchor::Max) => "上",
        (Axis::Z, Anchor::Min) => "奥",
        (Axis::Z, Anchor::Max) => "手前",
    }
}

/// 「そろえる」。2個以上を選んでいるときに呼ぶ。
pub fn show(ui: &mut egui::Ui, input: &AlignInput, out: &mut Vec<Command>) {
    ui.label(egui::RichText::new("そろえる").strong());
    let reason = (!input.locked && input.roots < 2).then_some(ONE_ROOT);
    let enabled = !input.locked && input.roots >= 2;
    egui::Grid::new(ui.scope_id().with("align.grid"))
        .num_columns(4)
        .spacing(egui::vec2(6.0, 4.0))
        .show(ui, |ui| {
            for (axis, letter) in AXES {
                ui.label(
                    egui::RichText::new(letter)
                        .color(theme::AXES[axis.index()])
                        .strong(),
                );
                for (anchor, _) in ANCHORS {
                    let button = egui::Button::new(button_text(axis, anchor));
                    let response =
                        ui.add_enabled(enabled, |ui: &mut egui::Ui| ui.add_sized(BUTTON, button));
                    reg(&button_id(axis, anchor), &response);
                    let response = match reason {
                        Some(reason) => response.on_disabled_hover_text(reason),
                        None => response.on_hover_text(format!(
                            "ほかの部品の{0}を、基準の部品（●）の{0}に合わせます",
                            anchor_name(axis, anchor)
                        )),
                    };
                    if response.clicked() {
                        out.push(Command::Align { axis, anchor });
                    }
                }
                ui.end_row();
            }
        });
}

/// 「床に置く」。右上の角を `top_right` に合わせて、今ある行の上に重ねる（場所を取らない）。
pub fn floor_button(
    ui: &mut egui::Ui,
    top_right: egui::Pos2,
    input: &AlignInput,
    out: &mut Vec<Command>,
) {
    let rect = egui::Rect::from_min_size(
        egui::pos2(top_right.x - FLOOR_SIZE.x, top_right.y),
        FLOOR_SIZE,
    );
    let sense = if input.locked {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let response = ui.interact(rect, egui::Id::unique(ids::ALIGN_FLOOR), sense);
    reg(ids::ALIGN_FLOOR, &response);
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        let text_color = if input.locked {
            theme::TEXT_WEAK
        } else {
            visuals.text_color()
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "床に置く",
            egui::FontId::proportional(theme::SMALL_SIZE),
            text_color,
        );
    }
    let response = response.on_hover_text("選んだ部品それぞれの下の端を、床（高さ 0）に合わせます");
    if !input.locked && response.clicked() {
        out.push(Command::DropToFloor);
    }
}

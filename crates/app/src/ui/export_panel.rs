//! 小窓「書き出し」。形式（GLB・STL）と、STL の単位・上の向き・範囲を選び、保存先の画面へ進む。
//! `Session` は読まず、入力用の構造体だけを受け取る。
//!
//! 単位と向きを毎回見せるのは、取り違え（1,000 倍のずれ、寝た向き）を書く前に気づけるようにするため。

use crate::command::{Command, ExportChoice, ExportFormat, StlChoice, UnitLabel, UpAxis};
use crate::session::Session;

use super::reg;

pub const FORMAT_GLB: &str = "export.format.glb";
pub const FORMAT_STL: &str = "export.format.stl";
pub const UNIT_MM: &str = "export.unit.mm";
pub const UNIT_CM: &str = "export.unit.cm";
pub const UNIT_M: &str = "export.unit.m";
pub const UP_Z: &str = "export.up.z";
pub const UP_Y: &str = "export.up.y";
pub const SCOPE_ALL: &str = "export.scope.all";
pub const SCOPE_SELECTED: &str = "export.scope.selected";
pub const CHOOSE: &str = "export.choose";
pub const CLOSE: &str = "export.close";

pub const GLB_NOTE: &str = "続きの作業の土台になります（色・画像・名前・親子が入ります）";
pub const STL_NOTE: &str = "渡すための写しです（色・画像・名前・親子・注釈は入りません）";
pub const NEED_SELECTION: &str = "部品を選ぶと使えます";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportPanelInput {
    pub choice: ExportChoice,
    /// 選んでいる部品の数。0 なら「選んだ部品だけ」は選べない。
    pub picked: usize,
}

pub fn input(session: &Session) -> ExportPanelInput {
    ExportPanelInput {
        choice: session.export_choice,
        picked: session.picked_count(),
    }
}

/// 実際に使う STL の設定。何も選んでいなければ、範囲は「見えている全部」。
pub fn effective_stl(choice: StlChoice, picked: usize) -> StlChoice {
    StlChoice {
        selected_only: choice.selected_only && picked > 0,
        ..choice
    }
}

/// ［保存先を選ぶ…］と Enter が積む `Command`。
pub fn choose_command(format: ExportFormat) -> Command {
    match format {
        ExportFormat::Glb => Command::ExportGlbDialog,
        ExportFormat::Stl => Command::ExportStlDialog,
    }
}

fn pick<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    current: T,
    value: T,
    enabled: bool,
) -> Option<T> {
    let response = ui.add_enabled(enabled, egui::RadioButton::new(current == value, label));
    reg(id, &response);
    (response.clicked() && current != value).then_some(value)
}

pub fn show(ui: &mut egui::Ui, input: &ExportPanelInput, out: &mut Vec<Command>) {
    let ctx = ui.ctx().clone();
    let max_w = (ctx.content_rect().width() - 64.0).clamp(260.0, 420.0);
    let mut choice = input.choice;
    let stl_now = effective_stl(choice.stl, input.picked);
    egui::Modal::new(egui::Id::unique("app.export_panel")).show(&ctx, |ui| {
        ui.set_max_width(max_w);
        ui.heading("書き出し");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("形式");
            for (id, label, value) in [
                (FORMAT_GLB, "GLB", ExportFormat::Glb),
                (FORMAT_STL, "STL", ExportFormat::Stl),
            ] {
                if let Some(value) = pick(ui, id, label, choice.format, value, true) {
                    choice.format = value;
                }
            }
        });
        let note = match input.choice.format {
            ExportFormat::Glb => GLB_NOTE,
            ExportFormat::Stl => STL_NOTE,
        };
        ui.add(egui::Label::new(note).wrap());
        if input.choice.format == ExportFormat::Stl {
            ui.add_space(6.0);
            egui::Grid::new("app.export_panel.stl")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("単位");
                    ui.horizontal(|ui| {
                        for (id, label, value) in [
                            (UNIT_MM, "mm", UnitLabel::Mm),
                            (UNIT_CM, "cm", UnitLabel::Cm),
                            (UNIT_M, "m", UnitLabel::M),
                        ] {
                            if let Some(value) = pick(ui, id, label, stl_now.unit, value, true) {
                                choice.stl.unit = value;
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("上の向き");
                    ui.horizontal(|ui| {
                        for (id, label, value) in
                            [(UP_Z, "Z が上", UpAxis::Z), (UP_Y, "Y が上", UpAxis::Y)]
                        {
                            if let Some(value) = pick(ui, id, label, stl_now.up, value, true) {
                                choice.stl.up = value;
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("範囲");
                    ui.horizontal(|ui| {
                        let has_picked = input.picked > 0;
                        if let Some(value) = pick(
                            ui,
                            SCOPE_ALL,
                            "見えている全部",
                            stl_now.selected_only,
                            false,
                            true,
                        ) {
                            choice.stl.selected_only = value;
                        }
                        if let Some(value) = pick(
                            ui,
                            SCOPE_SELECTED,
                            "選んだ部品だけ",
                            stl_now.selected_only,
                            true,
                            has_picked,
                        ) {
                            choice.stl.selected_only = value;
                        }
                        if !has_picked {
                            ui.weak(NEED_SELECTION);
                        }
                    });
                    ui.end_row();
                });
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let response = ui.button("保存先を選ぶ…");
            reg(CHOOSE, &response);
            if response.clicked() {
                out.push(choose_command(input.choice.format));
            }
            let response = ui.button("閉じる");
            reg(CLOSE, &response);
            if response.clicked() {
                out.push(Command::CloseExportPanel);
            }
        });
    });
    if choice != input.choice {
        out.push(Command::SetExportChoice(choice));
    }
}

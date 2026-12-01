//! 5領域。部品は `Session` を読み、`Command` を積むだけ。
//! 第2段階で足した部品（`viewcube`・`viewbar`・`toolrail`・`inspector`・`gizmo_view`・
//! `measure_view`）と第3段階の部品（`section_bar`・`section_view`・`dims`・`measure_panel`）は
//! `Session` を読まず、自分のファイルに置いた入力用の構造体だけを受け取る。
//! 構造体を `Session` から組み立てて置くのは接合（WP-J*）の仕事。

use crate::automation::{WidgetEntry, WidgetFrame};
use crate::command::{Command, PanelKind};
use crate::keymap::Platform;
use crate::session::Session;

pub mod align;
pub mod annotations;
pub mod color;
pub mod details;
pub mod dialogs;
pub mod dims;
pub mod empty;
pub mod export_panel;
pub mod gizmo_view;
pub mod help;
pub mod ids;
pub mod inspector;
pub mod keys;
pub mod measure_panel;
pub mod measure_view;
pub mod overlay;
pub mod section_bar;
pub mod section_view;
pub mod status;
pub mod texture;
pub mod toolbar;
pub mod toolrail;
pub mod tree;
pub mod viewbar;
pub mod viewcube;
pub mod viewport;
pub mod views;

pub(crate) fn surrender_focus(ctx: &egui::Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

pub fn show(ui: &mut egui::Ui, session: &Session, out: &mut Vec<Command>) -> [u32; 2] {
    crate::app::remember_text_focus(ui.ctx());
    begin_widgets(ui.ctx());
    let mut parts_open = session.panel_parts;
    let mut notes_open = session.panel_notes;
    let mut details_open = session.panel_details;

    let status = egui::Panel::bottom(ids::PANEL_STATUS)
        .exact_size(28.0)
        .show(ui, |ui| status::show(ui, session, out));
    reg(ids::PANEL_STATUS, &status.response);
    // 高さは固定で、中を縦にスクロールする。大きさを変えられると最後の行が状態欄に重なる。
    let details_h = details::panel_height(ui.ctx().content_rect().height());
    let details = egui::Panel::bottom(ids::PANEL_DETAILS)
        .resizable(false)
        .drag_to_open(false)
        .exact_size(details_h)
        .show_collapsible(ui, &mut details_open, |ui| {
            details::show(ui, session, out);
        });
    if let Some(details) = details {
        reg(ids::PANEL_DETAILS, &details.response);
    }
    egui::Panel::top(ids::PANEL_TOOLBAR)
        .exact_size(36.0)
        .show(ui, |ui| toolbar::show(ui, session, out));
    // 左は「指摘」（注釈と視点）、右は「モデル」（部品の一覧と、その下に変形）。パネルの名前と
    // 開閉の記憶は第1段階のまま（`PANEL_NOTES` が左、`PANEL_PARTS` が右）。
    egui::Panel::left(ids::PANEL_NOTES)
        .default_size(300.0)
        .min_size(200.0)
        .max_size(480.0)
        .show_collapsible(ui, &mut notes_open, |ui| {
            annotations::show(ui, session, out);
            views::show(ui, session, out);
        });
    egui::Panel::right(ids::PANEL_PARTS)
        .default_size(260.0)
        .min_size(180.0)
        .max_size(420.0)
        .show_collapsible(ui, &mut parts_open, |ui| parts_panel(ui, session, out));

    let mut pixels = [1, 1];
    egui::CentralPanel::default().show(ui, |ui| {
        pixels = pixel_size(ui.available_size(), ui.pixels_per_point());
        viewport::show(ui, session, out);
    });

    sync_panel(parts_open, session.panel_parts, PanelKind::Parts, out);
    sync_panel(notes_open, session.panel_notes, PanelKind::Notes, out);
    sync_panel(details_open, session.panel_details, PanelKind::Details, out);
    let platform = Platform::current();
    if session.dialog.is_some() {
        dialogs::show(ui, session, out);
    } else if session.export_panel {
        export_panel::show(ui, &export_panel::input(session), out);
    } else if session.keys.open {
        let input = keys::KeysInput {
            rows: keys::build_rows(&session.keymap, platform),
            capture: session.keys.capture,
            conflict: session.keys.conflict,
            refusal: session.keys.refusal,
            reset_all_armed: session.keys.reset_all_armed,
            store_note: session.store.note(session.scripted).map(str::to_owned),
            platform,
        };
        keys::show(ui, &input, out);
    } else {
        help::show_with(ui, &session.key_labels, platform, out);
    }
    pixels
}

/// この後の縦スクロールで、続きがあるときは棒を触る前から見せる（既定は触るまで隠れる）。
/// 棒は右の余白に寄せて重ねるので、幅と折り返しは変わらない。
pub(crate) fn show_scroll_handle(ui: &mut egui::Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_width = 4.0;
    scroll.dormant_handle_opacity = 0.6;
    scroll.bar_outer_margin = -6.0;
}

/// 右のパネル。上から部品の一覧、変形、寸法、色、画像、計測。
/// 一覧は下の場所を除いた高さに収める。
fn parts_panel(ui: &mut egui::Ui, session: &Session, out: &mut Vec<Command>) {
    let dims = crate::session::selection_dims(session);
    let color = crate::session::selection_color(session);
    let texture = crate::session::texture_view(session);
    let color_height = color.map_or(0.0, |v| if v.note.is_some() { 220.0 } else { 140.0 });
    let below = transform_height(session)
        + dims_height(dims.as_ref())
        + color_height
        + texture
            .as_ref()
            .map_or(0.0, |v| if v.has_box { 100.0 } else { 76.0 })
        + measure_height(session);
    let compact = texture.is_some() && ui.ctx().content_rect().height() <= 720.0;
    let list_h = (ui.available_height() - below).max(if compact { 74.0 } else { 80.0 });
    let separator = |ui: &mut egui::Ui| {
        if compact {
            ui.add(egui::Separator::default().spacing(1.0));
        } else {
            ui.separator();
        }
    };
    let width = ui.available_width();
    ui.allocate_ui(egui::vec2(width, list_h), |ui| {
        ui.set_min_height(list_h);
        tree::show(ui, session, out);
    });
    if session.model.is_some() {
        // 低い画面では下の欄が入りきらないことがある。状態欄に重ならないよう、残りの高さの中で
        // 縦にスクロールさせる。続きがあると分かるように、入りきらないときは棒を出したままにする
        // （入りきるときは出ない）。
        show_scroll_handle(ui);
        egui::ScrollArea::vertical()
            .id_salt("parts.below")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if compact {
                    ui.spacing_mut().item_spacing.y = 0.0;
                }
                separator(ui);
                inspector::show(ui, &inspector_input(session), out);
                if let Some(view) = dims.as_ref() {
                    separator(ui);
                    // 「床に置く」は「寸法」の見出しの行の右に重ねる（高さを足さない）。
                    let top_right = egui::pos2(ui.max_rect().right() - 8.0, ui.cursor().min.y);
                    dims::show(ui, view, out);
                    let input = align_input(session);
                    align::floor_button(ui, top_right, &input, out);
                    // 「そろえる」は、複数を選んでいる間だけ。数値の欄が出ない分の場所に収まる。
                    if input.picked > 1 {
                        separator(ui);
                        align::show(ui, &input, out);
                    }
                }
                if let Some(view) = &color {
                    separator(ui);
                    ui.push_id(session.review_generation(), |ui| color::show(ui, view, out));
                }
                if let Some(view) = &texture {
                    separator(ui);
                    ui.push_id(session.review_generation(), |ui| {
                        texture::show(ui, view, out)
                    });
                }
                if measuring(session) {
                    separator(ui);
                    measure_panel::show_with(
                        ui,
                        &measure_panel_input(session),
                        &measure_figure(session),
                        out,
                    );
                }
            });
    }
}

/// 「そろえる」と「床に置く」の入力。
pub fn align_input(session: &Session) -> align::AlignInput {
    align::AlignInput {
        picked: session.picked_count(),
        roots: session.selection_roots().len(),
        locked: session.edits_locked(),
    }
}

fn measuring(session: &Session) -> bool {
    session.model.is_some() && session.tool == model_reviewer_core::gizmo::Tool::Measure
}

/// 「計測」に空ける高さ（見出し、種類のボタン、説明の1行、距離・3つの差・2点の種類の6行）。
/// 円は行が1つ多い（直径・中心の3つ・3点の種類の7行）。
fn measure_height(session: &Session) -> f32 {
    use model_reviewer_core::measure::MeasureMode;
    if !measuring(session) {
        return 0.0;
    }
    let rows = match session.measurement.mode {
        MeasureMode::Circle => 22.0,
        _ => 0.0,
    };
    196.0 + measure_panel::MODE_HEIGHT + 6.0 + rows
}

/// 「計測」の入力。距離と差は、変形中なら動かしている部品と一緒に動いた値（3Dの線と同じ）。
pub fn measure_panel_input(session: &Session) -> measure_panel::MeasurePanelInput {
    let worlds = viewport::measure_worlds(session);
    let points = [session.measurement.first, session.measurement.second]
        .iter()
        .filter(|point| point.is_some())
        .count() as u8;
    let (distance, delta) = match worlds {
        [Some(a), Some(b)] => (Some(a.distance(b)), Some(b - a)),
        _ => (None, None),
    };
    measure_panel::MeasurePanelInput {
        distance,
        delta,
        points,
        kinds: session.measurement.kinds,
        units: session.units,
    }
}

/// 「計測」の種類と、角度・円の分。値は、変形中なら動かしている部品と一緒に動いた値。
pub fn measure_figure(session: &Session) -> measure_panel::MeasureFigure {
    use model_reviewer_core::measure::{MeasureMode, angle_deg, circle_through};
    let measurement = &session.measurement;
    let mode = measurement.mode;
    let three = match viewport::figure_worlds(session) {
        [Some(a), Some(b), Some(c)] => Some((a, b, c)),
        _ => None,
    };
    measure_panel::MeasureFigure {
        mode,
        points: measurement.placed().len() as u8,
        third_kind: measurement.third.map(|(_, kind)| kind).unwrap_or_default(),
        angle: three
            .filter(|_| mode == MeasureMode::Angle)
            .map(|(a, b, c)| angle_deg(a, b, c)),
        circle: three
            .filter(|_| mode == MeasureMode::Circle)
            .map(|(a, b, c)| circle_through(a, b, c)),
    }
}

/// 「寸法」に空ける高さ。見出しと外形の3行に、読み込んだ部品は説明の1行（狭い幅では2行に
/// 折り返す）、足した図形は欄の行と理由の1行を足す。
pub fn dims_height(view: Option<&crate::session::DimsView>) -> f32 {
    let Some(view) = view else {
        return 0.0;
    };
    let head = 8.0 + 20.0 + 3.0 * 22.0;
    let tail = match view.shape {
        Some(shape) if shape.dims.is_some() && shape.blocked.is_none() => {
            dims::fields_of(shape.spec.kind).len() as f32 * 30.0 + 22.0
        }
        _ => 44.0,
    };
    head + tail
}

/// 一覧の下に空ける高さ（「変形」の見出しと、軸の名前・位置・回転・大きさの4行）。
fn transform_height(session: &Session) -> f32 {
    if session.model.is_some() { 172.0 } else { 0.0 }
}

/// 「変形」の欄の入力。選択が無い・読み込み中・分けられない行列なら、押せない理由を渡す。
pub fn inspector_input(session: &Session) -> inspector::InspectorInput {
    use model_reviewer_core::gizmo::decompose;
    use model_reviewer_core::scene::SceneRead;
    let doc_rev = session.history.doc_rev();
    let node = session
        .selection
        .zip(session.doc.as_ref())
        .filter(|(id, doc)| (id.0 as usize) < doc.node_count())
        .and_then(|(id, doc)| doc.node(id));
    let Some(node) = node else {
        return inspector::InspectorInput {
            node: None,
            value: inspector::InspectorValue::Disabled(String::new()),
            doc_rev,
        };
    };
    // 複数を選んでいる間は、数値の欄の代わりに数を出す（移動・回転・拡大はハンドルとキーで行う）。
    let count = session.picked_count();
    if count > 1 {
        return inspector::InspectorInput {
            node: Some(node.key),
            value: inspector::InspectorValue::Disabled(format!(
                "{} 個を選択",
                status::grouped(count as u64)
            )),
            doc_rev,
        };
    }
    // 編集できない理由そのものは状態欄に出る。ここは欄が押せないことだけを短く伝える。
    let value = if session.is_exporting() {
        inspector::InspectorValue::Disabled(LOCKED_EXPORT.to_owned())
    } else if session.edits_locked() {
        inspector::InspectorValue::Disabled(LOCKED.to_owned())
    } else {
        match decompose(&node.local) {
            Some(trs) => inspector::InspectorValue::Editable(trs),
            None => inspector::InspectorValue::Disabled(SKEWED.to_owned()),
        }
    };
    inspector::InspectorInput {
        node: Some(node.key),
        value,
        doc_rev,
    }
}

/// 読み込み中に「変形」の欄を押せない理由。
pub const LOCKED: &str = "読み込みが終わると数値を変えられます";

/// 書き出し中に「変形」の欄を押せない理由。
pub const LOCKED_EXPORT: &str = "書き出しが終わると数値を変えられます";

/// 位置・回転・大きさに分けられない部品の理由（要件7.4）。
pub const SKEWED: &str = "傾いた拡大を含むため数値では変えられません。ハンドルでは動かせます";

/// このフレームのクリック（主ボタンを離した入力）に付いていた修飾キー。離した入力そのものの値を
/// 読む。フレームの終わりの修飾キーの状態は、同じフレームに押下・離す・修飾キーを離す、が続けて
/// 届くと（自動操作や速い操作）、クリックのときの値と違うことがある。
pub(crate) fn click_modifiers(ui: &egui::Ui) -> egui::Modifiers {
    ui.input(|input| {
        input
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                    ..
                } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or(input.modifiers)
    })
}

pub fn reg(name: &str, response: &egui::Response) {
    let rect = response.rect;
    response.ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<WidgetFrame>(egui::Id::NULL)
            .push(WidgetEntry {
                name: name.to_owned(),
                min: [rect.min.x, rect.min.y],
                max: [rect.max.x, rect.max.y],
            });
    });
}

fn begin_widgets(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::NULL, WidgetFrame::default()));
}

fn sync_panel(now: bool, was: bool, panel: PanelKind, out: &mut Vec<Command>) {
    if now != was {
        out.push(Command::SetPanel { panel, open: now });
    }
}

fn pixel_size(logical: egui::Vec2, pixels_per_point: f32) -> [u32; 2] {
    [
        to_px(logical.x, pixels_per_point),
        to_px(logical.y, pixels_per_point),
    ]
}

fn to_px(logical: f32, pixels_per_point: f32) -> u32 {
    let value = logical * pixels_per_point;
    if value.is_finite() && value > 0.0 {
        let rounded = value.round();
        if rounded >= u32::MAX as f32 {
            u32::MAX
        } else {
            rounded as u32
        }
    } else {
        1
    }
}

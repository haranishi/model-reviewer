//! 右のパネルの「計測」。距離・軸ごとの差・2点の種類を表示の単位で出し、「消す」で
//! `ClearMeasure` を積む。入力用の構造体だけで動く。

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use model_reviewer::automation::WidgetFrame;
use model_reviewer::command::{Command, UnitLabel};
use model_reviewer::ui::ids;
use model_reviewer::ui::measure_panel::{
    self, CIRCLE_NO_POINTS, CIRCLE_NOTE, MeasureFigure, MeasurePanelInput, NO_POINTS, ONE_POINT,
    figure_rows, format_angle, guide, kind_name, mode_name, reason, rows,
};
use model_reviewer_core::measure::{Circle, MeasureError, MeasureMode};
use model_reviewer_core::snap::SnapKind;
use model_reviewer_core::units::Units;

struct Probe {
    input: MeasurePanelInput,
    out: Vec<Command>,
}

fn two_points(units: Units) -> MeasurePanelInput {
    MeasurePanelInput {
        distance: Some(2.5),
        delta: Some(Vec3::new(0.5, -2.0, 1024.0)),
        points: 2,
        kinds: [SnapKind::Vertex, SnapKind::Edge],
        units,
    }
}

fn harness(input: MeasurePanelInput) -> Harness<'static, Probe> {
    Harness::builder()
        .with_size(egui::vec2(280.0, 240.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, probe: &mut Probe| {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::NULL, WidgetFrame::default()));
                let mut out = Vec::new();
                measure_panel::show(ui, &probe.input, &mut out);
                probe.out.extend(out);
            },
            Probe {
                input,
                out: Vec::new(),
            },
        )
}

fn widget(harness: &Harness<'static, Probe>, name: &str) -> egui::Rect {
    let frame = harness
        .ctx
        .data(|data| data.get_temp::<WidgetFrame>(egui::Id::NULL))
        .unwrap_or_default();
    let entry = frame
        .entries()
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} が登録されていない"));
    egui::Rect::from_min_max(entry.min.into(), entry.max.into())
}

fn click(harness: &mut Harness<'static, Probe>, name: &str) -> Vec<Command> {
    harness.state_mut().out.clear();
    let pos = widget(harness, name).center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.step();
    std::mem::take(&mut harness.state_mut().out)
}

#[test]
fn kinds_have_japanese_names() {
    assert_eq!(kind_name(SnapKind::Vertex), "頂点");
    assert_eq!(kind_name(SnapKind::Edge), "辺");
    assert_eq!(kind_name(SnapKind::Face), "面");
}

#[test]
fn rows_show_distance_signed_deltas_and_kinds_with_six_digits() {
    let rows = rows(&two_points(Units::default()));
    assert_eq!(
        rows,
        vec![
            ("距離", "2.50000 m".to_owned()),
            ("ΔX", "0.500000 m".to_owned()),
            ("ΔY", "-2.00000 m".to_owned()),
            ("ΔZ", "1024.00 m".to_owned()),
            ("1点目", "頂点".to_owned()),
            ("2点目", "辺".to_owned()),
        ]
    );
    // 表示の単位を mm にすると換算される（数値は2進で正確に表せる値）。
    let mm = Units {
        source: UnitLabel::M,
        display: Some(UnitLabel::Mm),
    };
    let rows_mm = measure_panel::rows(&two_points(mm));
    assert_eq!(rows_mm[0], ("距離", "2500.00 mm".to_owned()));
    assert_eq!(rows_mm[1], ("ΔX", "500.000 mm".to_owned()));
}

#[test]
fn missing_or_non_finite_values_show_a_dash() {
    let input = MeasurePanelInput {
        distance: Some(f32::NAN),
        delta: None,
        ..two_points(Units::default())
    };
    let rows = rows(&input);
    for (name, value) in &rows[..4] {
        assert_eq!(value, "— m", "{name}");
    }
    let one = MeasurePanelInput {
        distance: None,
        delta: None,
        points: 1,
        kinds: [SnapKind::Face, SnapKind::Face],
        units: Units::default(),
    };
    assert_eq!(measure_panel::rows(&one), vec![("1点目", "面".to_owned())]);
}

#[test]
fn the_panel_shows_values_and_clear_emits_clear_measure() {
    let mut harness = harness(two_points(Units::default()));
    harness.step();
    for label in [
        "計測",
        "距離",
        "2.50000 m",
        "ΔX",
        "ΔY",
        "-2.00000 m",
        "ΔZ",
        "1点目",
        "頂点",
        "2点目",
        "辺",
    ] {
        harness.get_by_label(label);
    }
    assert!(harness.state().out.is_empty(), "見るだけでは何も積まない");
    assert!(widget(&harness, ids::MEASURE_CLEAR).height() >= 24.0);
    assert_eq!(
        click(&mut harness, ids::MEASURE_CLEAR),
        vec![Command::ClearMeasure]
    );
}

#[test]
fn without_points_the_panel_explains_and_clear_is_disabled() {
    let mut harness = harness(MeasurePanelInput {
        distance: None,
        delta: None,
        points: 0,
        kinds: [SnapKind::Face; 2],
        units: Units::default(),
    });
    harness.step();
    harness.get_by_label(NO_POINTS);
    assert!(harness.get_by_label("消す").accesskit_node().is_disabled());
    assert!(click(&mut harness, ids::MEASURE_CLEAR).is_empty());

    harness.state_mut().input = MeasurePanelInput {
        points: 1,
        ..harness.state().input
    };
    harness.step();
    harness.get_by_label(ONE_POINT);
    assert_eq!(
        click(&mut harness, ids::MEASURE_CLEAR),
        vec![Command::ClearMeasure]
    );
}

// ---- 段階A：種類のボタンと、角度・円 ----

struct FigureProbe {
    input: MeasurePanelInput,
    figure: MeasureFigure,
    out: Vec<Command>,
}

fn figure_harness(figure: MeasureFigure) -> Harness<'static, FigureProbe> {
    Harness::builder()
        .with_size(egui::vec2(280.0, 300.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            model_reviewer::fonts::install(ctx);
            model_reviewer::theme::install(ctx);
        })
        .build_ui_state(
            |ui, probe: &mut FigureProbe| {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::NULL, WidgetFrame::default()));
                let mut out = Vec::new();
                measure_panel::show_with(ui, &probe.input, &probe.figure, &mut out);
                probe.out.extend(out);
            },
            FigureProbe {
                input: MeasurePanelInput {
                    distance: None,
                    delta: None,
                    points: 2,
                    kinds: [SnapKind::Vertex, SnapKind::Edge],
                    units: Units::default(),
                },
                figure,
                out: Vec::new(),
            },
        )
}

fn figure_click(harness: &mut Harness<'static, FigureProbe>, name: &str) -> Vec<Command> {
    harness.state_mut().out.clear();
    let frame = harness
        .ctx
        .data(|data| data.get_temp::<WidgetFrame>(egui::Id::NULL))
        .unwrap_or_default();
    let entry = frame
        .entries()
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} が登録されていない"));
    let pos = egui::Rect::from_min_max(entry.min.into(), entry.max.into()).center();
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.step();
    std::mem::take(&mut harness.state_mut().out)
}

fn circle() -> Circle {
    Circle {
        center: Vec3::new(1.0, -2.0, 0.25),
        diameter: 0.5,
        normal: Vec3::Y,
    }
}

#[test]
fn mode_buttons_push_the_mode_and_the_current_one_pushes_nothing() {
    // 距離だけの入口（`show`）にも種類のボタンが出て、「距離」が選ばれた形になる。
    let mut plain = harness(two_points(Units::default()));
    plain.step();
    assert!(click(&mut plain, ids::MEASURE_MODE_DISTANCE).is_empty());
    assert_eq!(
        click(&mut plain, ids::MEASURE_MODE_ANGLE),
        vec![Command::SetMeasureMode(MeasureMode::Angle)]
    );
    assert_eq!(
        click(&mut plain, ids::MEASURE_MODE_CIRCLE),
        vec![Command::SetMeasureMode(MeasureMode::Circle)]
    );
    // 距離の行は今までと同じ。
    plain.get_by_label("距離");
    plain.get_by_label("2.50000 m");

    let mut harness = figure_harness(MeasureFigure {
        mode: MeasureMode::Circle,
        ..MeasureFigure::default()
    });
    harness.step();
    harness.get_by_label(CIRCLE_NO_POINTS);
    assert!(figure_click(&mut harness, ids::MEASURE_MODE_CIRCLE).is_empty());
    assert_eq!(
        figure_click(&mut harness, ids::MEASURE_MODE_DISTANCE),
        vec![Command::SetMeasureMode(MeasureMode::Distance)]
    );
    assert!(figure_click(&mut harness, ids::MEASURE_CLEAR).is_empty());
    for (mode, name) in [
        (MeasureMode::Distance, "距離"),
        (MeasureMode::Angle, "角度"),
        (MeasureMode::Circle, "円"),
    ] {
        assert_eq!(mode_name(mode), name);
    }
}

#[test]
fn angle_shows_two_decimals_and_circle_shows_diameter_center_and_the_note() {
    let input = two_points(Units::default());
    let angle = MeasureFigure {
        mode: MeasureMode::Angle,
        points: 3,
        third_kind: SnapKind::Face,
        angle: Some(Ok(90.0)),
        circle: None,
    };
    assert_eq!(format_angle(90.0), "90.00°");
    assert_eq!(format_angle(59.996), "60.00°");
    assert_eq!(format_angle(f32::NAN), "—");
    assert_eq!(
        figure_rows(&input, &angle),
        vec![
            ("角度", "90.00°".to_owned()),
            ("1点目", "頂点".to_owned()),
            ("2点目", "辺".to_owned()),
            ("3点目", "面".to_owned()),
        ]
    );
    assert_eq!(guide(&input, &angle), None);
    assert_eq!(reason(&angle), None);

    // 円は表示の単位で出す（値は m、表示は mm）。
    let mm = Units {
        source: UnitLabel::M,
        display: Some(UnitLabel::Mm),
    };
    let ring = MeasureFigure {
        mode: MeasureMode::Circle,
        points: 3,
        third_kind: SnapKind::Vertex,
        angle: None,
        circle: Some(Ok(circle())),
    };
    assert_eq!(
        figure_rows(&two_points(mm), &ring)[..4],
        [
            ("直径", "500.000 mm".to_owned()),
            ("中心 X", "1000.00 mm".to_owned()),
            ("中心 Y", "-2000.00 mm".to_owned()),
            ("中心 Z", "250.000 mm".to_owned()),
        ]
    );
    let mut harness = figure_harness(ring);
    harness.step();
    harness.get_by_label("直径");
    harness.get_by_label(CIRCLE_NOTE);
    harness.get_by_label("3点目");
    assert_eq!(
        figure_click(&mut harness, ids::MEASURE_CLEAR),
        vec![Command::ClearMeasure]
    );
    // 距離の入力は、角度と円の間は使わない（距離の行を出さない）。
    assert!(harness.query_by_label("ΔX").is_none());
}

#[test]
fn missing_points_are_counted_and_degenerate_points_show_the_reason() {
    let input = two_points(Units::default());
    for mode in [MeasureMode::Angle, MeasureMode::Circle] {
        let with = |points: u8| MeasureFigure {
            mode,
            points,
            ..MeasureFigure::default()
        };
        let first = guide(&input, &with(0)).unwrap();
        assert!(first.contains("3回クリック"), "{first}");
        assert_eq!(
            guide(&input, &with(1)).as_deref(),
            Some("あと2点をクリックしてください")
        );
        assert_eq!(
            guide(&input, &with(2)).as_deref(),
            Some("あと1点をクリックしてください")
        );
        // 点が足りない間は、値の行を出さず、置いた点の種類だけを出す。
        assert_eq!(figure_rows(&input, &with(2)).len(), 2);
    }
    assert_eq!(guide(&input, &MeasureFigure::default()), None);
    for (error, text) in [
        (MeasureError::Collinear, "3点が一直線に並んでいます"),
        (MeasureError::SamePlace, "同じ場所が2回選ばれています"),
    ] {
        let angle = MeasureFigure {
            mode: MeasureMode::Angle,
            points: 3,
            angle: Some(Err(error)),
            ..MeasureFigure::default()
        };
        let ring = MeasureFigure {
            mode: MeasureMode::Circle,
            points: 3,
            circle: Some(Err(error)),
            ..MeasureFigure::default()
        };
        assert_eq!(reason(&angle), Some(text));
        assert_eq!(reason(&ring), Some(text));
        // 値の行は出さない（0や架空の数を出さない）。点の種類の3行だけ。
        assert_eq!(figure_rows(&input, &angle).len(), 3);
        assert_eq!(figure_rows(&input, &ring).len(), 3);
        let mut harness = figure_harness(ring);
        harness.step();
        harness.get_by_label(text);
        assert!(harness.query_by_label("直径").is_none());
        assert!(harness.query_by_label(CIRCLE_NOTE).is_none());
    }
}

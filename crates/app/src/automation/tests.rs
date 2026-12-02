//! 自動操作の試験。公開の入口と非公開の読み取り・比較を、親モジュール経由で呼ぶ。

use super::script::{is_plain_relative, load_script};
use super::state::{numbers_match, state_value_for, values_match};
use super::{Automation, Op, WidgetEntry, WidgetFrame, view_to_screen};
use crate as app;
use crate::command::parse_args;
use crate::loader::LoadPhase;
use crate::session::Session;
use crate::ui::ids;
use serde_json::{Number, json};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

#[path = "../../tests/support/texture_stream.rs"]
mod texture_stream;
use texture_stream::{CountingImages, until};

fn open_texture_case(s: &mut Session, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = scratch(name);
    let file = dir.join("model.glb");
    fs::write(&file, bytes).unwrap();
    s.apply(crate::Command::OpenModel(file));
    dir
}

#[test]
fn dump_state_has_textures() {
    let mut s = Session::default();
    let file = model_reviewer_testdata::textured_scene_glb(2, 128, 2);
    let launch = parse_args(["app"]).unwrap();
    s.configure_textures(&launch, Some(64));
    let dir = open_texture_case(&mut s, "dump-textures", &file);
    CountingImages::default().finish(&mut s);
    s.apply(crate::Command::SetTexturesShown(false));
    assert_eq!(s.textures.warning_count(), 1);
    assert_eq!(
        s.textures
            .warnings(launch.texture_budget_mib)
            .collect::<Vec<_>>(),
        ["画像 2 枚を縮小して表示しています（上限 512 MiB）"]
    );
    assert_eq!(
        super::state::state_value(&s)["textures"],
        json!({
            "total": 2, "displayed": 2, "shrunk": 2, "failed": 0,
            "bytes": 2 * model_reviewer_core::texture::chain_bytes([64, 64]), "shown": false,
        })
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_idle_waits_for_textures() {
    let mut s = Session::default();
    let file = model_reviewer_testdata::textured_quad_glb(&Default::default());
    let dir = open_texture_case(&mut s, "idle-textures", &file);
    until(|| {
        s.poll_loader();
        s.textures.total == 1
    });
    assert!(s.pick_index.is_some() && !s.is_loading());
    assert_eq!(super::idle_error(&s, false), Ok(false));
    let mut sink = CountingImages::default();
    until(|| {
        s.poll_images(&mut sink, 4);
        s.textures.bytes == 4
    });
    // 1枚を取った後に来るイベントは TexturesDone。GPU 側にはまだ残っている。
    until(|| s.poll_loader());
    assert_eq!(super::idle_error(&s, false), Ok(false));
    sink.finish(&mut s);
    assert_eq!(super::idle_error(&s, false), Ok(true));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_idle_ends_without_plan() {
    use model_reviewer_testdata::{broken_glb, inputs, textured_scene_glb};
    for (file, flags, fails) in [
        (inputs::triangle(), vec!["app"], false),
        (
            textured_scene_glb(1, 8, 1),
            vec!["app", "--no-textures"],
            false,
        ),
        (broken_glb(), vec!["app"], true),
    ] {
        let mut s = Session::default();
        s.configure_textures(&parse_args(flags).unwrap(), Some(4096));
        let dir = open_texture_case(&mut s, "idle-no-plan", &file);
        assert!(s.textures_busy());
        let mut sink = CountingImages::default();
        sink.finish(&mut s);
        assert_eq!(s.textures.total, 0);
        assert!(sink.started.is_empty());
        let result = super::idle_error(&s, false);
        if fails {
            assert!(result.is_err());
        } else {
            assert_eq!(result, Ok(true));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn wait_idle_reports_paste_failure_and_recovers() {
    let mut session = Session::default();
    let dir = open_texture_case(
        &mut session,
        "idle-paste-error",
        &model_reviewer_testdata::sample_glb(),
    );
    let mut sink = CountingImages::default();
    sink.finish(&mut session);
    session.apply(crate::Command::Select(Some(
        model_reviewer_core::scene::NodeId(3),
    )));
    let path = dir.join("image.png");
    fs::write(&path, b"broken").unwrap();
    session.apply(crate::Command::PasteTexture(path.clone()));
    assert_eq!(super::idle_error(&session, false), Ok(false));
    sink.finish(&mut session);
    assert_eq!(
        super::idle_error(&session, false),
        Err("PNG か JPEG の画像を選んでください".into())
    );
    fs::write(&path, model_reviewer_testdata::jpeg_8x8()).unwrap();
    session.apply(crate::Command::PasteTexture(path));
    sink.finish(&mut session);
    assert_eq!(super::idle_error(&session, false), Ok(true));
    assert_eq!(session.textures.displayed(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_idle_ends_when_images_are_skipped_or_fail() {
    use model_reviewer_testdata::{rich_glb, textured_scene_glb};
    let valid = textured_scene_glb(1, 128, 1);
    let mut broken_pixels = valid.clone();
    let end = broken_pixels
        .windows(4)
        .rposition(|w| w == b"IEND")
        .unwrap();
    broken_pixels[end] = b'X';
    for (file, budget, reason) in [
        (valid, "0", "上限"),
        (rich_glb(), "1", "画像を読めません"),
        (broken_pixels, "1", "画像を読めません"),
    ] {
        let mut s = Session::default();
        let launch = parse_args(["app", "--texture-budget-mib", budget]).unwrap();
        s.configure_textures(&launch, Some(4096));
        let dir = open_texture_case(&mut s, "idle-texture-errors", &file);
        CountingImages::default().finish(&mut s);
        assert_eq!(super::idle_error(&s, false), Ok(true));
        assert_eq!(
            (s.textures.done, s.textures.displayed(), s.textures.bytes),
            (1, 0, 0)
        );
        assert_eq!(s.textures.failed.len(), 1);
        assert!(s.textures.failed[0].1.contains(reason));
        assert_eq!(super::state::state_value(&s)["textures"]["failed"], 1);
        assert_eq!(s.textures.warning_count(), 1);
        assert!(
            s.textures
                .warnings(launch.texture_budget_mib)
                .next()
                .unwrap()
                .contains(reason)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn textures_arrive_after_geometry_upload_is_done() {
    let mut s = Session::default();
    s.enable_gpu_upload();
    let file = model_reviewer_testdata::textured_quad_glb(&Default::default());
    let dir = open_texture_case(&mut s, "geometry-before-textures", &file);
    until(|| {
        s.poll_loader();
        s.has_incoming()
    });
    let mut sink = CountingImages::default();
    assert!(!s.poll_images(&mut sink, 65536));
    s.commit_pending(true);
    until(|| {
        s.poll_loader();
        s.pick_index.is_some()
    });
    assert_eq!(s.textures.total, 0);
    assert_eq!(super::idle_error(&s, false), Ok(false));
    s.note_presented();
    s.allow_first_image();
    let _ = s.take_scene_dirty();
    until(|| {
        s.poll_loader();
        s.textures.total == 1
    });
    s.observe_texture_memory(Some(80));
    assert!(s.poll_images(&mut sink, 0));
    assert!(sink.started.is_empty());
    until(|| {
        assert!(s.poll_images(&mut sink, 4));
        s.textures.bytes == 4
    });
    assert!(s.poll_images(&mut sink, 0));
    assert_eq!(s.textures.bytes, 4);
    assert!(!s.take_scene_dirty().any());
    s.observe_texture_memory(Some(100));
    s.observe_texture_memory(Some(90));
    assert!(s.poll_images(&mut sink, 65536));
    let dirty = s.take_scene_dirty();
    assert!(dirty.display && !dirty.instances && !dirty.model);
    sink.finish(&mut s);
    assert_eq!(super::idle_error(&s, false), Ok(true));
    assert!(s.metrics.texture_present.unwrap() >= s.metrics.first_present.unwrap());
    assert_eq!(s.metrics.texture_peak_mem, Some(100));
    let metrics = crate::metrics::report_value(&s.metrics);
    assert!(metrics["texture_present_ms"]["value"].is_number());
    assert_eq!(metrics["texture_peak_mem"]["value"], 100);
    assert!(!s.poll_images(&mut sink, 65536));
    let opening_time = s.metrics.texture_present;
    let paste = dir.join("new.jpg");
    fs::write(&paste, model_reviewer_testdata::jpeg_8x8()).unwrap();
    s.apply(crate::Command::Select(Some(
        model_reviewer_core::scene::NodeId(0),
    )));
    s.apply(crate::Command::PasteTexture(paste));
    s.observe_texture_memory(Some(200));
    sink.finish(&mut s);
    assert_eq!(s.textures.displayed(), 2);
    assert_eq!(s.metrics.texture_present, opening_time);
    assert_eq!(s.metrics.texture_peak_mem, Some(100));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_plain_relative_paths_are_accepted() {
    assert!(is_plain_relative("a.glb"));
    assert!(is_plain_relative("../assets/a.glb"));
    assert!(!is_plain_relative(""));
    assert!(!is_plain_relative("/tmp/a.glb"));
    #[cfg(windows)]
    for path in [r"C:\a.glb", "C:a.glb", r"\a.glb", r"\\server\share\a.glb"] {
        assert!(!is_plain_relative(path), "{path}");
    }
}

/// 終了コードはプロセス全体で1つなので、書くテストは同時に走らせない。
fn exit_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("model-reviewer-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn existing_automation_scripts_parse() {
    let out = scratch("all-scripts");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e");
    let mut count = 0;
    for entry in fs::read_dir(scripts).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "json") {
            load_script(&path, &out).unwrap_or_else(|err| panic!("{path:?}: {err}"));
            count += 1;
        }
    }
    assert!(count > 0);
    fs::remove_dir_all(out).unwrap();
}

#[test]
fn shortcut_and_keymove_scripts_parse() {
    let out = scratch("keys-parse");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e");
    for name in ["keys-1.json", "keys-2.json", "keymove-1.json"] {
        load_script(&scripts.join(name), &out).unwrap_or_else(|err| panic!("{name}: {err}"));
    }
    fs::remove_dir_all(out).unwrap();
}

#[test]
fn color_and_desk_scripts_parse() {
    let out = scratch("color-parse");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e");
    load_script(&scripts.join("color-1.json"), &out).unwrap();
    let desk = load_script(&scripts.join("desk-1.json"), &out).unwrap();
    let parts = desk
        .steps
        .iter()
        .filter(|step| match &step.op {
            Op::ClickWidget { name, .. } => name.starts_with("shape."),
            Op::Key {
                key: egui::Key::D,
                modifiers,
            } => modifiers.command,
            _ => false,
        })
        .count();
    assert_eq!(parts, 29);
    fs::remove_dir_all(out).unwrap();
}

/// 状態は、基準の部品（`selection`）と、選んだ部品の全部（`selected`）と、部品ごとの親を出す。
#[test]
fn dump_state_has_selected() {
    use super::state::state_value;
    use crate::command::Command;
    use model_reviewer_core::review::ReviewState;
    use model_reviewer_core::scene::NodeId;
    let mut session = Session::default();
    assert_eq!(state_value(&session)["selected"], json!([]));
    let model = model_reviewer_gltf::load_glb(&model_reviewer_testdata::sample_glb()).unwrap();
    session.review = Some(ReviewState::new(&model));
    session.set_model(std::sync::Arc::new(model));
    session.apply(Command::Select(Some(NodeId(9))));
    let single = state_value(&session);
    // 1個のときの `selection` は今までどおり。`selected` はその1個。
    assert_eq!(single["selection"], 9);
    assert_eq!(single["selected"], json!([9]));
    assert_eq!(single["selection_dims"]["count"], 1);
    assert_eq!(single["nodes"][0]["parent"], json!(null));
    assert_eq!(single["nodes"][3]["parent"], 2);
    assert_eq!(single["nodes"][10]["parent"], 9);
    session.apply(Command::SelectToggle(NodeId(3)));
    session.apply(Command::SelectToggle(NodeId(11)));
    let many = state_value(&session);
    // 基準は最後に選んだ部品。`selected` は昇順。
    assert_eq!(many["selection"], 11);
    assert_eq!(many["selected"], json!([3, 9, 11]));
    assert_eq!(many["selection_dims"]["count"], 3);
    assert!(many["selection_dims"]["dims"].is_null());
}

#[test]
fn selection_color_keeps_the_number_and_samples_eight_linear_colors() {
    use super::state::state_value;
    use crate::command::Command;
    use model_reviewer_core::review::ReviewState;
    use model_reviewer_core::scene::{NodeId, SceneRead};
    let mut session = Session::default();
    assert!(state_value(&session)["selection_color"].is_null());
    let model = model_reviewer_gltf::load_glb(&model_reviewer_testdata::sample_glb()).unwrap();
    session.review = Some(ReviewState::new(&model));
    session.set_model(std::sync::Arc::new(model));
    session.apply(Command::Select(Some(NodeId(0))));
    let root = state_value(&session);
    assert_eq!(root["selection"], 0);
    let linear = session
        .doc
        .as_ref()
        .unwrap()
        .subtree_colors(model_reviewer_core::doc::NodeKey(0))
        .unwrap();
    assert!(linear.len() > 8);
    assert_eq!(
        root["selection_color"],
        json!({ "state": "mixed", "srgb": null, "linear": &linear[..8] })
    );
    session.apply(Command::Select(Some(NodeId(3))));
    session.apply(Command::SetColor([0.0, 1.0, 0.0]));
    assert_eq!(
        state_value(&session)["selection_color"],
        json!({
            "state": "one", "srgb": "00FF00", "linear": [[0.0, 1.0, 0.0, 1.0]]
        })
    );

    let rich = model_reviewer_gltf::load_glb(&model_reviewer_testdata::rich_glb()).unwrap();
    let empty = rich
        .find_file_index(model_reviewer_testdata::rich::JOINT)
        .unwrap();
    session.set_model(std::sync::Arc::new(rich));
    session.apply(Command::Select(Some(empty)));
    assert_eq!(
        state_value(&session)["selection_color"],
        json!({ "state": "none", "srgb": null, "linear": [] })
    );
}

#[test]
fn state_includes_bindings_window_and_numeric_entry() {
    use super::state::{comparable, state_value};
    use crate::command::{Axis, Command, KeyInput, ShapeKind};
    use crate::keymap::{Action, Chord};
    let mut s = Session::default();
    s.apply(Command::SetKeysOpen(true));
    s.apply(Command::BeginKeyCapture(Action::ToolRotate));
    assert_eq!(state_value(&s)["keys"]["window"]["capture"], "tool.rotate");
    s.apply(Command::CaptureKey(Chord::parse("G")));
    assert_eq!(state_value(&s)["keys"]["window"]["conflict"], "tool.move");
    s.apply(Command::ResolveKeyConflict { replace: true });
    assert_eq!(
        state_value(&s)["keys"],
        json!({
            "source":"default", "saved":false, "changed":{"tool.move":null, "tool.rotate":"G"},
            "window":{"open":true, "capture":null,"conflict":null}
        })
    );
    s.apply(Command::SetKeysOpen(false));
    s.apply(Command::NewDocument);
    s.apply(Command::AddShape(ShapeKind::Cube));
    s.apply(Command::BeginKeyTransform(Axis::Z));
    s.apply(Command::KeyTransformInput(KeyInput::Char('-')));
    let actual = state_value(&s);
    assert_eq!(
        actual["transform"]["key_entry"],
        json!({"axis":"z","text":"-"})
    );
    let mut restored = actual.clone();
    restored["keys"]["source"] = json!("file");
    restored["keys"]["saved"] = json!(true);
    restored["history"] = json!({});
    assert_eq!(comparable(actual.clone()), comparable(restored.clone()));
    restored["keys"]["changed"] = json!({});
    assert_ne!(comparable(actual), comparable(restored));
    s.apply(Command::CancelTransform);
    assert!(state_value(&s)["transform"]["key_entry"].is_null());
}

/// `click_widget` は修飾キーを受け取る（一覧の行の Shift・Cmd とクリック）。省略すると今と同じ。
#[test]
fn click_widget_takes_modifiers() {
    let dir = scratch("click-modifiers");
    let script = dir.join("steps.json");
    let steps = json!({"steps": [
        {"op": "click_widget", "name": "parts.row.3"},
        {"op": "click_widget", "name": "parts.row.5", "modifiers": ["shift"]},
        {"op": "click_widget", "name": "parts.row.9", "modifiers": ["command"]},
    ]});
    fs::write(&script, steps.to_string()).unwrap();
    let run = load_script(&script, &dir.join("out")).unwrap();
    let modifiers: Vec<egui::Modifiers> = run
        .steps
        .iter()
        .map(|step| match &step.op {
            Op::ClickWidget { modifiers, .. } => *modifiers,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(modifiers[0], egui::Modifiers::NONE);
    assert!(modifiers[1].shift && !modifiers[1].command);
    assert!(modifiers[2].command && !modifiers[2].shift);
    // 押す・離すの両方の入力に修飾キーが付く。
    let events = super::click_events(
        egui::pos2(4.0, 5.0),
        egui::PointerButton::Primary,
        modifiers[1],
    );
    let on_buttons = events
        .iter()
        .filter(|event| {
            matches!(event, egui::Event::PointerButton { modifiers, .. } if modifiers.shift)
        })
        .count();
    assert_eq!(on_buttons, 2);
    fs::write(
        &script,
        r#"{"steps":[{"op":"click_widget","name":"a","modifiers":["hyper"]}]}"#,
    )
    .unwrap();
    assert!(load_script(&script, &dir.join("out")).is_err());
    fs::remove_dir_all(dir).unwrap();
}

/// `drag_widget` は、動かす量（`delta`）の代わりに、行き先の部品の名前（`to`）を受け取る
/// （一覧の行から行へ）。どちらか1つを書く。
#[test]
fn drag_widget_takes_a_target() {
    let dir = scratch("drag-target");
    let script = dir.join("steps.json");
    let steps = json!({"steps": [
        {"op": "drag_widget", "name": "parts.row.3", "to": "parts.row.9", "frames": 8},
        {"op": "drag_widget", "name": "parts.row.3", "to": "parts.top"},
        {"op": "drag_widget", "name": "gizmo.move.x", "delta": [40, 0]},
    ]});
    fs::write(&script, steps.to_string()).unwrap();
    let run = load_script(&script, &dir.join("out")).unwrap();
    let targets: Vec<(Option<&str>, [f32; 2])> = run
        .steps
        .iter()
        .map(|step| match &step.op {
            Op::DragWidget { to, delta, .. } => (to.as_deref(), *delta),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        targets,
        [
            (Some("parts.row.9"), [0.0, 0.0]),
            (Some("parts.top"), [0.0, 0.0]),
            (None, [40.0, 0.0]),
        ]
    );
    // 両方を書く、どちらも書かない、名前でない行き先は、読む段階で断る。
    for bad in [
        r#"{"steps":[{"op":"drag_widget","name":"a","to":"b","delta":[1,2]}]}"#,
        r#"{"steps":[{"op":"drag_widget","name":"a"}]}"#,
        r#"{"steps":[{"op":"drag_widget","name":"a","to":3}]}"#,
    ] {
        fs::write(&script, bad).unwrap();
        assert!(load_script(&script, &dir.join("out")).is_err(), "{bad}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn paste_texture_parses_path() {
    let dir = scratch("paste-path");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    for base in [super::PathBase::Script, super::PathBase::Out] {
        let mut step = json!({"op": "paste_texture", "path": "images/label.jpg"});
        if base == super::PathBase::Out {
            step["relative_to"] = json!("out");
        }
        fs::write(&script, json!({"steps": [step]}).to_string()).unwrap();
        let run = load_script(&script, &out).unwrap();
        assert!(
            matches!(&run.steps[0].op, Op::PasteTexture(p) if p.path == "images/label.jpg" && p.base == base)
        );
    }
    fs::write(
        &script,
        r#"{"steps":[{"op":"paste_texture","path":"/absolute.png"}]}"#,
    )
    .unwrap();
    assert!(
        load_script(&script, &out)
            .err()
            .unwrap()
            .contains("相対パス")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn open_model_parses_stl_up() {
    use model_reviewer_core::units::UpAxis;
    let dir = scratch("parse-stl-up");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    for (key, up) in [
        (Some("z"), Some(UpAxis::Z)),
        (Some("y"), Some(UpAxis::Y)),
        (None, None),
    ] {
        let mut step = json!({"op": "open_model", "path": "box.stl"});
        if let Some(key) = key {
            step["stl_up"] = json!(key);
        }
        fs::write(&script, json!({"steps": [step]}).to_string()).unwrap();
        let run = load_script(&script, &out).unwrap();
        assert!(matches!(run.steps[0].op, Op::OpenModel { stl_up, .. } if stl_up == up));
    }
    for bad in [json!("x"), json!("Y"), json!(null), json!(1)] {
        let step = json!({"op": "open_model", "path": "box.stl", "stl_up": bad});
        fs::write(&script, json!({"steps": [step]}).to_string()).unwrap();
        assert!(
            load_script(&script, &out)
                .err()
                .unwrap()
                .contains("stl_up は z、y のいずれかです")
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dump_state_reports_stl_up_only_for_stl() {
    use crate::session::SourceKind;
    use model_reviewer_core::units::{UnitLabel, UpAxis};
    let mut session = Session::default();
    for (kind, expected) in [
        (SourceKind::Glb, json!(null)),
        (SourceKind::New, json!(null)),
        (
            SourceKind::Stl {
                unit: UnitLabel::Mm,
                up: UpAxis::Z,
            },
            json!("z"),
        ),
        (
            SourceKind::Stl {
                unit: UnitLabel::Cm,
                up: UpAxis::Y,
            },
            json!("y"),
        ),
    ] {
        session.source_kind = kind;
        let state = super::state::state_value(&session);
        assert_eq!(state.get("stl_up"), Some(&expected));
    }
}

#[test]
fn parses_steps_and_rejects_absolute_paths() {
    let dir = scratch("parse");
    let script = dir.join("steps.json");
    fs::write(
        &script,
        r#"{
              "timeout_secs": 5,
              "steps": [
                {"op": "open_model", "path": "model.glb", "timeout_secs": 2},
                {"op": "wait_idle"},
                {"op": "drag_view", "from": [0, 0.5], "to": [1, 0.25], "button": "right", "modifiers": ["shift"], "frames": 4},
                {"op": "scroll_view", "at": [0.5, 0.5], "delta": [0, -1]},
                {"op": "click_view", "at": [0.2, 0.8]},
                {"op": "hover_view", "at": [0.4, 0.6]},
                {"op": "click_widget", "name": "toolbar.fit_all"},
                {"op": "type_text", "text": "視点"},
                {"op": "key", "key": "enter", "modifiers": ["ctrl"]},
                {"op": "screenshot", "path": "shot.png"},
                {"op": "dump_state", "path": "state.json"},
                {"op": "assert_state_equals", "path": "state.json", "relative_to": "out", "tolerance": 0.01},
                {"op": "save_review", "path": "review.json"},
                {"op": "export_glb", "path": "edited.glb"},
                {"op": "load_review", "path": "review.json", "relative_to": "out"},
                {"op": "quit"}
              ]
            }"#,
    )
    .unwrap();
    let run = load_script(&script, &dir.join("out")).unwrap();
    assert_eq!(run.steps.len(), 16);
    assert!(matches!(run.steps[5].op, Op::HoverView { at } if at == [0.4, 0.6]));
    let extra = dir.join("hover-extra.json");
    fs::write(
        &extra,
        r#"{"steps":[{"op":"hover_view","at":[0.5,0.5],"button":"left"}]}"#,
    )
    .unwrap();
    assert!(
        load_script(&extra, &dir.join("out")).is_err(),
        "押さない手順にボタンは無い"
    );
    assert_eq!(run.default_timeout, Duration::from_secs(5));
    assert_eq!(run.steps[0].timeout, Some(Duration::from_secs(2)));

    let stl = dir.join("stl.json");
    fs::write(
        &stl,
        r#"{"steps":[{"op":"open_model","path":"box.stl","stl_unit":"cm"},{"op":"open_model","path":"a.stl"}]}"#,
    )
    .unwrap();
    let run = load_script(&stl, &dir.join("out")).unwrap();
    assert!(matches!(
        run.steps[0].op,
        Op::OpenModel {
            stl_unit: Some(model_reviewer_core::units::UnitLabel::Cm),
            ..
        }
    ));
    assert!(matches!(
        run.steps[1].op,
        Op::OpenModel { stl_unit: None, .. }
    ));
    let inch = dir.join("inch.json");
    fs::write(
        &inch,
        r#"{"steps":[{"op":"open_model","path":"box.stl","stl_unit":"inch"}]}"#,
    )
    .unwrap();
    assert!(
        load_script(&inch, &dir.join("out")).is_err(),
        "インチは無い"
    );

    let absolute = dir.join("bad.json");
    fs::write(
        &absolute,
        r#"{"steps":[{"op":"open_model","path":"/tmp/a.glb"}]}"#,
    )
    .unwrap();
    let err = match load_script(&absolute, &dir.join("out")) {
        Err(err) => err,
        Ok(_) => panic!("絶対パスは拒否する"),
    };
    assert!(err.contains("相対"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compares_floats_with_tolerance_and_objects() {
    let tolerance = 1.0e-4;
    values_match(
        &json!({"camera": {"yaw": 1.0, "nested": [1.0, 2.0]}}),
        &json!({"camera": {"yaw": 1.00001, "nested": [1.0, 2.00002]}}),
        tolerance,
        "$",
    )
    .unwrap();
    let mismatch = values_match(&json!(1.0), &json!(1.1), tolerance, "$.yaw").unwrap_err();
    assert!(mismatch.contains("yaw"));
    assert!(numbers_match(&Number::from(1), &Number::from(1), tolerance));
    assert!(!numbers_match(
        &Number::from_f64(1.0).unwrap(),
        &Number::from_f64(2.0).unwrap(),
        tolerance
    ));
}

#[test]
fn converts_unit_view_coordinates() {
    assert_eq!(
        view_to_screen([0.0, 1.0], [10.0, 20.0], [110.0, 220.0]),
        Some([10.0, 220.0])
    );
    assert_eq!(
        view_to_screen([0.25, 0.75], [10.0, 20.0], [110.0, 220.0]),
        Some([35.0, 170.0])
    );
    assert_eq!(view_to_screen([1.1, 0.0], [0.0, 0.0], [1.0, 1.0]), None);
    assert_eq!(
        view_to_screen([0.0, f32::NAN], [0.0, 0.0], [1.0, 1.0]),
        None
    );
}

#[test]
fn injects_view_click_once_and_drops_real_pointer() {
    let _guard = exit_lock();
    let dir = scratch("inject");
    let script = dir.join("steps.json");
    fs::write(
        &script,
        r#"{"steps":[{"op":"click_view","at":[0.25,0.75],"button":"secondary","modifiers":["shift"]}]}"#,
    )
    .unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ])
    .unwrap();
    let mut automation = Automation::from_launch(&launch);
    let ctx = egui::Context::default();
    ctx.data_mut(|data| {
        let mut frame = WidgetFrame::default();
        frame.push(WidgetEntry {
            name: ids::VIEWPORT.to_owned(),
            min: [10.0, 20.0],
            max: [110.0, 220.0],
        });
        data.insert_temp(egui::Id::NULL, frame);
    });
    let mut session = Session::default();
    automation.on_ui(&ctx, &mut session, false);

    let mut raw = egui::RawInput::default();
    raw.events
        .push(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
    raw.events.push(egui::Event::Text("user".to_owned()));
    automation.inject(&ctx, &mut raw);
    assert!(raw.events.iter().all(|event| !matches!(
        event,
        egui::Event::Text(text) if text == "user"
    )));
    let presses: Vec<_> = raw
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::PointerButton { pos, pressed, .. } => Some((*pos, *pressed)),
            _ => None,
        })
        .collect();
    assert_eq!(
        presses,
        vec![
            (egui::pos2(35.0, 170.0), true),
            (egui::pos2(35.0, 170.0), false)
        ]
    );

    let mut carried = raw.clone();
    carried
        .events
        .push(egui::Event::PointerMoved(egui::pos2(9.0, 9.0)));
    automation.inject(&ctx, &mut carried);
    let second: Vec<_> = carried
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::PointerButton { pos, pressed, .. } => Some((*pos, *pressed)),
            _ => None,
        })
        .collect();
    assert_eq!(second, presses);
    assert!(!carried.events.iter().any(|event| matches!(
        event,
        egui::Event::PointerMoved(pos) if *pos == egui::pos2(9.0, 9.0)
    )));

    automation.on_ui(&ctx, &mut session, false);
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("out").join("report.json")).unwrap())
            .unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["steps"][0]["status"], "ok");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn waits_for_viewport_instead_of_failing() {
    let _guard = exit_lock();
    let dir = scratch("viewport");
    let script = dir.join("steps.json");
    fs::write(&script, r#"{"steps":[{"op":"click_view","at":[0.5,0.5]}]}"#).unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ])
    .unwrap();
    let mut automation = Automation::from_launch(&launch);
    let ctx = egui::Context::default();
    let mut session = Session::default();
    automation.on_ui(&ctx, &mut session, false);
    automation.on_ui(&ctx, &mut session, false);
    assert!(
        !dir.join("out").join("report.json").is_file(),
        "viewport が無い間は失敗にしない"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn times_out_while_waiting_for_idle() {
    let _guard = exit_lock();
    let dir = scratch("timeout");
    let script = dir.join("steps.json");
    fs::write(
        &script,
        r#"{"timeout_secs":0,"steps":[{"op":"wait_idle"},{"op":"quit"}]}"#,
    )
    .unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ])
    .unwrap();
    let mut automation = Automation::from_launch(&launch);
    let mut session = Session::default();
    session.metrics.read = Some(Duration::from_millis(12));
    session.metrics.file_bytes = Some(7);
    session.load = LoadPhase::Reading;
    let ctx = egui::Context::default();
    automation.on_logic(&ctx, &session, false);
    automation.on_ui(&ctx, &mut session, false);
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("out").join("report.json")).unwrap())
            .unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["steps"][0]["status"], "failed");
    assert_eq!(report["steps"][1]["status"], "skipped");
    assert!(
        report["steps"][0]["message"]
            .as_str()
            .unwrap()
            .contains("時間切れ")
    );
    let read_ms = report["metrics"]["read_ms"]["value"].as_f64().unwrap();
    assert!((read_ms - 12.0).abs() < 0.05);
    assert_eq!(report["metrics"]["file_bytes"]["value"], 7);
    assert!(report["metrics"]["physical_mem"]["value"].is_null());
    assert!(report["metrics"]["identity_ms"]["value"].is_null());
    assert!(report["metrics"]["gpu_ms"]["value"].is_null());
    assert!(
        report["metrics"]["read_ms"]["about"]
            .as_str()
            .unwrap()
            .contains("fs::read")
    );
    assert_eq!(super::exit_code(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scripts_end_without_quit_with_unsaved_changes() {
    use eframe::App as _;
    use egui::ViewportCommand::{CancelClose, Close, RequestPaintWhileHidden};

    let _guard = exit_lock();
    let dir = scratch("end-without-quit");
    let script = dir.join("steps.json");
    fs::write(&script, r#"{"steps":[{"op":"wait_idle"}]}"#).unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        dir.to_str().unwrap(),
    ])
    .unwrap();
    let root = egui::ViewportId::ROOT;
    for failed in [false, true] {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = crate::App::new(&cc, launch.clone());
        let mut frame = eframe::Frame::_new_kittest();
        app.session_mut().mark_review_unsaved();
        if failed {
            app.session_mut().load = LoadPhase::Failed("読み込み失敗".to_owned());
        }
        let mut raw = egui::RawInput::default();
        let running = ctx.run_logic(&raw, |ctx| app.logic(ctx, &mut frame));
        assert_eq!(
            running.viewport_commands[&root]
                .iter()
                .filter(|cmd| **cmd == RequestPaintWhileHidden)
                .count(),
            1
        );
        let finished = ctx.run_ui(raw.clone(), |ui| app.ui(ui, &mut frame));
        let force_close = failed || cfg!(target_os = "macos");
        assert_eq!(
            finished.viewport_output[&root].commands.contains(&Close),
            force_close
        );
        finished.drop_without_applying_deltas();
        assert_eq!(super::exit_code(), i32::from(failed));

        raw.viewports
            .get_mut(&root)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let closing = ctx.run_logic(&raw, |ctx| app.logic(ctx, &mut frame));
        let commands = &closing.viewport_commands[&root];
        assert!(!commands.contains(&RequestPaintWhileHidden));
        assert_eq!(commands.contains(&Close), force_close);
        assert_eq!(commands.contains(&CancelClose), !force_close);
        assert_eq!(app.session().dialog.is_none(), force_close);
        assert!(app.session().has_unsaved());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn kittest_runs_dump_assert_and_quit() {
    let _guard = exit_lock();
    let dir = scratch("kittest");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    fs::write(
        &script,
        r#"{"steps":[
                {"op":"dump_state","path":"state.json"},
                {"op":"assert_state_equals","path":"state.json","relative_to":"out"},
                {"op":"quit"}
            ]}"#,
    )
    .unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let mut harness = egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_max_steps(8)
        .build_eframe(|cc| crate::App::new(cc, launch));
    harness.run_steps(1);
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["steps"].as_array().unwrap().len(), 3);
    assert!(out.join("state.json").is_file());
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out.join("state.json")).unwrap()).unwrap();
    assert!(state.get("camera").is_some());
    assert!(state["hidden"].as_array().unwrap().is_empty());
    // 第3段階の項目。既存の項目（`unit` など）はそのまま。
    assert_eq!(state["unit"], "m");
    assert_eq!(state["units"]["source"], "m");
    assert!(state["units"]["display"].is_null());
    assert!(state["units"]["stl"].is_null());
    assert_eq!(state["snap"]["enabled"], true);
    assert!(state["snap"]["candidate"].is_null());
    assert!(state["section"].is_null());
    assert!(state["measure"]["kinds"].as_array().unwrap().is_empty());
    assert!(state["measure"]["delta"].is_null());
    assert_eq!(state["source_kind"], "glb");
    assert!(state["selection_dims"].is_null());
    assert!(state["selection"].is_null());
    drop(harness);
    let _ = fs::remove_dir_all(&dir);
}

/// 手順を最後まで流す。終了報告が現れるか、`frames` フレームが過ぎるまで。
fn run_script(script: &Path, out: &Path, frames: usize) {
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let before = fs::read(out.join("report.json")).ok();
    let mut harness = egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_max_steps(8)
        .build_eframe(|cc| crate::App::new(cc, launch));
    for _ in 0..frames {
        harness.run_steps(1);
        if fs::read(out.join("report.json")).ok() != before {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn report_of(out: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap()
}

/// 手順の出力と終了報告は、読み込み中の入力・手順のファイル自身・報告の書き先を置き換えない。
/// 入力は、読み込みが終わる前（`wait_idle` を挟まない次の手順）から守る。
#[test]
fn script_outputs_keep_loading_inputs_the_script_and_the_report() {
    let _guard = exit_lock();
    let dir = scratch("output-guard");
    let out = dir.join("out");
    let glb = dir.join("a.glb");
    let original = model_reviewer_testdata::sample_glb();
    fs::write(&glb, &original).unwrap();
    let script = dir.join("steps.json");

    // 読み込みを受け付けた直後に、同じ名前へ状態を書く。
    let steps = r#"{"steps":[
        {"op":"open_model","path":"a.glb"},
        {"op":"dump_state","path":"a.glb","relative_to":"script"},
        {"op":"quit"}]}"#;
    fs::write(&script, steps).unwrap();
    run_script(&script, &out, 500);
    assert_eq!(
        fs::read(&glb).unwrap(),
        original,
        "入力が状態に置き換わった"
    );
    let report = report_of(&out);
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["steps"][1]["status"], "failed", "{report}");

    // 手順のファイル自身と、終了報告の書き先は、どの出力にも使えない。
    for step in [
        r#"{"op":"dump_state","path":"steps.json","relative_to":"script"}"#,
        r#"{"op":"save_review","path":"report.json"}"#,
        r#"{"op":"export_stl","path":"report.json"}"#,
        r#"{"op":"screenshot","path":"report.json"}"#,
    ] {
        let steps = format!(
            r#"{{"steps":[{{"op":"open_model","path":"a.glb"}},{{"op":"wait_idle"}},{step},{{"op":"quit"}}]}}"#
        );
        fs::write(&script, &steps).unwrap();
        run_script(&script, &out, 2000);
        assert_eq!(fs::read_to_string(&script).unwrap(), steps, "{step}");
        let report = report_of(&out);
        assert_eq!(report["ok"], false, "{step}: {report}");
        assert_eq!(report["steps"][2]["status"], "failed", "{step}: {report}");
        let message = report["steps"][2]["message"].as_str().unwrap_or_default();
        assert!(message.contains("書けません"), "{step}: {message}");
    }

    // 手順のファイルが報告の書き先にあるときは、報告を書かず、終了コードを失敗にする
    // （手順は成功しているので、報告を書けなかったことだけが失敗の理由になる）。
    let inside = out.join("report.json");
    let steps = r#"{"steps":[{"op":"quit"}]}"#;
    fs::write(&inside, steps).unwrap();
    run_script(&inside, &out, 20);
    assert_eq!(fs::read_to_string(&inside).unwrap(), steps);
    assert_eq!(super::exit_code(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn quit_and_the_end_of_a_script_wait_for_a_running_export() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    let _guard = exit_lock();
    for tail in [r#",{"op":"quit"}"#, ""] {
        let dir = scratch("quit-waits");
        let out = dir.join("out");
        fs::write(dir.join("model.glb"), model_reviewer_testdata::sample_glb()).unwrap();
        let script = dir.join("steps.json");
        let steps = format!(
            r#"{{"steps":[{{"op":"open_model","path":"model.glb"}},{{"op":"wait_idle"}},{{"op":"export_stl","path":"copy.stl"}}{tail}]}}"#
        );
        fs::write(&script, steps).unwrap();
        let launch = parse_args([
            "model-reviewer",
            "--script",
            script.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
        .unwrap();
        // 書く段の手前で、書き出しのスレッドを止めておく。
        let release = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&release);
        let hooks = crate::exporter::ExportHooks {
            before_write: Some(Arc::new(move || {
                while !gate.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            })),
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .with_max_steps(8)
            .build_eframe(|cc| {
                let mut app = crate::App::new(cc, launch);
                app.session_mut().set_export_hooks(hooks);
                app
            });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !harness.state().session().is_exporting() {
            assert!(Instant::now() < deadline, "書き出しが始まらない");
            harness.run_steps(1);
            std::thread::sleep(Duration::from_millis(2));
        }
        // 書き出しの途中では終わらない（前は、始めた時点で成功にして閉じた）。
        for _ in 0..6 {
            harness.run_steps(1);
        }
        assert!(
            !out.join("report.json").exists(),
            "{tail:?}: 書き出しの途中で終わった"
        );
        assert!(harness.state().session().is_exporting());
        release.store(true, Ordering::Release);
        while !out.join("report.json").exists() {
            assert!(Instant::now() < deadline, "終わらない");
            harness.run_steps(1);
            std::thread::sleep(Duration::from_millis(2));
        }
        let report: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["ok"], true, "{report}");
        assert!(out.join("copy.stl").is_file(), "{tail:?}");
        drop(harness);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn sample_waits_frames_and_lands_in_the_report() {
    let _guard = exit_lock();
    let dir = scratch("sample");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    fs::write(
        &script,
        r#"{"steps":[
                {"op":"sample","label":"first"},
                {"op":"sample","label":"later","frames":3},
                {"op":"quit"}
            ]}"#,
    )
    .unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let mut harness = egui_kittest::Harness::builder()
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_max_steps(16)
        .build_eframe(|cc| crate::App::new(cc, launch));
    harness.run_steps(8);
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["ok"], true, "{report}");
    let samples = report["samples"].as_array().unwrap();
    let labels: Vec<_> = samples
        .iter()
        .map(|s| s["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["first", "later"]);
    assert!(samples[0].get("physical_mem").is_some());
    for key in ["texture_present_ms", "texture_peak_mem"] {
        assert!(samples[0].get(key).unwrap().is_null());
        assert!(report["metrics"][key].get("value").unwrap().is_null());
    }
    // 範囲外の値は読み込みで断る。
    fs::write(
        &script,
        r#"{"steps":[{"op":"sample","label":"x","frames":-1}]}"#,
    )
    .unwrap();
    assert!(load_script(&script, &out).is_err());
    fs::write(
        &script,
        r#"{"steps":[{"op":"drag_view","from":[0,0],"to":[1,1],"sample_every":"a"}]}"#,
    )
    .unwrap();
    assert!(load_script(&script, &out).is_err());
    drop(harness);
    let _ = fs::remove_dir_all(&dir);
}

/// egui はホイールの量を数フレームに分けて渡す（滑らかなスクロール）。`scroll_view` は、
/// 分けた量を渡し終えるまで次の手順へ進まない。進むと、次の手順でポインタが3Dビューを離れたとき
/// 残りが捨てられ、実行するたびに視点の距離が変わる。
#[test]
fn scroll_view_waits_until_the_smoothed_scroll_is_delivered() {
    let _guard = exit_lock();
    let dir = scratch("scroll");
    let script = dir.join("steps.json");
    fs::write(
        &script,
        r#"{"steps":[{"op":"scroll_view","at":[0.5,0.5],"delta":[0,24]},{"op":"quit"}]}"#,
    )
    .unwrap();
    let launch = parse_args([
        "model-reviewer",
        "--script",
        script.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ])
    .unwrap();
    let mut automation = Automation::from_launch(&launch);
    let ctx = egui::Context::default();
    let mut session = Session::default();
    let mut delivered = 0.0_f32;
    let mut delivered_when_done = None;
    for frame in 0..120 {
        let mut raw = egui::RawInput {
            time: Some(f64::from(frame) / 60.0),
            ..Default::default()
        };
        automation.inject(&ctx, &mut raw);
        let mut output = ctx.run_ui(raw, |ui| {
            ui.ctx().data_mut(|data| {
                let mut widgets = WidgetFrame::default();
                widgets.push(WidgetEntry {
                    name: ids::VIEWPORT.to_owned(),
                    min: [0.0, 0.0],
                    max: [200.0, 100.0],
                });
                data.insert_temp(egui::Id::NULL, widgets);
            });
            delivered += ui.input(|input| input.smooth_scroll_delta.y);
            automation.on_ui(ui.ctx(), &mut session, false);
        });
        output.textures_delta.clear();
        let index = automation.run.as_ref().map_or(0, |run| run.index);
        if index >= 1 && delivered_when_done.is_none() {
            delivered_when_done = Some(delivered);
        }
    }
    let at_done = delivered_when_done.expect("scroll_view が終わらない");
    // 既定の単位は行なので、量は 24 行分（egui の1行の点数を掛けた値）になる。
    assert!(delivered > 24.0, "スクロールが届いていない: {delivered}");
    assert!(
        (at_done - delivered).abs() <= delivered * 1.0e-4,
        "scroll_view が終わった時点で {at_done} しか渡していない（全体は {delivered}）"
    );
    assert!(automation.finished, "quit まで進む");
    let _ = fs::remove_dir_all(&dir);
}

/// 新規の文書の状態（第5段階の要件6.2）。画面なしの試験台は `raw_input_hook` を呼ばず、手順の
/// クリックが届かないので、状態の値を直接作って確かめる（手順は `e2e/new-1.json`）。
#[test]
fn new_document_is_dumped_as_new() {
    use crate::command::{Command, ShapeKind};
    let mut session = Session::default();
    session.apply(Command::NewDocument);
    let new = super::state::state_value(&session);
    assert_eq!(new["source_kind"], "new");
    assert!(new["nodes"].as_array().unwrap().is_empty());
    assert!(new["units"]["stl"].is_null());
    assert_eq!(new["unit"], "m");
    assert_eq!(new["grid"]["spacing"].as_f64(), Some(f64::from(0.1_f32)));
    assert_eq!(new["unsaved"], false);
    assert_eq!(new["triangles"], 0);
    session.apply(Command::AddShape(ShapeKind::Cube));
    let cube = super::state::state_value(&session);
    assert_eq!(cube["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(cube["doc_unsaved"], true);
    assert_eq!(cube["source_kind"], "new");
    let dims = &cube["selection_dims"];
    assert!(!dims.is_null(), "{cube}");
}

fn state_value(session: &Session) -> serde_json::Value {
    super::state::state_value(session)
}

fn sample_session() -> Session {
    use model_reviewer_core::review::ReviewState;
    let mut session = Session::default();
    let model = model_reviewer_gltf::load_glb(&model_reviewer_testdata::sample_glb()).unwrap();
    session.review = Some(ReviewState::new(&model));
    session.set_model(std::sync::Arc::new(model));
    session
}

#[test]
fn dump_state_has_part_geometry() {
    use crate::command::{Command, ShapeKind};
    let mut session = Session::default();
    session.apply(Command::NewDocument);
    session.apply(Command::AddShape(ShapeKind::Cube));
    session.apply(Command::AddShape(ShapeKind::Plane));
    let state = state_value(&session);
    let nodes = state["nodes"].as_array().unwrap();
    let (cube, plane) = (&nodes[0], &nodes[1]);
    // 立方体は閉じていて、体積は外形の3辺の積。
    assert_eq!(cube["triangles"], 12);
    assert_eq!(cube["closed"], true);
    let extent: Vec<f64> = cube["extent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect();
    let expected = extent[0] * extent[1] * extent[2];
    let volume = cube["volume"].as_f64().unwrap();
    assert!(expected > 0.0 && (volume - expected).abs() <= 1.0e-5 * expected);
    assert_eq!(cube["features"], json!([]));
    assert!(cube["parent"].is_null());
    // 平面は閉じていない。体積は出さない。
    assert_eq!(plane["triangles"], 2);
    assert_eq!(plane["closed"], false);
    assert!(plane["volume"].is_null());
    assert!(plane["extent"].is_array());

    // 大きさを 2 倍にすると、体積は 8 倍（置き方の倍率を掛ける）。
    session.apply(Command::Select(Some(model_reviewer_core::scene::NodeId(0))));
    let node = session.doc.as_ref().unwrap().nodes()[0].local;
    let mut trs = model_reviewer_core::gizmo::decompose(&node).unwrap();
    trs.scale *= 2.0;
    session.apply(Command::CommitLocal(trs));
    let doubled = state_value(&session)["nodes"][0]["volume"]
        .as_f64()
        .unwrap();
    assert!((doubled - 8.0 * volume).abs() <= 1.0e-4 * doubled);

    // 1軸の大きさを 0 にしてつぶすと、閉じた形ではない。体積も出さない（直す前は、部品の中の
    // 座標で閉じているので `closed: true`・`volume: 0` と書いた）。数と外形は残る。
    // 画面の操作は大きさ 0 を確定しないので、開いたファイルにあった置き方として文書へ直接入れる。
    let doc = session.doc.as_mut().unwrap();
    let key = doc.nodes()[0].key;
    doc.set_local(
        key,
        glam::Affine3A::from_scale(glam::Vec3::new(2.0, 2.0, 0.0)),
    )
    .unwrap();
    let squashed = &state_value(&session)["nodes"][0];
    assert_eq!(squashed["closed"], false, "{}", session.status_text);
    assert!(squashed["volume"].is_null());
    assert_eq!(squashed["triangles"], 12);
    assert!(squashed["extent"].is_array());

    // 形状を持たない部品（見本の親）は、数が 0 で、外形と体積は無い。
    let sample = state_value(&sample_session());
    let root = &sample["nodes"][0];
    assert_eq!(root["triangles"], 0);
    assert_eq!(root["closed"], false);
    assert!(root["extent"].is_null() && root["volume"].is_null());
    let total: u64 = sample["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["triangles"].as_u64().unwrap())
        .sum();
    assert_eq!(json!(total), sample["triangles"]);
}

/// 部品の一覧を見ない照合は、形状を調べない（前は、1項目の照合ごとに全部の形状を調べ直した）。
#[test]
fn asserting_one_value_outside_the_parts_does_not_inspect_shapes() {
    let session = sample_session();
    let whole = state_value(&session);
    let inspected = session.metrics.state_inspections.get();
    assert!(inspected > 0);
    for pointer in ["/source_kind", "/triangles", "/unit"] {
        let state = state_value_for(&session, pointer);
        assert_eq!(state.pointer(pointer), whole.pointer(pointer), "{pointer}");
    }
    assert_eq!(session.metrics.state_inspections.get(), inspected);
    // 部品の値を見る照合は、今までどおり調べる。
    let state = state_value_for(&session, "/nodes/0/closed");
    assert_eq!(
        state.pointer("/nodes/0/closed"),
        whole.pointer("/nodes/0/closed")
    );
    assert!(session.metrics.state_inspections.get() > inspected);
}

#[test]
fn shared_draw_lists_are_inspected_once() {
    use model_reviewer_core::scene::{NodeId, SceneRead};
    use std::collections::HashSet;
    let session = sample_session();
    let doc = session.doc.as_ref().unwrap();
    let lists: Vec<Vec<u32>> = (0..doc.node_count() as u32)
        .map(|id| {
            doc.draws(NodeId(id))
                .iter()
                .map(|draw| draw.prim.0)
                .collect()
        })
        .filter(|list: &Vec<u32>| !list.is_empty())
        .collect();
    let distinct = lists.iter().collect::<HashSet<_>>().len() as u64;
    // 見本の車輪は同じ形状を使い回している。
    assert!(distinct < lists.len() as u64, "{distinct} {}", lists.len());
    assert_eq!(session.metrics.state_inspections.get(), 0);
    let first = state_value(&session);
    assert_eq!(session.metrics.state_inspections.get(), distinct);
    // 控えは持ち越さない。もう一度書くと、同じ回数だけ調べる。値は同じ。
    let second = state_value(&session);
    assert_eq!(session.metrics.state_inspections.get(), 2 * distinct);
    assert_eq!(first["nodes"], second["nodes"]);
    let lazy = crate::metrics::lazy_value(&session.metrics, 0, 0);
    assert_eq!(lazy["shell_inspections"], json!(2 * distinct));
}

#[test]
fn lazy_counters_stay_zero_without_use() {
    use crate::command::Command;
    use model_reviewer_core::scene::NodeId;
    let mut session = sample_session();
    // 開く・回す・1個を選ぶ・動かす・取り消す、では何も作らない。
    session.apply(Command::Orbit(glam::Vec2::new(12.0, -4.0)));
    session.apply(Command::FitAll);
    session.apply(Command::Select(Some(NodeId(9))));
    let local = session.doc.as_ref().unwrap().nodes()[9].local;
    let mut trs = model_reviewer_core::gizmo::decompose(&local).unwrap();
    trs.translation.x += 0.25;
    session.apply(Command::CommitLocal(trs));
    session.apply(Command::Undo);
    session.apply(Command::DuplicateSelected);
    session.apply(Command::Undo);
    let zero = json!({
        "picked_flag_writes": 0,
        "dim_outline_pipelines": 0,
        "batch_rebuilds": 0,
        "shell_inspections": 0,
        "stl_exports": 0,
    });
    assert_eq!(crate::metrics::lazy_value(&session.metrics, 0, 0), zero);

    // 2個を選んで複製すると、まとめた構造変更が1回。
    session.apply(Command::SelectRows {
        ids: vec![NodeId(3), NodeId(4)],
        primary: NodeId(4),
    });
    session.apply(Command::DuplicateSelected);
    let lazy = crate::metrics::lazy_value(&session.metrics, 3, 1);
    assert_eq!(lazy["batch_rebuilds"], 1);
    assert_eq!(lazy["picked_flag_writes"], 3);
    assert_eq!(lazy["dim_outline_pipelines"], 1);
    assert_eq!(lazy["shell_inspections"], 0);
    // 状態を書くと、検査が動く。
    let _ = state_value(&session);
    let lazy = crate::metrics::lazy_value(&session.metrics, 0, 0);
    assert!(lazy["shell_inspections"].as_u64().unwrap() > 0);
}

#[test]
fn export_stl_parses_options() {
    use crate::command::StlChoice;
    use model_reviewer_core::units::{UnitLabel, UpAxis};
    let dir = scratch("parse-export-stl");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    let parse = |step: serde_json::Value| {
        fs::write(&script, json!({"steps": [step]}).to_string()).unwrap();
        load_script(&script, &out)
    };
    // 省略すると mm・Z が上・見えている全部。
    let run = parse(json!({"op": "export_stl", "path": "copy.stl"})).unwrap();
    assert!(matches!(
        &run.steps[0].op,
        Op::ExportStl { choice, .. } if *choice == StlChoice::default()
    ));
    assert_eq!(run.steps[0].op.name(), "export_stl");
    let run = parse(json!({
        "op": "export_stl", "path": "copy.stl", "unit": "cm", "up": "y", "selected_only": true
    }))
    .unwrap();
    let expected = StlChoice {
        unit: UnitLabel::Cm,
        up: UpAxis::Y,
        selected_only: true,
    };
    assert!(matches!(&run.steps[0].op, Op::ExportStl { choice, .. } if *choice == expected));
    let run = parse(json!({"op": "export_stl", "path": "copy.stl", "unit": "m"})).unwrap();
    assert!(matches!(
        &run.steps[0].op,
        Op::ExportStl { choice, .. } if choice.unit == UnitLabel::M && choice.up == UpAxis::Z
    ));
    for (key, bad, message) in [
        ("unit", json!("inch"), "unit は mm、cm、m のいずれかです"),
        ("unit", json!(1), "unit は mm、cm、m のいずれかです"),
        ("up", json!("x"), "up は z、y のいずれかです"),
        (
            "selected_only",
            json!("yes"),
            "selected_only は true か false です",
        ),
    ] {
        let mut step = json!({"op": "export_stl", "path": "copy.stl"});
        step[key] = bad;
        assert!(parse(step).err().unwrap().contains(message), "{key}");
    }
    assert!(parse(json!({"op": "export_stl", "path": "copy.stl", "format": "stl"})).is_err());
    assert!(parse(json!({"op": "export_stl"})).is_err());
    fs::remove_dir_all(dir).unwrap();
}

/// 状態をファイルへ流す書き出しは、木を作って書いたものとバイト単位で同じ（文書なし、形状を
/// 持つ部品と持たない部品、名前の無い部品、選択と計測のある状態）。
#[test]
fn streamed_state_matches_the_tree_byte_for_byte() {
    use crate::command::{Command, ShapeKind};
    let dir = scratch("state-stream");
    let check = |session: &Session, name: &str| {
        let tree = dir.join(format!("{name}-tree.json"));
        let stream = dir.join(format!("{name}-stream.json"));
        super::write_json(&tree, &state_value(session)).unwrap();
        super::write_state(&stream, session).unwrap();
        let (tree, stream) = (fs::read(tree).unwrap(), fs::read(stream).unwrap());
        assert!(tree == stream, "{name}: 書いたバイト列が違う");
        assert!(tree.ends_with(b"}\n"));
    };
    let mut session = Session::default();
    check(&session, "empty");
    session.apply(Command::NewDocument);
    check(&session, "new");
    session.apply(Command::AddShape(ShapeKind::Cube));
    session.apply(Command::AddShape(ShapeKind::Plane));
    session.apply(Command::AddShape(ShapeKind::Cylinder));
    session.apply(Command::SelectRows {
        ids: vec![
            model_reviewer_core::scene::NodeId(0),
            model_reviewer_core::scene::NodeId(2),
        ],
        primary: model_reviewer_core::scene::NodeId(2),
    });
    check(&session, "shapes");
    session.apply(Command::Group);
    check(&session, "grouped");
    fs::remove_dir_all(dir).unwrap();
}

/// 状態は、開いたファイル・作業中のファイルへ書かない。既存の状態は、書き終えてから置き換える。
#[test]
fn state_dump_protects_inputs_and_replaces_whole_files() {
    use crate::command::Command;
    let dir = scratch("state-guard");
    let glb = dir.join("model.glb");
    let original = model_reviewer_testdata::sample_glb();
    fs::write(&glb, &original).unwrap();
    let mut session = Session::default();
    session.apply(Command::OpenModel(glb.clone()));
    until(|| {
        session.poll_loader();
        session.model.is_some() && matches!(session.load, LoadPhase::Idle)
    });

    let refused = |session: &Session, target: &Path| {
        let before = fs::read(target).unwrap();
        let err = super::write_state(target, session).unwrap_err();
        assert!(err.contains("書けません"), "{err}");
        assert_eq!(fs::read(target).unwrap(), before);
    };
    refused(&session, &glb);
    // 内容が同じ写しと、保存したレビューも守る。
    let twin = dir.join("twin.json");
    fs::write(&twin, &original).unwrap();
    refused(&session, &twin);
    let review = dir.join("review.json");
    session.apply(Command::SaveReview(review.clone()));
    assert!(review.is_file(), "{}", session.status_text);
    refused(&session, &review);
    // 画像の保存先も同じ確かめを通る。
    assert!(session.check_output_path(&glb).is_err());
    assert!(session.check_output_path(&dir.join("shot.png")).is_ok());

    // 既存の状態は、同じフォルダの一時ファイルに書き終えてから名前を替える。
    let state = dir.join("state.json");
    fs::write(&state, b"old").unwrap();
    #[cfg(unix)]
    let before = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&state).unwrap());
    super::write_state(&state, &session).unwrap();
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(written["source_kind"], "glb");
    #[cfg(unix)]
    assert_ne!(
        std::os::unix::fs::MetadataExt::ino(&fs::metadata(&state).unwrap()),
        before,
        "既存のファイルを直接切り詰めている"
    );
    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn select_parts_parses_a_stride() {
    let dir = scratch("parse-select-parts");
    let script = dir.join("steps.json");
    let out = dir.join("out");
    let parse = |step: serde_json::Value| {
        fs::write(&script, json!({"steps": [step]}).to_string()).unwrap();
        load_script(&script, &out)
    };
    let run = parse(json!({"op": "select_parts", "first": 3, "count": 1000, "step": 97})).unwrap();
    assert!(matches!(
        run.steps[0].op,
        Op::SelectParts {
            first: 3,
            count: 1000,
            step: 97
        }
    ));
    assert_eq!(run.steps[0].op.name(), "select_parts");
    // 省略すると、部品 0 の1個。
    let run = parse(json!({"op": "select_parts"})).unwrap();
    assert!(matches!(
        run.steps[0].op,
        Op::SelectParts {
            first: 0,
            count: 1,
            step: 1
        }
    ));
    assert!(parse(json!({"op": "select_parts", "step": 0})).is_err());
    assert!(parse(json!({"op": "select_parts", "first": -1})).is_err());
    assert!(parse(json!({"op": "select_parts", "ids": [1, 2]})).is_err());
    fs::remove_dir_all(dir).unwrap();
}

fn automation_for(script: &Path, out: &Path, keymap: Option<&Path>) -> Automation {
    let mut args = vec![
        "model-reviewer".to_owned(),
        "--script".to_owned(),
        script.to_str().unwrap().to_owned(),
        "--out".to_owned(),
        out.to_str().unwrap().to_owned(),
    ];
    if let Some(keymap) = keymap {
        args.push("--keymap".to_owned());
        args.push(keymap.to_str().unwrap().to_owned());
    }
    Automation::from_launch(&parse_args(args).unwrap())
}

/// 読み込みを切り替えて外した入力（先に開いたモデル）へは、GLB も STL も書き出せない。
#[test]
fn exports_keep_an_input_whose_load_was_replaced() {
    use crate::command::{Command, StlChoice};
    let dir = scratch("replaced-input");
    let a = dir.join("a.glb");
    let b = dir.join("b.glb");
    let original = model_reviewer_testdata::sample_glb();
    fs::write(&a, &original).unwrap();
    fs::write(&b, model_reviewer_testdata::rich_glb()).unwrap();
    let mut session = Session::default();
    session.apply(Command::OpenModel(a.clone()));
    session.apply(Command::OpenModel(b.clone()));
    until(|| {
        session.poll_loader();
        session.model.is_some() && matches!(session.load, LoadPhase::Idle)
    });
    assert!(
        !session.opened_files().iter().any(|file| file == &a),
        "先のモデルが読み込まれている（この試験の前提が崩れた）"
    );
    session.apply(Command::ExportGlb(a.clone()));
    until(|| {
        session.poll_exporter();
        !session.is_exporting()
    });
    assert_eq!(fs::read(&a).unwrap(), original, "GLB が入力を置き換えた");
    assert!(session.export_error().is_some());
    session.apply(Command::ExportStl {
        path: a.clone(),
        choice: StlChoice::default(),
    });
    until(|| {
        session.poll_exporter();
        !session.is_exporting()
    });
    assert_eq!(fs::read(&a).unwrap(), original, "STL が入力を置き換えた");
    assert!(session.export_failed());
    fs::remove_dir_all(dir).unwrap();
}

/// 未保存の確認で待っているモデルと、解析に失敗したレビューも、出力から守る。
#[test]
fn inputs_are_protected_before_the_confirmation_and_the_parse() {
    use crate::command::Command;
    let dir = scratch("early-inputs");
    let b = dir.join("b.glb");
    let original = model_reviewer_testdata::rich_glb();
    fs::write(&b, &original).unwrap();
    let mut session = sample_session();
    session.mark_review_unsaved();
    session.apply(Command::OpenModel(b.clone()));
    assert!(session.dialog.is_some(), "未保存の確認が出ていない");
    let err = super::write_state(&b, &session).unwrap_err();
    assert!(err.contains("書けません"), "{err}");
    assert_eq!(fs::read(&b).unwrap(), original);

    let review = dir.join("newer.json");
    fs::write(&review, br#"{"format_version": 999999}"#).unwrap();
    let mut session = sample_session();
    session.apply(Command::LoadReview(review.clone()));
    assert!(matches!(session.load, LoadPhase::Failed(_)));
    assert!(session.check_output_path(&review).is_err());
    fs::remove_dir_all(dir).unwrap();
}

/// 手順の開始時に、手順が読むファイルを入力として覚え、出力と終了報告の書き先にさせない。
/// 先に書き出してから開き直すファイルは入力にしない。名前の大文字小文字は区別しない。
#[test]
fn script_inputs_are_reserved_before_the_first_step() {
    use super::{PathBase, PathStep};
    let _guard = exit_lock();
    let dir = scratch("script-inputs");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let script = dir.join("steps.json");
    let at = |path: &str, base| PathStep {
        path: path.to_owned(),
        base,
    };

    fs::write(
        &script,
        r#"{"steps":[
        {"op":"export_glb","path":"made.glb"},
        {"op":"open_model","path":"made.glb","relative_to":"out"},
        {"op":"open_model","path":"a.glb"},
        {"op":"open_model","path":"b.glb"},
        {"op":"paste_texture","path":"skin.png"},
        {"op":"assert_state_equals","path":"golden.json"},
        {"op":"quit"}]}"#,
    )
    .unwrap();
    let automation = automation_for(&script, &out, None);
    assert_eq!(automation.script_error(), None);
    for (path, base) in [
        ("a.glb", PathBase::Script),
        ("A.GLB", PathBase::Script),
        ("b.glb", PathBase::Script),
        ("skin.png", PathBase::Script),
        ("golden.json", PathBase::Script),
        ("STEPS.JSON", PathBase::Script),
        ("REPORT.JSON", PathBase::Out),
    ] {
        let err = automation.resolve_output(&at(path, base)).unwrap_err();
        assert!(err.contains("書けません"), "{path}: {err}");
    }
    for path in ["made.glb", "state.json"] {
        let made = automation.resolve_output(&at(path, PathBase::Out));
        assert!(made.is_ok(), "{path}: {made:?}");
    }

    // 終了報告が入力（キー設定・照合の正解・レビュー）を置き換える手順は、始める前に断る。
    let report = out.join("report.json");
    let kept = br#"{"kept": true}"#;
    let quit = r#"{"steps":[{"op":"quit"}]}"#;
    let golden = r#"{"steps":[{"op":"assert_state_equals","path":"report.json","relative_to":"out"},{"op":"quit"}]}"#;
    let review = r#"{"steps":[{"op":"load_review","path":"REPORT.json","relative_to":"out"},{"op":"quit"}]}"#;
    for (steps, keymap) in [
        (quit, Some(report.as_path())),
        (golden, None),
        (review, None),
    ] {
        fs::write(&script, steps).unwrap();
        fs::write(&report, kept).unwrap();
        let mut automation = automation_for(&script, &out, keymap);
        let error = automation.script_error().unwrap_or_default().to_owned();
        assert!(error.contains("終了報告"), "{steps}: {error}");
        automation.write_report(&Session::default());
        assert_eq!(fs::read(&report).unwrap(), kept, "{steps}");
        assert_eq!(super::exit_code(), 1, "{steps}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// 同梱の手順は、どれも自分の入力へ書かない（開始時の点検で止まらない）。
#[test]
fn bundled_scripts_do_not_write_their_inputs() {
    let out = scratch("bundled-inputs");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e");
    for entry in fs::read_dir(scripts).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let automation = automation_for(&path, &out, None);
        assert_eq!(automation.script_error(), None, "{path:?}");
        let run = automation.run.as_ref().unwrap();
        for step in &run.steps {
            let target = match &step.op {
                Op::SaveReview(target) | Op::Screenshot(target) | Op::DumpState(target) => target,
                _ => continue,
            };
            if let Err(err) = automation.resolve_output(target) {
                panic!("{path:?}: {err}");
            }
        }
    }
    fs::remove_dir_all(out).unwrap();
}

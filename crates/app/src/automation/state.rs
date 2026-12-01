//! 状態の比較と、JSON・画像の書き出し。

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use model_reviewer_core::scene::{NodeId, Primitive, SceneRead};
use model_reviewer_core::solid::{self, ShellReport};
use serde_json::{Value, json};

use crate::keymap::Action;
use crate::keymap::store::StoreSource;
use crate::session::{Session, keymove};

pub(in crate::automation) fn state_value(session: &Session) -> Value {
    state_root(session, true)
}

/// `pointer` の1か所を照合するための状態。部品の一覧（`/nodes`）を見ない照合では、一覧を
/// 作らず、閉じた形の検査もしない（2,000 万面の STL で、1項目の照合に 11 秒かかっていた）。
pub(in crate::automation) fn state_value_for(session: &Session, pointer: &str) -> Value {
    let wants_nodes = pointer == "/nodes" || pointer.starts_with("/nodes/") || pointer.is_empty();
    state_root(session, wants_nodes)
}

/// 部品1つの、状態に書く値。`Value` の木（照合に使う）と、ファイルへ流す書き出しの両方が使う。
struct NodeRow<'a> {
    name: &'a str,
    local: [f32; 12],
    parent: Option<u32>,
    triangles: u64,
    extent: Option<glam::Vec3>,
    volume: Option<f64>,
    closed: bool,
}

impl NodeRow<'_> {
    fn value(&self) -> Value {
        json!({
            "name": self.name,
            "local": self.local.iter().map(|v| f64::from(*v)).collect::<Vec<_>>(),
            "parent": self.parent,
            "triangles": self.triangles,
            "extent": self.extent.map(vec3_json),
            "volume": self.volume,
            "closed": self.closed,
            "features": [],
        })
    }

    /// `value` を `serde_json` の整形（字下げ2つ、項目は名前の順）で書いたものと同じバイト列を、
    /// 木を作らずに書く。部品の並びは根の1段下なので、字下げは4つから始まる。
    fn write(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        fn number(out: &mut impl std::io::Write, value: f32) -> std::io::Result<()> {
            serde_json::to_writer(out, &f64::from(value)).map_err(std::io::Error::other)
        }
        fn list(out: &mut impl std::io::Write, values: &[f32]) -> std::io::Result<()> {
            out.write_all(b"[\n")?;
            for (index, value) in values.iter().enumerate() {
                out.write_all(if index == 0 {
                    b"        "
                } else {
                    b",\n        "
                })?;
                number(out, *value)?;
            }
            out.write_all(b"\n      ]")
        }
        write!(
            out,
            "    {{\n      \"closed\": {},\n      \"extent\": ",
            self.closed
        )?;
        match self.extent {
            Some(extent) => list(out, &extent.to_array())?,
            None => out.write_all(b"null")?,
        }
        out.write_all(b",\n      \"features\": [],\n      \"local\": ")?;
        list(out, &self.local)?;
        out.write_all(b",\n      \"name\": ")?;
        serde_json::to_writer(&mut *out, &self.name).map_err(std::io::Error::other)?;
        out.write_all(b",\n      \"parent\": ")?;
        serde_json::to_writer(&mut *out, &self.parent).map_err(std::io::Error::other)?;
        write!(
            out,
            ",\n      \"triangles\": {},\n      \"volume\": ",
            self.triangles
        )?;
        serde_json::to_writer(&mut *out, &self.volume).map_err(std::io::Error::other)?;
        out.write_all(b"\n    }")
    }
}

/// 部品を番号の順に、状態に書く値にして渡す。閉じた形の検査は、同じ描画の並びを持つ部品を
/// 1回だけ行う（控えはこの呼び出しの間だけ持つ）。
fn for_each_node(session: &Session, mut each: impl FnMut(NodeRow<'_>)) {
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let mut shells: HashMap<Vec<u32>, ShellReport> = HashMap::new();
    for (index, node) in doc.nodes().iter().enumerate() {
        let draws = doc.draws(NodeId(index as u32));
        let key: Vec<u32> = draws.iter().map(|draw| draw.prim.0).collect();
        let shell = (!key.is_empty()).then(|| {
            *shells.entry(key).or_insert_with(|| {
                let prims: Vec<&Primitive> = draws
                    .iter()
                    .filter_map(|draw| doc.primitive(draw.prim))
                    .collect();
                let inspected = session.metrics.state_inspections.get();
                session.metrics.state_inspections.set(inspected + 1);
                solid::inspect(&prims, solid::DEFAULT_BUDGET)
            })
        });
        let (has_shape, shell_triangles) = (shell.is_some(), shell.map_or(0, |s| s.triangles));
        // 体積は部品の中の座標の値に、置き方の倍率（行列式の絶対値）を掛ける。
        // 倍精度で求める（単精度では、小さな倍率の行列式が 0 に丸まる）。
        let scale = glam::DMat3::from_cols_array(
            &glam::Mat3::from(node.world.matrix3)
                .to_cols_array()
                .map(f64::from),
        )
        .determinant()
        .abs();
        let size = node.world_aabb.max - node.world_aabb.min;
        // つぶれる置き方（大きさ 0 の軸がある・行列式が 0 か有限でない）では、形は厚みを失う。
        // 部品の中の座標では閉じていても、閉じた形とは答えず、体積も出さない。
        let shell = shell.filter(|_| scale > 0.0 && scale.is_finite());
        let triangles = shell_triangles;
        each(NodeRow {
            name: node.name.as_ref(),
            local: node.local.to_cols_array(),
            parent: node.parent.map(|parent| parent.0),
            triangles,
            extent: (has_shape && !node.world_aabb.is_empty()).then_some(size),
            volume: shell
                .and_then(|shell| shell.volume)
                .map(|volume| volume * scale),
            closed: shell.is_some_and(|shell| shell.is_closed()),
        });
    }
}

/// 状態をファイルへ書く。`write_json(path, &state_value(session))` と同じバイト列を、部品の
/// 一覧だけ木を作らずに流す（部品10万個で、木は 200 MB を越え、起動時間の測定の合図を遅くした）。
pub(in crate::automation) fn write_state(path: &Path, session: &Session) -> Result<(), String> {
    use std::io::Write as _;
    // 部品の一覧の場所に置く目印。制御文字は JSON の文字列の中で必ず `\u0001` と書かれるので、
    // 名前や注釈の本文とは重ならない。
    const MARK: &str = "\u{1}nodes\u{1}";
    let mut root = state_root(session, false);
    root["nodes"] = Value::String(MARK.to_owned());
    let text = serde_json::to_string_pretty(&root)
        .map_err(|err| format!("JSONにできませんでした: {err}"))?;
    let needle = format!("\"nodes\": {}", Value::String(MARK.to_owned()));
    session.check_output_path(path)?;
    let Some((head, tail)) = text.split_once(&needle) else {
        return write_json(path, &state_value(session));
    };
    write_replacing(path, |out| {
        out.write_all(head.as_bytes())?;
        out.write_all(b"\"nodes\": [")?;
        let mut count = 0_u64;
        let mut result = Ok(());
        for_each_node(session, |row| {
            if result.is_ok() {
                result = out
                    .write_all(if count == 0 { b"\n" } else { b",\n" })
                    .and_then(|()| row.write(out));
                count += 1;
            }
        });
        result?;
        out.write_all(if count == 0 { b"]" } else { b"\n  ]" })?;
        out.write_all(tail.as_bytes())?;
        out.write_all(b"\n")
    })
}

/// 同じフォルダの一時ファイルに書き終えてから、名前を替えて置く。途中で失敗したら一時ファイルを
/// 消し、前からあるファイルはそのまま残す。名前が現れた時点で中身は全部そろっている
/// （起動時間の測定は、この名前が現れるのを合図にする）。
fn write_replacing(
    path: &Path,
    body: impl FnOnce(&mut std::io::BufWriter<fs::File>) -> std::io::Result<()>,
) -> Result<(), String> {
    use std::io::Write as _;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| format!("フォルダを作れませんでした: {err}"))?;
    }
    let failed = |err: std::io::Error| format!("ファイルを書けませんでした: {err}");
    let (file, temp) = crate::exporter::create_temp(path)?;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
    body(&mut out).and_then(|()| out.flush()).map_err(failed)?;
    drop(out);
    temp.replace(path).map_err(failed)
}

fn state_root(session: &Session, with_nodes: bool) -> Value {
    let (texture_count, texture_failures) = session.texture_counts();
    let hidden = session.review.as_ref().map(|review| {
        review
            .visibility
            .hidden_own()
            .map(|id| id.0)
            .collect::<Vec<_>>()
    });
    let annotations = session.review.as_ref().map(|review| {
        review
            .annotations
            .iter()
            .map(|note| {
                json!({
                    "id": note.id,
                    "node": note.node.0,
                    "local_position": vec3_json(note.local_pos),
                    "local_normal": vec3_json(note.local_normal),
                    "text": note.text,
                })
            })
            .collect::<Vec<_>>()
    });
    let views = session.review.as_ref().map(|review| {
        review
            .views
            .iter()
            .map(|view| {
                json!({
                    "id": view.id,
                    "name": view.name,
                    "camera": camera_json(&view.camera),
                })
            })
            .collect::<Vec<_>>()
    });
    let mut nodes = Vec::new();
    if with_nodes {
        for_each_node(session, |row| nodes.push(row.value()));
    }
    let measure_points = session.doc.as_ref().map_or_else(Vec::new, |doc| {
        session
            .measurement
            .world_points(doc)
            .into_iter()
            .map(vec3_json)
            .collect::<Vec<_>>()
    });
    json!({
        "tool": tool_name(session.tool),
        "keys": keys_json(session),
        "transform": { "key_entry": session.key_entry().map(|entry| json!({
            "axis": keymove::axis_letter(entry.handle).to_ascii_lowercase(),
            "text": entry.text,
        })) },
        "nodes": nodes,
        "history": {
            "undo": session.history.len(),
            "can_redo": session.history.can_redo(),
            "bytes": session.history.bytes(),
            "doc_rev": session.history.doc_rev(),
            "review_rev": session.history.review_rev(),
        },
        "unsaved": session.has_unsaved(),
        "doc_unsaved": session.doc_unsaved(),
        "review_unsaved": session.review_unsaved(),
        // `selection` は基準の部品（選択が1個なら、その部品）。`selected` は選んだ部品の全部（昇順）。
        "selection": session.selection.map(|id| id.0),
        "selected": session.picked_sorted().iter().map(|id| id.0).collect::<Vec<_>>(),
        "selection_color": selection_color_json(session),
        "selection_texture": selection_texture_json(session),
        "hidden": hidden.unwrap_or_default(),
        "annotations": annotations.unwrap_or_default(),
        "views": views.unwrap_or_default(),
        "camera": camera_json(&session.camera),
        "display": display_name(session.display),
        "textures": {
            "total": texture_count,
            "displayed": session.textures.displayed(),
            "shrunk": session.textures.shrunk,
            "failed": texture_failures,
            "bytes": session.textures.bytes,
            "shown": session.textures_shown,
        },
        "measure": {
            "points": measure_points,
            "distance": crate::session::measure_distance(session).map(f64::from),
            "kinds": measure_kinds(session),
            "delta": crate::session::measure_delta(session).map(vec3_json),
            // 段階A：種類と、角度・円。値が決まらないときは `error` に理由が入る。
            "mode": measure_mode_name(session.measurement.mode),
            "angle_deg": crate::session::measure_angle(session)
                .and_then(Result::ok)
                .map(f64::from),
            "circle": crate::session::measure_circle(session).and_then(Result::ok).map(|circle| json!({
                "diameter": f64::from(circle.diameter),
                "center": vec3_json(circle.center),
                "normal": vec3_json(circle.normal),
            })),
            "error": crate::session::measure_failure(session).map(|error| error.message()),
        },
        // 直近の STL の書き出し（渡すための写し）の結果。無ければ `null`。断られたときは理由だけが入る。
        "export_copy": session.export_copy.as_ref().map(|copy| json!({
            "file": copy.path.file_name().map(|name| name.to_string_lossy().into_owned()),
            "unit": copy.unit.suffix(),
            "up": crate::session::export_stl::up_name(copy.up).to_lowercase(),
            "selected_only": copy.selected_only,
            "triangles": copy.triangles,
            "skipped": copy.degenerate + copy.collapsed,
            "collapsed": copy.collapsed,
            "open_edges": copy.open_edges,
            "open_parts": copy.open_parts,
            "repeated_faces": copy.repeated_faces,
            "flat_parts": copy.flat_parts,
            "hidden_parts": copy.hidden_parts,
            "size": copy.size.map(f64::from),
        })),
        "export_copy_error": session.export_copy_error,
        // 前提の単位（第2段階からの項目。表示の単位は `units`）。
        "unit": session.units.source.suffix(),
        "units": {
            "source": session.units.source.suffix(),
            "display": session.units.display.map(|unit| unit.suffix()),
            "stl": match session.source_kind {
                crate::session::SourceKind::Glb | crate::session::SourceKind::New => None,
                crate::session::SourceKind::Stl { unit, .. } => Some(unit.suffix()),
            },
        },
        "snap": {
            "enabled": session.snap.enabled,
            "candidate": session.snap_preview.map(|target| json!({
                "kind": snap_kind_name(target.kind),
                "world": vec3_json(target.world),
            })),
        },
        "section": session.section.map(|plane| json!({
            "axis": match plane.axis {
                model_reviewer_core::section::Axis::X => "x",
                model_reviewer_core::section::Axis::Y => "y",
                model_reviewer_core::section::Axis::Z => "z",
            },
            "offset": f64::from(plane.offset),
            "flipped": plane.flipped,
        })),
        // 開いているモデルの元の形式（`glb`・`stl`・`new`。STL と新規から書き出した後は `glb`）。
        "source_kind": match session.source_kind {
            crate::session::SourceKind::Glb => "glb",
            crate::session::SourceKind::Stl { .. } => "stl",
            crate::session::SourceKind::New => "new",
        },
        "stl_up": match session.source_kind {
            crate::session::SourceKind::Stl { up, .. } => Some(up.key()),
            crate::session::SourceKind::Glb | crate::session::SourceKind::New => None,
        },
        // 選んだ部品の外形と寸法（シーンの単位）。`selection` は第2段階からの番号の項目なので、
        // 意味を変えずに別の項目にした。
        "selection_dims": crate::session::selection_dims(session).map(|view| dims_json(&view)),
        "triangles": session.placed_triangles(),
        "grid": {
            "visible": session.grid_visible,
            "spacing": f64::from(model_reviewer_core::camera::grid_spacing(session.camera.distance)),
        },
    })
}

fn selection_texture_json(session: &Session) -> Option<Value> {
    use model_reviewer_core::scene::{NodeId, SceneRead};
    use model_reviewer_core::texture::UvMap;
    use std::fmt::Write;

    let doc = session.doc.as_ref()?;
    session.selection?;
    // 根の全部を数える。選択が1個なら、その部品と子孫（今までと同じ値）。
    let roots = session.selection_roots();
    let mut draws = roots
        .iter()
        .flat_map(|root| doc.subtree(*root))
        .map(NodeId)
        .flat_map(|id| doc.draws(id));
    let first: Vec<_> = draws
        .by_ref()
        .take(8)
        .map(|draw| {
            let tex = doc.tex_use(draw.tex?)?;
            let image = doc.image(tex.image?)?;
            let mut hash = String::with_capacity(16);
            for byte in &image.hash.0[..8] {
                write!(hash, "{byte:02x}").unwrap();
            }
            let (map, size) = match tex.map {
                UvMap::Unresolved { .. } => return None,
                UvMap::Vertex { .. } => ("uv", None),
                UvMap::Box { size, .. } => ("box", Some(size)),
            };
            Some(json!({ "hash": hash, "map": map, "size": size }))
        })
        .collect();
    Some(json!({"total": first.len() + draws.count(), "draws": first}))
}

fn selection_color_json(session: &Session) -> Option<Value> {
    use crate::session::{ColorState, color};
    let view = color::selection_color(session)?;
    let (state, srgb) = match view.state {
        ColorState::NoFaces => ("none", None),
        ColorState::One(rgb) => ("one", Some(model_reviewer_core::color::to_hex(rgb))),
        ColorState::Mixed { .. } => ("mixed", None),
    };
    // 根の全部を数える。選択が1個なら、その部品と子孫（今までと同じ値）。
    let roots = session.selection_roots();
    let linear: Vec<_> = color::root_colors(session.doc.as_ref()?, &roots)
        .take(8)
        .collect();
    Some(json!({ "state": state, "srgb": srgb, "linear": linear }))
}

fn keys_json(session: &Session) -> Value {
    let changed: serde_json::Map<String, Value> = Action::ALL
        .iter()
        .copied()
        .filter(|&action| session.keymap.is_changed(action))
        .map(|action| {
            (
                action.id().to_owned(),
                json!(session.keymap.chord(action).map(|c| c.to_file())),
            )
        })
        .collect();
    json!({
        "source": match session.store.source() {
            StoreSource::Default => "default",
            StoreSource::File => "file",
        },
        "saved": session.store.saves(),
        "changed": changed,
        "window": {
            "open": session.keys.open,
            "capture": session.keys.capture.map(Action::id),
            "conflict": session.keys.conflict.map(|c| c.holder.id()),
        },
    })
}

/// 開き直すと失われる履歴と、起動方法で決まる設定の出どころ・保存可否だけを除く。
pub(super) fn comparable(mut state: Value) -> Value {
    if let Some(root) = state.as_object_mut() {
        root.remove("history");
        // STL の写しの結果は、作業の状態ではない（書いても作業の対象は変わらない）。
        root.remove("export_copy");
        root.remove("export_copy_error");
        if let Some(keys) = root.get_mut("keys").and_then(Value::as_object_mut) {
            keys.remove("source");
            keys.remove("saved");
        }
    }
    state
}

fn dims_json(view: &crate::session::DimsView) -> Value {
    use model_reviewer_core::shapes::Dims;
    let dims = view
        .shape
        .and_then(|shape| shape.dims)
        .map(|dims| match dims {
            Dims::Cube { x, y, z } => {
                json!({ "kind": "cube", "x": f64::from(x), "y": f64::from(y), "z": f64::from(z) })
            }
            Dims::Sphere { d } => json!({ "kind": "sphere", "d": f64::from(d) }),
            Dims::Cylinder { d, h } => {
                json!({ "kind": "cylinder", "d": f64::from(d), "h": f64::from(h) })
            }
            Dims::Plane { x, z } => {
                json!({ "kind": "plane", "x": f64::from(x), "z": f64::from(z) })
            }
        });
    json!({
        "count": view.count,
        "extent": view.extent.map(|e| [f64::from(e[0]), f64::from(e[1]), f64::from(e[2])]),
        "editable": view.shape.is_some_and(|shape| shape.dims.is_some() && shape.blocked.is_none()),
        "dims": dims,
    })
}

/// 置いた点の種類（置いた数だけ）。
fn measure_kinds(session: &Session) -> Vec<&'static str> {
    let placed = session.measurement.placed();
    placed
        .into_iter()
        .map(|(_, kind)| snap_kind_name(kind))
        .collect()
}

fn measure_mode_name(mode: model_reviewer_core::measure::MeasureMode) -> &'static str {
    use model_reviewer_core::measure::MeasureMode;
    match mode {
        MeasureMode::Distance => "distance",
        MeasureMode::Angle => "angle",
        MeasureMode::Circle => "circle",
    }
}

fn snap_kind_name(kind: model_reviewer_core::snap::SnapKind) -> &'static str {
    use model_reviewer_core::snap::SnapKind;
    match kind {
        SnapKind::Vertex => "vertex",
        SnapKind::Edge => "edge",
        SnapKind::Face => "face",
    }
}

fn tool_name(tool: model_reviewer_core::gizmo::Tool) -> &'static str {
    use model_reviewer_core::gizmo::Tool;
    match tool {
        Tool::Select => "select",
        Tool::Move => "move",
        Tool::Rotate => "rotate",
        Tool::Scale => "scale",
        Tool::Shape => "shape",
        Tool::Measure => "measure",
        Tool::Annotate => "annotate",
    }
}

/// 親に対する行列。列ごと（X軸・Y軸・Z軸・位置）の12個。
fn display_name(mode: model_reviewer_render::DisplayMode) -> &'static str {
    use model_reviewer_render::DisplayMode;
    match mode {
        DisplayMode::Faces => "faces",
        DisplayMode::FacesAndLines => "faces_and_lines",
        DisplayMode::Lines => "lines",
        DisplayMode::XRay => "xray",
    }
}

fn camera_json(camera: &model_reviewer_core::camera::OrbitCamera) -> Value {
    json!({
        "target": [f64::from(camera.target.x), f64::from(camera.target.y), f64::from(camera.target.z)],
        "yaw": f64::from(camera.yaw),
        "pitch": f64::from(camera.pitch),
        "distance": f64::from(camera.distance),
        "fov_y": f64::from(camera.fov_y),
        "projection": match camera.projection {
            model_reviewer_core::camera::Projection::Perspective => "perspective",
            model_reviewer_core::camera::Projection::Orthographic => "orthographic",
        },
    })
}

fn vec3_json(value: glam::Vec3) -> Value {
    json!([f64::from(value.x), f64::from(value.y), f64::from(value.z)])
}

pub(in crate::automation) fn values_match(
    actual: &Value,
    expected: &Value,
    tolerance: f64,
    path: &str,
) -> Result<(), String> {
    match (actual, expected) {
        (Value::Number(left), Value::Number(right)) => {
            if numbers_match(left, right, tolerance) {
                Ok(())
            } else {
                Err(format!("{path} が一致しません: {left} と {right}"))
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                return Err(format!(
                    "{path} の長さが一致しません: {} と {}",
                    left.len(),
                    right.len()
                ));
            }
            for (index, (actual_item, expected_item)) in left.iter().zip(right).enumerate() {
                values_match(
                    actual_item,
                    expected_item,
                    tolerance,
                    &format!("{path}[{index}]"),
                )?;
            }
            Ok(())
        }
        (Value::Object(left), Value::Object(right)) => {
            let mut left_keys: Vec<&String> = left.keys().collect();
            let mut right_keys: Vec<&String> = right.keys().collect();
            left_keys.sort();
            right_keys.sort();
            if left_keys != right_keys {
                return Err(format!("{path} の項目が一致しません"));
            }
            for key in left_keys {
                values_match(&left[key], &right[key], tolerance, &format!("{path}.{key}"))?;
            }
            Ok(())
        }
        _ if actual == expected => Ok(()),
        _ => Err(format!("{path} の型または値が一致しません")),
    }
}

pub(in crate::automation) fn numbers_match(
    actual: &serde_json::Number,
    expected: &serde_json::Number,
    tolerance: f64,
) -> bool {
    match (actual.as_f64(), expected.as_f64()) {
        (Some(left), Some(right)) => {
            if left.is_nan() && right.is_nan() {
                return true;
            }
            if !left.is_finite() || !right.is_finite() {
                return left == right;
            }
            (left - right).abs() <= tolerance
        }
        _ => actual == expected,
    }
}

pub(in crate::automation) fn save_png(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    let width = u32::try_from(image.size[0]).map_err(|_| "画像の幅が大きすぎます".to_owned())?;
    let height = u32::try_from(image.size[1]).map_err(|_| "画像の高さが大きすぎます".to_owned())?;
    if width == 0 || height == 0 {
        return Err("画像が空です".to_owned());
    }
    let mut bytes = Vec::with_capacity(image.pixels.len().saturating_mul(4));
    for pixel in &image.pixels {
        bytes.extend(pixel.to_srgba_unmultiplied());
    }
    let buffer = image::RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| "画像の寸法と画素数が一致しません".to_owned())?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("画像のフォルダを作れませんでした: {err}"))?;
    }
    buffer
        .save(path)
        .map_err(|err| format!("画像を保存できませんでした: {err}"))
}

pub(in crate::automation) fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    // 文字列に組み立てずに、ファイルへ流す。部品10万個の状態は 40 MB あり、起動時間の測定の
    // 合図にも使うので、同じ大きさの文字列をもう1つ持たない。書くバイト列は前と同じ。
    use std::io::Write as _;
    write_replacing(path, |writer| {
        serde_json::to_writer_pretty(&mut *writer, value).map_err(std::io::Error::other)?;
        writer.write_all(b"\n")
    })
}

pub(in crate::automation) fn elapsed_ms(started: Option<Instant>) -> u64 {
    let Some(started) = started else {
        return 0;
    };
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(in crate::automation) fn format_secs(duration: Duration) -> String {
    let secs = duration.as_secs_f64();
    if secs.fract() == 0.0 && secs <= u64::MAX as f64 {
        format!("{}", duration.as_secs())
    } else {
        format!("{secs}")
    }
}

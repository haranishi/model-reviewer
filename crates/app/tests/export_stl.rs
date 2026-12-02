//! STL の書き出し（渡すための写し）。作業の対象を変えないこと、保存先の保護、断る場合、やめる、
//! 範囲と非表示の数、小窓。GPU は使わない。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use glam::Vec3;
use model_reviewer::automation::WidgetFrame;
use model_reviewer::command::{Command, ExportChoice, ExportFormat, StlChoice, UnitLabel, UpAxis};
use model_reviewer::exporter::ExportHooks;
use model_reviewer::loader::{LoadOptions, LoadPhase};
use model_reviewer::session::export_stl::{
    CANCELLED, DONE, NO_SELECTED_TRIANGLES, NO_VISIBLE_TRIANGLES, StlCopy,
};
use model_reviewer::session::{Session, SourceKind};
use model_reviewer::ui::export_panel::{self, ExportPanelInput};
use model_reviewer_core::gizmo::decompose;
use model_reviewer_core::math::Aabb;
use model_reviewer_core::scene::{NodeId, SceneRead};
use model_reviewer_stl::file_len;
use model_reviewer_testdata::sample_glb;

const AXLE_FRONT: NodeId = NodeId(2);
const WHEEL_FL: NodeId = NodeId(3);
const WHEEL_FR: NodeId = NodeId(4);
const ARM: NodeId = NodeId(9);

const MM_Z: StlChoice = StlChoice {
    unit: UnitLabel::Mm,
    up: UpAxis::Z,
    selected_only: false,
};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("export-stl-tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn pump_load(session: &mut Session) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let _ = session.poll_loader();
        let settled = matches!(session.load, LoadPhase::Idle | LoadPhase::Failed(_));
        let pick_ready = session.model.is_none() || session.pick_index.is_some();
        if settled && pick_ready && session.loading_file_name.is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "読み込みが終わりません");
        thread::sleep(Duration::from_millis(2));
    }
}

fn pump_export(session: &mut Session) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while session.is_exporting() {
        let _ = session.poll_exporter();
        assert!(Instant::now() < deadline, "書き出しが終わりません");
        thread::sleep(Duration::from_millis(2));
    }
}

fn open_sample(dir: &Path) -> (Session, PathBuf) {
    let path = dir.join("sample.glb");
    std::fs::write(&path, sample_glb()).unwrap();
    let mut session = Session::default();
    session.apply(Command::OpenModel(path.clone()));
    pump_load(&mut session);
    assert!(session.model.is_some(), "{}", session.status_text);
    (session, path)
}

fn export(session: &mut Session, path: &Path, choice: StlChoice) {
    session.apply(Command::ExportStl {
        path: path.to_path_buf(),
        choice,
    });
    pump_export(session);
}

fn copy_of(session: &Session) -> &StlCopy {
    session.export_copy.as_ref().unwrap_or_else(|| {
        panic!(
            "書けていない: {:?} {}",
            session.export_copy_error, session.status_text
        )
    })
}

fn triangles_of(session: &Session, ids: impl IntoIterator<Item = NodeId>) -> u64 {
    let doc = session.doc.as_ref().unwrap();
    ids.into_iter()
        .flat_map(|id| doc.draws(id).iter())
        .map(|draw| (doc.primitive(draw.prim).unwrap().indices.len() / 3) as u64)
        .sum()
}

fn all_nodes(session: &Session) -> impl Iterator<Item = NodeId> + use<> {
    (0..session.doc.as_ref().unwrap().node_count() as u32).map(NodeId)
}

/// 頂点から求めた外形（部品の外形の箱を回した値ではなく、STL に書く座標と同じ求め方）。
fn exact_bounds(session: &Session) -> Aabb {
    let doc = session.doc.as_ref().unwrap();
    let mut out = Aabb::empty();
    for id in all_nodes(session) {
        let world = doc.node(id).unwrap().world;
        for draw in doc.draws(id) {
            for vertex in &doc.primitive(draw.prim).unwrap().vertices {
                let point = world.transform_point3(Vec3::from_array(vertex.position));
                out.min = out.min.min(point);
                out.max = out.max.max(point);
            }
        }
    }
    out
}

fn has_tmp_files(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2.0e-6 * a.abs().max(b.abs()).max(1.0e-3)
}

#[test]
fn copy_keeps_target_unsaved_mark_and_history() {
    let dir = scratch("keeps");
    let (mut session, glb) = open_sample(&dir);
    // 形を編集して「未書き出し」にしておく。
    session.apply(Command::Select(Some(ARM)));
    let mut trs = decompose(&session.doc.as_ref().unwrap().node(ARM).unwrap().local).unwrap();
    trs.translation += Vec3::new(0.25, 0.0, 0.0);
    session.apply(Command::CommitLocal(trs));
    session.apply(Command::Select(None));
    assert!(session.doc_unsaved());
    let (model_ref, history_len, doc_rev) = (
        session.model_ref.clone(),
        session.history.len(),
        session.history.doc_rev(),
    );
    let review = session.review.clone();
    let bounds = exact_bounds(&session);
    let total = triangles_of(&session, all_nodes(&session));

    let out = dir.join("copy.stl");
    export(&mut session, &out, MM_Z);
    let copy = copy_of(&session).clone();
    assert_eq!(session.status_text, DONE);
    assert_eq!(
        session.dialog.as_ref().unwrap().title,
        "STL を書き出しました"
    );
    // 作業の対象・未書き出しの印・履歴・レビューは変わらない。
    assert_eq!(session.model_ref, model_ref);
    // 開いたモデルの場所は、解決した形で覚える（Windows では `\\?\` が付く）。
    assert_eq!(
        session.model_ref.as_ref().unwrap().path,
        std::fs::canonicalize(&glb).unwrap()
    );
    assert!(session.doc_unsaved());
    assert_eq!(session.history.len(), history_len);
    assert_eq!(session.history.doc_rev(), doc_rev);
    assert_eq!(session.review, review);
    assert_eq!(session.source_kind, SourceKind::Glb);
    assert!(!session.review_unsaved());

    // ファイル: 長さとヘッダと数。
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(bytes.len() as u64, file_len(copy.triangles));
    assert!(bytes.starts_with(b"model-reviewer binary STL UNITS=mm UP=Z\0"));
    assert_eq!(copy.triangles + copy.degenerate + copy.collapsed, total);
    assert_eq!(
        (copy.unit, copy.up, copy.hidden_parts),
        (UnitLabel::Mm, UpAxis::Z, 0)
    );
    // 外形は、シーンの (x, y, z) がファイルの (x, −z, y) で、1,000 倍。
    let size = bounds.max - bounds.min;
    for (file, scene) in [(0, size.x), (1, size.z), (2, size.y)] {
        assert!(
            close(copy.size[file], scene * 1000.0),
            "{:?} {size}",
            copy.size
        );
    }
    assert!(!has_tmp_files(&dir));

    // 書いた STL は「開いたファイル」に入らない。同じ場所へもう一度書ける。同じ入力なら同じバイト列。
    export(&mut session, &out, MM_Z);
    assert_eq!(copy_of(&session), &copy);
    assert_eq!(std::fs::read(&out).unwrap(), bytes);

    // m と Y で書くと、外形はシーンと同じ値になる。
    let meters = dir.join("meters.stl");
    let choice = StlChoice {
        unit: UnitLabel::M,
        up: UpAxis::Y,
        selected_only: false,
    };
    export(&mut session, &meters, choice);
    let copy_m = copy_of(&session).clone();
    for (axis, scene) in [size.x, size.y, size.z].into_iter().enumerate() {
        assert!(close(copy_m.size[axis], scene), "{:?} {size}", copy_m.size);
    }

    // 同じ単位と向きで開き直すと、外形と三角形の数が合う。
    let mut reopened = Session::default();
    reopened.open_model_with(
        out.clone(),
        LoadOptions {
            stl_unit: Some(UnitLabel::Mm),
            stl_up: Some(UpAxis::Z),
        },
    );
    pump_load(&mut reopened);
    assert!(reopened.model.is_some(), "{}", reopened.status_text);
    let again = exact_bounds(&reopened);
    // 許す差は、モデルの大きさに対して 1e-6（単位の換算を行って戻すときの丸め）。
    let slack = 1.0e-6 * size.max_element();
    assert!(
        (again.min - bounds.min).abs().max_element() <= slack
            && (again.max - bounds.max).abs().max_element() <= slack,
        "{again:?} {bounds:?}"
    );
    assert_eq!(
        triangles_of(&reopened, all_nodes(&reopened)),
        copy.triangles
    );
}

#[test]
fn opened_and_protected_files_are_refused() {
    let dir = scratch("refuse");
    let (mut session, glb) = open_sample(&dir);
    let original = std::fs::read(&glb).unwrap();

    // 開いたファイルそのもの。
    export(&mut session, &glb, MM_Z);
    assert!(session.export_copy.is_none());
    let reason = session.export_copy_error.clone().unwrap();
    assert!(
        reason.contains("開いたファイルへは書き出せません"),
        "{reason}"
    );
    assert_eq!(session.dialog.as_ref().unwrap().title, "書き出せません");
    assert!(session.export_failed());
    assert_eq!(std::fs::read(&glb).unwrap(), original);

    // 内容が、開いたモデルと同じファイル。
    let twin = dir.join("twin.stl");
    std::fs::write(&twin, &original).unwrap();
    export(&mut session, &twin, MM_Z);
    assert!(session.export_copy.is_none());
    let reason = session.export_copy_error.clone().unwrap();
    assert!(reason.contains("内容が"), "{reason}");
    assert_eq!(std::fs::read(&twin).unwrap(), original);
    assert!(!has_tmp_files(&dir));
    // 断っても、自動操作の待ちを止める印（GLB の失敗）は立てない。作業はそのまま続けられる。
    assert_eq!(session.export_error(), None);
    assert!(!session.is_exporting());

    // 別の名前なら書ける。断った理由は消える。
    export(&mut session, &dir.join("ok.stl"), MM_Z);
    assert!(session.export_copy.is_some());
    assert_eq!(session.export_copy_error, None);
    assert!(!session.export_failed());
}

/// 書き出した GLB（作業の対象）と、保存した・読み込んだレビューは、STL の保存先にできない。
#[test]
fn working_glb_and_reviews_are_refused() {
    let dir = scratch("working");
    let (mut session, _) = open_sample(&dir);
    let refused = |session: &mut Session, target: &Path| {
        let before = std::fs::read(target).unwrap();
        export(session, target, MM_Z);
        assert!(session.export_copy.is_none(), "{}", target.display());
        let reason = session.export_copy_error.clone().unwrap();
        assert!(reason.contains("別の名前を選んでください"), "{reason}");
        assert_eq!(std::fs::read(target).unwrap(), before);
        assert!(!has_tmp_files(target.parent().unwrap()));
    };

    let work = dir.join("work.glb");
    session.apply(Command::ExportGlb(work.clone()));
    pump_export(&mut session);
    assert_eq!(session.export_error(), None);
    assert!(std::fs::read(&work).unwrap().starts_with(b"glTF"));
    refused(&mut session, &work);

    let review = dir.join("review.json");
    session.apply(Command::SaveReview(review.clone()));
    assert!(review.is_file(), "{}", session.status_text);
    refused(&mut session, &review);
    // GLB の書き出しも、保存したレビューを置き換えない。
    let before = std::fs::read(&review).unwrap();
    session.apply(Command::ExportGlb(review.clone()));
    pump_export(&mut session);
    assert!(session.export_error().is_some());
    assert_eq!(std::fs::read(&review).unwrap(), before);

    // 別の起動でレビューを読み込んだ場合。
    let mut other = Session::default();
    other.apply(Command::LoadReview(review.clone()));
    pump_load(&mut other);
    assert!(other.model.is_some(), "{}", other.status_text);
    refused(&mut other, &review);
    refused(&mut other, &work);
}

#[test]
fn nothing_to_write_is_refused_without_a_file() {
    let dir = scratch("empty");
    let (mut session, _) = open_sample(&dir);
    let out = dir.join("none.stl");
    let selected = StlChoice {
        selected_only: true,
        ..MM_Z
    };

    // 何も選んでいないのに「選んだ部品だけ」。
    export(&mut session, &out, selected);
    assert_eq!(
        session.export_copy_error.as_deref(),
        Some(NO_SELECTED_TRIANGLES)
    );
    // 選んだ部品が非表示。
    session.apply(Command::Select(Some(WHEEL_FL)));
    session.apply(Command::SetVisible {
        node: WHEEL_FL,
        visible: false,
    });
    export(&mut session, &out, selected);
    assert_eq!(
        session.export_copy_error.as_deref(),
        Some(NO_SELECTED_TRIANGLES)
    );
    // 全部が非表示。
    session.apply(Command::SetVisible {
        node: NodeId(0),
        visible: false,
    });
    export(&mut session, &out, MM_Z);
    assert_eq!(
        session.export_copy_error.as_deref(),
        Some(NO_VISIBLE_TRIANGLES)
    );
    assert!(session.export_copy.is_none());
    assert!(!out.exists());
    assert!(!has_tmp_files(&dir));
    assert_eq!(session.metrics.stl_exports, 0);
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let dir = scratch("cancel");
    let (mut session, _) = open_sample(&dir);
    let (entered, release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, gate) = (Arc::clone(&entered), Arc::clone(&release));
    session.set_export_hooks(ExportHooks {
        before_write: Some(Arc::new(move || {
            seen.store(true, Ordering::Release);
            while !gate.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })),
        ..ExportHooks::default()
    });
    let out = dir.join("cancelled.stl");
    std::fs::write(&out, b"keep me").unwrap();
    session.apply(Command::ExportStl {
        path: out.clone(),
        choice: MM_Z,
    });
    assert!(session.is_exporting());
    assert!(session.stl_progress().is_some());
    // 書き出し中は編集を受け付けない（GLB と同じ）。
    assert!(session.edits_locked());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    session.apply(Command::CancelExport);
    release.store(true, Ordering::Release);
    pump_export(&mut session);
    assert_eq!(session.status_text, CANCELLED);
    assert!(session.export_copy.is_none());
    assert_eq!(session.export_copy_error, None);
    // 前からあったファイルはそのまま。一時ファイルも残らない。
    assert_eq!(std::fs::read(&out).unwrap(), b"keep me");
    assert!(!has_tmp_files(&dir));
    // やめた後は、ふつうに書ける。
    session.set_export_hooks(ExportHooks::default());
    export(&mut session, &out, MM_Z);
    assert!(session.export_copy.is_some());
    assert_eq!(session.metrics.stl_exports, 2);
}

#[test]
fn selected_parts_only_and_hidden_parts_are_counted() {
    let dir = scratch("scope");
    let (mut session, _) = open_sample(&dir);
    let total = triangles_of(&session, all_nodes(&session));
    let (fl, fr) = (
        triangles_of(&session, [WHEEL_FL]),
        triangles_of(&session, [WHEEL_FR]),
    );
    assert!(fl > 0 && fr > 0);
    let selected = StlChoice {
        selected_only: true,
        ..MM_Z
    };

    // 親を選ぶと、その下の見えている部品を書く。
    session.apply(Command::Select(Some(AXLE_FRONT)));
    export(&mut session, &dir.join("axle.stl"), selected);
    let copy = copy_of(&session);
    let axle = triangles_of(
        &session,
        session
            .doc
            .as_ref()
            .unwrap()
            .subtree(AXLE_FRONT)
            .map(NodeId),
    );
    assert_eq!(copy.triangles + copy.degenerate + copy.collapsed, axle);
    assert!(copy.selected_only);
    assert_eq!(copy.hidden_parts, 0);

    // 非表示の部品は書かず、数を結果に出す。
    session.apply(Command::SetVisible {
        node: WHEEL_FR,
        visible: false,
    });
    export(&mut session, &dir.join("axle-hidden.stl"), selected);
    let copy = copy_of(&session);
    assert_eq!(copy.triangles + copy.degenerate + copy.collapsed, axle - fr);
    assert_eq!(copy.hidden_parts, 1);
    export(&mut session, &dir.join("all-hidden.stl"), MM_Z);
    let copy = copy_of(&session).clone();
    assert_eq!(
        copy.triangles + copy.degenerate + copy.collapsed,
        total - fr
    );
    assert_eq!(copy.hidden_parts, 1);
    assert!(!copy.selected_only);
    let body = &session.dialog.as_ref().unwrap().body;
    assert!(body.contains("非表示の部品 1 個は含めていません"), "{body}");
    assert!(body.contains("色・画像・名前・親子・注釈は STL に入りません"));
    assert!(body.contains("続きの作業は GLB に書き出してください"));
    assert!(body.contains("単位 mm・Z が上"), "{body}");
    assert!(body.contains("外形 "), "{body}");
    // 検査は部品ごと。同じ描画の並びは1回だけなので、部品の数より多くはならない。
    assert!(session.metrics.shell_inspections > 0);
    assert!(session.metrics.stl_inspect.is_some() && session.metrics.stl_write.is_some());
}

#[test]
fn closed_is_judged_on_what_was_written_and_says_it_is_per_part() {
    use model_reviewer::session::export_stl::result_lines;
    use model_reviewer_core::gizmo::Trs;
    use model_reviewer_core::shapes::ShapeKind;

    let dir = scratch("closed");
    let (mut session, _) = open_sample(&dir);
    let selected = StlChoice {
        selected_only: true,
        ..MM_Z
    };
    // 足した立方体だけを書く。閉じている。結果の文は、部品ごとの検査だと分かる。
    session.apply(Command::AddShape(ShapeKind::Cube));
    export(&mut session, &dir.join("box.stl"), selected);
    let copy = copy_of(&session).clone();
    assert_eq!((copy.triangles, copy.open_parts), (12, 0));
    let lines = result_lines(&copy, false);
    assert!(
        lines.contains(&"部品ごとに調べて、どれも閉じた形です".to_owned()),
        "{lines:?}"
    );

    // 1軸をごく薄くつぶして、離れた所へ置く（画面からは倍率 0 にできないが、座標の丸めで
    // 同じことが起きる）。横の面は書かれず、残るのは貼り合わさった表と裏。
    session.apply(Command::CommitLocal(Trs {
        translation: Vec3::new(0.0, 1000.0, 0.0),
        scale: Vec3::new(1.0, 1.0e-20, 1.0),
        ..Trs::default()
    }));
    assert!(
        session.status_text.contains("確定しました"),
        "{}",
        session.status_text
    );
    export(&mut session, &dir.join("flat.stl"), selected);
    let copy = copy_of(&session).clone();
    assert_eq!((copy.triangles, copy.collapsed), (4, 8));
    assert_eq!((copy.open_parts, copy.flat_parts), (1, 1));
    let lines = result_lines(&copy, false);
    assert!(
        lines.contains(&"閉じていない部品が 1 個あります（厚みの無い部品 1 個）".to_owned()),
        "{lines:?}"
    );

    // 文の組み立て。辺と面の数は、あるものだけを並べる。
    let mixed = StlCopy {
        open_parts: 1_200,
        open_edges: 4_800,
        repeated_faces: 2,
        flat_parts: 0,
        ..copy
    };
    assert!(
        result_lines(&mixed, false).contains(
            &"閉じていない部品が 1,200 個あります（すき間か重なりのある辺 4,800 本、重なった面 2 組）"
                .to_owned()
        ),
        "{:?}",
        result_lines(&mixed, false)
    );
}

#[test]
fn the_shape_check_shows_progress_and_can_be_cancelled() {
    use model_reviewer::session::export_stl::StlProgress;
    use model_reviewer::ui::status::stl_progress_label;

    // 同じ三角形を 14 万枚持つ、部品1つの STL。検査の区切り（65,536 枚）を2回またぐ。
    const COUNT: u32 = 140_000;
    let dir = scratch("inspect-cancel");
    let mut bytes = vec![0u8; 80];
    bytes.extend_from_slice(&COUNT.to_le_bytes());
    let mut record = Vec::new();
    for value in [
        0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
    ] {
        record.extend_from_slice(&value.to_le_bytes());
    }
    record.extend_from_slice(&[0, 0]);
    for _ in 0..COUNT {
        bytes.extend_from_slice(&record);
    }
    let source = dir.join("many.stl");
    std::fs::write(&source, bytes).unwrap();
    let mut session = Session::default();
    session.apply(Command::OpenModel(source));
    pump_load(&mut session);
    assert!(session.model.is_some(), "{}", session.status_text);

    let (entered, release, wrote) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, gate, reached) = (
        Arc::clone(&entered),
        Arc::clone(&release),
        Arc::clone(&wrote),
    );
    session.set_export_hooks(ExportHooks {
        inspecting: Some(Arc::new(move || {
            seen.store(true, Ordering::Release);
            while !gate.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })),
        before_write: Some(Arc::new(move || reached.store(true, Ordering::Release))),
        ..ExportHooks::default()
    });
    let out = dir.join("out.stl");
    session.apply(Command::ExportStl {
        path: out.clone(),
        choice: MM_Z,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !entered.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    // 検査の途中。進み具合は「調べています」で、部品の中の進みが届いている。
    let _ = session.poll_exporter();
    let progress = session.stl_progress().unwrap();
    assert!(progress.inspecting, "{progress:?}");
    assert_eq!(progress.total, u64::from(COUNT));
    assert!(
        progress.done > 0 && progress.done < progress.total,
        "{progress:?}"
    );
    assert!(stl_progress_label(progress).starts_with("STL の形を調べています "));
    let writing = StlProgress {
        inspecting: false,
        done: 1,
        total: 2,
    };
    assert_eq!(stl_progress_label(writing), "STL を書き出し中 50%");

    // 検査の途中でやめる。書く段へ進まず、何も残らない。
    session.apply(Command::CancelExport);
    release.store(true, Ordering::Release);
    pump_export(&mut session);
    assert_eq!(session.status_text, CANCELLED);
    assert!(!wrote.load(Ordering::Acquire), "検査の後の段まで進んだ");
    assert!(!out.exists());
    assert!(!has_tmp_files(&dir));
}

/// 小さな部品が並ぶモデルでも、検査の進み具合は部品をまたいで進む（直す前は、部品ごとに数え
/// 直すので、200 面の部品が何個あっても 0% のまま書き込みへ移った）。
#[test]
fn the_shape_check_counts_progress_across_small_parts() {
    let dir = scratch("inspect-many-parts");
    let source = dir.join("many.glb");
    // 200 面の部品が 400 個（8 万枚）。知らせる間隔（65,536 枚）を、部品の切れ目で1回またぐ。
    std::fs::write(
        &source,
        model_reviewer_testdata::stress_glb(400, 200).unwrap(),
    )
    .unwrap();
    let mut session = Session::default();
    session.apply(Command::OpenModel(source));
    pump_load(&mut session);
    assert!(session.model.is_some(), "{}", session.status_text);
    let (entered, release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, gate) = (Arc::clone(&entered), Arc::clone(&release));
    session.set_export_hooks(ExportHooks {
        inspecting: Some(Arc::new(move || {
            seen.store(true, Ordering::Release);
            while !gate.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })),
        ..ExportHooks::default()
    });
    let out = dir.join("out.stl");
    session.apply(Command::ExportStl {
        path: out.clone(),
        choice: MM_Z,
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while !entered.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "検査の進み具合が一度も届かない");
        let _ = session.poll_exporter();
        thread::sleep(Duration::from_millis(1));
    }
    let _ = session.poll_exporter();
    let progress = session.stl_progress().unwrap();
    assert!(progress.inspecting, "{progress:?}");
    assert_eq!(progress.total, 80_000);
    assert!(
        progress.done >= 65_536 && progress.done < progress.total,
        "{progress:?}"
    );
    release.store(true, Ordering::Release);
    pump_export(&mut session);
    assert!(out.is_file(), "{}", session.status_text);
    // 並んだ同じ形状は、直前の結果を使い回す（調べた回数は部品の数より少ない）。
    assert!(session.metrics.shell_inspections < 400);
    // 形状は開いた格子なので、どの部品も閉じていない（使い回した部品も数える）。
    assert_eq!(copy_of(&session).open_parts, 400);
}

// ---- 小窓「書き出し」

struct Probe {
    input: ExportPanelInput,
    out: Vec<Command>,
}

fn harness(input: ExportPanelInput) -> Harness<'static, Probe> {
    Harness::builder()
        .with_size(egui::vec2(960.0, 600.0))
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
                export_panel::show(ui, &probe.input, &mut out);
                // 画面と同じく、選んだものは次のフレームの入力に入る。
                for command in &out {
                    if let Command::SetExportChoice(choice) = command {
                        probe.input.choice = *choice;
                    }
                }
                probe.out.extend(out);
            },
            Probe {
                input,
                out: Vec::new(),
            },
        )
}

fn widget(harness: &Harness<'static, Probe>, name: &str) -> Option<egui::Rect> {
    let frame = harness
        .ctx
        .data(|data| data.get_temp::<WidgetFrame>(egui::Id::NULL))
        .unwrap_or_default();
    frame
        .entries()
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| egui::Rect::from_min_max(entry.min.into(), entry.max.into()))
}

fn click(harness: &mut Harness<'static, Probe>, name: &str) -> Vec<Command> {
    harness.state_mut().out.clear();
    let pos = widget(harness, name)
        .unwrap_or_else(|| panic!("{name} が登録されていない"))
        .center();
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
    harness.state().out.clone()
}

#[test]
fn panel_buttons_push_commands() {
    let mut harness = harness(ExportPanelInput {
        choice: ExportChoice::default(),
        picked: 0,
    });
    harness.run();
    // はじめは GLB。STL の欄は出ない。
    assert!(widget(&harness, export_panel::UNIT_MM).is_none());
    assert_eq!(
        click(&mut harness, export_panel::CHOOSE),
        vec![Command::ExportGlbDialog]
    );
    assert_eq!(
        click(&mut harness, export_panel::CLOSE),
        vec![Command::CloseExportPanel]
    );
    let stl = ExportChoice {
        format: ExportFormat::Stl,
        stl: StlChoice::default(),
    };
    assert_eq!(
        click(&mut harness, export_panel::FORMAT_STL),
        vec![Command::SetExportChoice(stl)]
    );
    // STL にすると、単位・向き・範囲が出る。初期値は mm・Z・見えている全部。
    for name in [
        export_panel::UNIT_MM,
        export_panel::UNIT_CM,
        export_panel::UNIT_M,
        export_panel::UP_Z,
        export_panel::UP_Y,
        export_panel::SCOPE_ALL,
        export_panel::SCOPE_SELECTED,
    ] {
        assert!(widget(&harness, name).is_some(), "{name}");
    }
    assert_eq!(
        click(&mut harness, export_panel::CHOOSE),
        vec![Command::ExportStlDialog]
    );
    let mut expected = stl;
    expected.stl.unit = UnitLabel::Cm;
    assert_eq!(
        click(&mut harness, export_panel::UNIT_CM),
        vec![Command::SetExportChoice(expected)]
    );
    expected.stl.up = UpAxis::Y;
    assert_eq!(
        click(&mut harness, export_panel::UP_Y),
        vec![Command::SetExportChoice(expected)]
    );
    // 何も選んでいなければ、「選んだ部品だけ」は押せない。
    assert_eq!(click(&mut harness, export_panel::SCOPE_SELECTED), vec![]);
    harness.state_mut().input.picked = 2;
    harness.run();
    expected.stl.selected_only = true;
    assert_eq!(
        click(&mut harness, export_panel::SCOPE_SELECTED),
        vec![Command::SetExportChoice(expected)]
    );
    // 選択が無くなったら、実際に使う範囲は「見えている全部」に戻る。
    assert!(!export_panel::effective_stl(expected.stl, 0).selected_only);
    assert!(export_panel::effective_stl(expected.stl, 1).selected_only);
}

#[test]
fn panel_opens_from_the_command_and_remembers_unit_and_up() {
    let dir = scratch("panel");
    let (mut session, _) = open_sample(&dir);
    assert!(!session.export_panel);
    session.apply(Command::OpenExportPanel);
    assert!(session.export_panel);
    assert_eq!(session.export_choice, ExportChoice::default());
    let chosen = ExportChoice {
        format: ExportFormat::Stl,
        stl: StlChoice {
            unit: UnitLabel::Cm,
            up: UpAxis::Y,
            selected_only: false,
        },
    };
    session.apply(Command::SetExportChoice(chosen));
    session.apply(Command::CloseExportPanel);
    assert!(!session.export_panel);
    // 開き直すと、形式は GLB に戻り、単位と向きは前のまま。
    session.apply(Command::OpenExportPanel);
    assert_eq!(session.export_choice.format, ExportFormat::Glb);
    assert_eq!(session.export_choice.stl, chosen.stl);
    // 書き始めると小窓は閉じる。書き出し中は開けない。
    session.apply(Command::ExportStl {
        path: dir.join("panel.stl"),
        choice: chosen.stl,
    });
    assert!(!session.export_panel);
    session.apply(Command::OpenExportPanel);
    assert!(!session.export_panel);
    pump_export(&mut session);
    let copy = copy_of(&session);
    assert_eq!((copy.unit, copy.up), (UnitLabel::Cm, UpAxis::Y));
    // モデルが無ければ開かない。
    let mut empty = Session::default();
    empty.apply(Command::OpenExportPanel);
    assert!(!empty.export_panel);
}

/// 保存先を選んだ後で、保存先にほかの誰かがファイルを作った・書き換えたときは、上書きしない。
/// 保存先は通常のファイルだけ。書き手のいないパイプ（とそれを指すリンク）・フォルダ・切れた
/// リンクは、開かずに断る（開くと、書き手を待って画面ごと止まる）。GLB の書き出しも同じ。
#[cfg(unix)]
#[test]
fn destinations_that_are_not_regular_files_are_refused_without_waiting() {
    let dir = scratch("stl-not-regular");
    let (mut session, _) = open_sample(&dir);
    let fifo = dir.join("pipe.stl");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|status| status.success()), "mkfifo");
    let link = dir.join("link.stl");
    std::os::unix::fs::symlink(&fifo, &link).unwrap();
    let dangling = dir.join("dangling.stl");
    std::os::unix::fs::symlink(dir.join("nowhere.stl"), &dangling).unwrap();
    let folder = dir.join("folder.stl");
    std::fs::create_dir(&folder).unwrap();
    for target in [&fifo, &link, &dangling, &folder] {
        export(&mut session, target, MM_Z);
        assert!(session.export_copy.is_none(), "{target:?}");
        let reason = session.export_copy_error.clone().unwrap();
        assert!(reason.contains("通常のファイルではありません"), "{reason}");
        session.apply(Command::ExportGlb(target.clone()));
        pump_export(&mut session);
        let reason = session.export_error().unwrap_or_default().to_owned();
        assert!(reason.contains("通常のファイルではありません"), "{reason}");
    }
    assert!(std::fs::symlink_metadata(&dangling).unwrap().is_symlink());
    assert!(!has_tmp_files(&dir));
}

#[test]
fn files_that_appear_or_change_after_the_choice_are_kept() {
    let dir = scratch("late");
    let (mut session, _) = open_sample(&dir);
    let out = dir.join("part.stl");
    let late = out.clone();
    session.set_export_hooks(ExportHooks {
        before_write: Some(Arc::new(move || {
            std::fs::write(&late, b"someone else").unwrap();
        })),
        ..ExportHooks::default()
    });
    // 選んだときは無かった名前。
    export(&mut session, &out, MM_Z);
    assert!(session.export_copy.is_none());
    let reason = session.export_copy_error.clone().unwrap();
    assert!(reason.contains("選んだ後で"), "{reason}");
    assert_eq!(std::fs::read(&out).unwrap(), b"someone else");
    assert!(!has_tmp_files(&dir));

    // 選んだときに在ったファイル（上書きを承認した版）が、書いている間に書き換えられた。
    std::fs::write(&out, b"approved").unwrap();
    let late = out.clone();
    session.set_export_hooks(ExportHooks {
        before_write: Some(Arc::new(move || {
            thread::sleep(Duration::from_millis(20));
            std::fs::write(&late, b"newer than approved").unwrap();
        })),
        ..ExportHooks::default()
    });
    export(&mut session, &out, MM_Z);
    assert!(session.export_copy.is_none());
    let reason = session.export_copy_error.clone().unwrap();
    assert!(reason.contains("選んだ後で"), "{reason}");
    assert_eq!(std::fs::read(&out).unwrap(), b"newer than approved");
    assert!(!has_tmp_files(&dir));

    // 何も起きなければ、新しい名前へも、在るファイルへも書ける。
    session.set_export_hooks(ExportHooks::default());
    export(&mut session, &out, MM_Z);
    assert!(session.export_copy.is_some());
    export(&mut session, &dir.join("fresh.stl"), MM_Z);
    assert!(session.export_copy.is_some());
    assert!(!has_tmp_files(&dir));
}

/// 置き換える直前の確かめの間に「やめる」を押しても、置き換えない。
#[test]
fn cancelling_during_the_last_check_keeps_the_destination() {
    let dir = scratch("cancel-late");
    let (mut session, _) = open_sample(&dir);
    let (entered, release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (seen, gate) = (Arc::clone(&entered), Arc::clone(&release));
    session.set_export_hooks(ExportHooks {
        before_verify: Some(Arc::new(move || {
            seen.store(true, Ordering::Release);
            while !gate.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })),
        ..ExportHooks::default()
    });
    let out = dir.join("kept.stl");
    std::fs::write(&out, b"keep me").unwrap();
    session.apply(Command::ExportStl {
        path: out.clone(),
        choice: MM_Z,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    session.apply(Command::CancelExport);
    release.store(true, Ordering::Release);
    pump_export(&mut session);
    assert_eq!(session.status_text, CANCELLED);
    assert_eq!(std::fs::read(&out).unwrap(), b"keep me");
    assert!(!has_tmp_files(&dir));
}

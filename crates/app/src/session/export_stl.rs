//! STL の書き出し（渡すための写し）。見えている部品の表を写して `crate::exporter::stl` へ渡し、
//! 終わったら結果の一覧を出す。
//!
//! 約束:
//! - 作業の対象・`ModelRef`・未書き出しの印・履歴・レビューを変えない（GLB の書き出しとの違い）。
//! - 書いた STL は「この起動で開いたファイル」に入れない。
//! - 書き出し中は編集を受け付けない（GLB と同じ）。「やめる」で止められ、保存先には何も残らない。
//! - 断るときは何も書かず、理由を小窓に出す。自動操作の `wait_idle` は止めない
//!   （断られたことは、状態の `export_copy_error` で確かめる）。

use std::path::PathBuf;

use model_reviewer_core::scene::{NodeId, SceneRead};
use model_reviewer_core::units::{UnitLabel, UpAxis};
use model_reviewer_stl::StlWriteOptions;

use crate::command::{Command, DialogButton, DialogRequest, StlChoice};
use crate::exporter::stl::{self, StlDone, StlEvent, StlHandle, StlPartSpec, StlRequest};
use crate::ui::ids;
use crate::ui::status::grouped;

use super::{Session, failure_dialog};

pub const NO_VISIBLE_TRIANGLES: &str = "見えている部品に三角形がありません";
pub const NO_SELECTED_TRIANGLES: &str = "選んだ部品に三角形がありません";
pub const CANCELLED: &str = "STL の書き出しをやめました（何も書いていません）";
pub const DONE: &str = "STL を書き出しました（作業の対象は変わりません）";
const CLOSED: &str = "部品ごとに調べて、どれも閉じた形です";
const NOT_CARRIED: &str = "色・画像・名前・親子・注釈は STL に入りません";
const USE_GLB: &str = "続きの作業は GLB に書き出してください";
const COLLAPSED: &str = "丸めで潰れた三角形を省いたので、すき間ができている場合があります";
const SECTION_IGNORED: &str = "断面では切らずに、全部を書きました";

/// 実行中の STL の書き出し。
pub(crate) struct StlJob {
    pub handle: StlHandle,
    /// 閉じた形を調べている間は真。書き始めると偽。
    pub inspecting: bool,
    pub done: u64,
    pub total: u64,
    pub choice: StlChoice,
    /// 含めなかった非表示の部品の数。
    pub hidden_parts: u64,
    pub section: bool,
}

/// 実行中の STL の書き出しの進み具合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StlProgress {
    pub inspecting: bool,
    pub done: u64,
    pub total: u64,
}

/// 直近の STL の書き出しの結果（状態の `export_copy`）。
#[derive(Clone, Debug, PartialEq)]
pub struct StlCopy {
    pub path: PathBuf,
    pub unit: UnitLabel,
    pub up: UpAxis,
    pub selected_only: bool,
    pub triangles: u64,
    /// 形状の時点で面積 0 だった数と、丸めで潰れた数。
    pub degenerate: u64,
    pub collapsed: u64,
    /// 閉じた形の検査（部品ごと）。閉じていない部品の数、すき間か重なりのある辺の数、
    /// 重なった面の数、厚みの無い部品の数。
    pub open_edges: u64,
    pub open_parts: u64,
    pub repeated_faces: u64,
    pub flat_parts: u64,
    pub hidden_parts: u64,
    /// 書いた座標での外形の大きさ。
    pub size: [f32; 3],
}

struct Picked {
    parts: Vec<StlPartSpec>,
    triangles: u64,
    hidden_parts: u64,
}

/// 書く部品の表の写し。実効の表示が「表示」で、描画を持つ部品だけ。番号の昇順。
fn pick_parts(session: &Session, selected_only: bool) -> Option<Picked> {
    let doc = session.doc.as_ref()?;
    let visible = |id: NodeId| {
        session
            .review
            .as_ref()
            .is_none_or(|review| review.visibility.effective(id))
    };
    let mut ids: Vec<u32> = Vec::new();
    if selected_only {
        for root in session.selection_roots().iter() {
            ids.extend(doc.subtree(*root));
        }
    } else {
        ids.extend(0..doc.node_count() as u32);
    }
    let mut out = Picked {
        parts: Vec::new(),
        triangles: 0,
        hidden_parts: 0,
    };
    for id in ids.into_iter().map(NodeId) {
        let draws = doc.draws(id);
        if draws.is_empty() {
            continue;
        }
        if !visible(id) {
            out.hidden_parts += 1;
            continue;
        }
        let Some(node) = doc.node(id) else {
            continue;
        };
        for draw in draws {
            if let Some(prim) = doc.primitive(draw.prim) {
                out.triangles += (prim.indices.len() / 3) as u64;
            }
        }
        out.parts.push(StlPartSpec {
            world: node.world,
            prims: draws.iter().map(|draw| draw.prim.0).collect(),
        });
    }
    Some(out)
}

fn refuse(session: &mut Session, reason: String) {
    session.export_copy_error = Some(reason.clone());
    session.export_failed = true;
    session.status_text = "書き出せません".to_owned();
    session.dialog = Some(failure_dialog("書き出せません", reason));
}

pub(super) fn export_stl(session: &mut Session, path: PathBuf, choice: StlChoice) {
    if session.is_exporting() {
        session.status_text = "すでに書き出し中です".to_owned();
        return;
    }
    if session.is_loading_replacement() {
        session.block_edit_if_locked();
        return;
    }
    if session.paste_job.is_some() || session.drop_probe.is_some() {
        session.status_text = super::texture::PENDING_EXPORT.to_owned();
        return;
    }
    session.export_panel = false;
    session.export_copy = None;
    session.export_copy_error = None;
    // 保存先の様子は、選んだ直後（部品を列挙する前）に記録する。列挙の間にほかのアプリが作った
    // ファイルを、上書きを承認したものとして扱わない。通常のファイルでない保存先はここで断る。
    let approved = match crate::exporter::Approved::read(&path) {
        Ok(approved) => approved,
        Err(reason) => {
            refuse(session, reason);
            return;
        }
    };
    // メモリの増え方は、部品の表を作る前から数える。
    let start_mem = crate::metrics::sample_memory();
    let Some(picked) = pick_parts(session, choice.selected_only) else {
        refuse(session, "モデルが開いていません。".to_owned());
        return;
    };
    if picked.triangles == 0 {
        let reason = if choice.selected_only {
            NO_SELECTED_TRIANGLES
        } else {
            NO_VISIBLE_TRIANGLES
        };
        refuse(session, reason.to_owned());
        return;
    }
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let request = StlRequest {
        approved,
        target: path,
        forbidden: session.opened_files.clone(),
        working: session.working_files(),
        base: doc.base().clone(),
        added: doc.added_primitives().to_vec(),
        parts: picked.parts,
        start_mem,
        options: StlWriteOptions {
            unit: choice.unit,
            up: choice.up,
        },
    };
    session.export_failed = false;
    session.dialog = None;
    session.status_text.clear();
    session.metrics.stl_exports += 1;
    let handle = stl::start(
        request,
        session.export_hooks.clone(),
        session.egui_ctx.clone(),
        session.file_history.clone(),
    );
    session.stl_job = Some(StlJob {
        handle,
        inspecting: true,
        done: 0,
        total: picked.triangles,
        choice,
        hidden_parts: picked.hidden_parts,
        section: session.section.is_some(),
    });
}

/// やめるように伝える。仕事が止まると、`poll` が後始末をする。
pub(super) fn cancel(session: &mut Session) {
    if let Some(job) = session.stl_job.as_ref() {
        job.handle.cancel();
        session.status_text = "書き出しをやめています".to_owned();
    }
}

/// 書き出しスレッドからの知らせを取り込む。進みがあれば `true`。
pub(super) fn poll(session: &mut Session) -> bool {
    let events = match session.stl_job.as_ref() {
        Some(job) => job.handle.drain(),
        None => return false,
    };
    if events.is_empty() {
        return false;
    }
    for event in events {
        match event {
            StlEvent::Inspecting { done, total } => {
                if let Some(job) = session.stl_job.as_mut() {
                    (job.inspecting, job.done, job.total) = (true, done, total);
                }
            }
            StlEvent::Progress { done, total } => {
                if let Some(job) = session.stl_job.as_mut() {
                    (job.inspecting, job.done, job.total) = (false, done, total);
                }
            }
            StlEvent::Done(done) => finish(session, *done),
            StlEvent::Failed(failure) => {
                session.stl_job = None;
                refuse(session, failure.message_ja());
            }
            StlEvent::Cancelled => {
                session.stl_job = None;
                session.status_text = CANCELLED.to_owned();
            }
        }
    }
    true
}

fn finish(session: &mut Session, done: StlDone) {
    let Some(job) = session.stl_job.take() else {
        return;
    };
    session.metrics.stl_inspect = Some(done.inspect_time);
    session.metrics.stl_write = Some(done.write_time);
    session.metrics.stl_mem_growth = done.mem_growth;
    session.metrics.shell_inspections += done.inspections;
    let written = &done.written;
    let copy = StlCopy {
        path: done.path.clone(),
        unit: job.choice.unit,
        up: job.choice.up,
        selected_only: job.choice.selected_only,
        triangles: written.triangles,
        degenerate: written.degenerate,
        collapsed: written.collapsed,
        open_edges: done.shells.open_edges,
        open_parts: done.shells.open_parts,
        repeated_faces: done.shells.repeated_faces,
        flat_parts: done.shells.flat_parts,
        hidden_parts: job.hidden_parts,
        size: [0, 1, 2].map(|axis| written.max[axis] - written.min[axis]),
    };
    session.dialog = Some(result_dialog(&copy, job.section));
    session.export_copy = Some(copy);
    session.export_failed = false;
    session.status_text = DONE.to_owned();
}

/// 長さを、余分な 0 を付けずに書く（小数は 3 桁まで）。
fn length(value: f32) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

pub fn up_name(up: UpAxis) -> &'static str {
    match up {
        UpAxis::Z => "Z",
        UpAxis::Y => "Y",
    }
}

/// 結果の一覧の行（上から順）。
pub fn result_lines(copy: &StlCopy, section: bool) -> Vec<String> {
    let unit = copy.unit.suffix();
    let name = copy
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut lines = vec![
        format!(
            "{name}（単位 {unit}・{} が上）へ書き出しました",
            up_name(copy.up)
        ),
        format!(
            "外形 {} × {} × {} {unit}",
            length(copy.size[0]),
            length(copy.size[1]),
            length(copy.size[2])
        ),
    ];
    let skipped = copy.degenerate + copy.collapsed;
    lines.push(if skipped == 0 {
        format!("三角形 {} 枚", grouped(copy.triangles))
    } else {
        format!(
            "三角形 {} 枚（面積の無い {} 枚を省きました）",
            grouped(copy.triangles),
            grouped(skipped)
        )
    });
    // 検査は部品ごと。部品どうしが合わさって閉じる形は、閉じていない部品として数える。
    lines.push(if copy.open_parts == 0 {
        CLOSED.to_owned()
    } else {
        let reasons: Vec<String> = [
            (copy.open_edges, "すき間か重なりのある辺", "本"),
            (copy.repeated_faces, "重なった面", "組"),
            (copy.flat_parts, "厚みの無い部品", "個"),
        ]
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, what, unit)| format!("{what} {} {unit}", grouped(count)))
        .collect();
        format!(
            "閉じていない部品が {} 個あります（{}）",
            grouped(copy.open_parts),
            reasons.join("、")
        )
    });
    if copy.collapsed > 0 {
        lines.push(COLLAPSED.to_owned());
    }
    if copy.hidden_parts > 0 {
        lines.push(format!(
            "非表示の部品 {} 個は含めていません",
            grouped(copy.hidden_parts)
        ));
    }
    if section {
        lines.push(SECTION_IGNORED.to_owned());
    }
    lines.push(NOT_CARRIED.to_owned());
    lines.push(USE_GLB.to_owned());
    lines
}

fn result_dialog(copy: &StlCopy, section: bool) -> DialogRequest {
    let lines: Vec<String> = result_lines(copy, section)
        .into_iter()
        .map(|line| format!("・{line}"))
        .collect();
    DialogRequest {
        title: "STL を書き出しました".to_owned(),
        body: lines.join("\n"),
        buttons: vec![DialogButton {
            id: ids::DIALOG_CANCEL.to_owned(),
            label: "閉じる".to_owned(),
            command: Command::DismissDialog,
        }],
    }
}

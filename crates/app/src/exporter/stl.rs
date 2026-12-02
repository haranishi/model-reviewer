//! STL の書き出しを別スレッドで行う。流れは「保存先の確かめ → 数える・調べる → 一時ファイルへ書く →
//! 長さの確かめ → 付け替え」。
//!
//! 約束:
//! - 文書を写さない。形状は `Arc` で受け取り、部品ごとのワールド行列と描画の並びだけを持つ。
//! - 保存先の確かめは GLB と同じ関数を通す。付け替えの直前にも確かめる。
//! - 書いた後は、ファイルの長さと書き戻した数だけを見る（全体を読み直すと、重いモデルでメモリを使う）。
//! - やめたとき・失敗したときは一時ファイルを消し、保存先に何も残さない。
//! - 閉じた形の検査は部品ごとで、書く座標（丸めた後）で調べる。部品の置き方で結果が変わるので、
//!   同じ形状でも部品ごとに調べる。控えは仕事の間だけ持ち、検査の間も「やめる」を聞く。

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use glam::Affine3A;
use model_reviewer_core::scene::{Model, Primitive};
use model_reviewer_core::solid::{self, Inspector, ShellReport};
use model_reviewer_stl::{
    ShellCache, StlPart, StlWriteError, StlWriteOptions, StlWritten, file_len, inspect_part_cached,
    survey_with,
};

/// 検査の進み具合を、部品の切れ目で知らせる間隔（三角形の数）。
const INSPECT_TELL_EVERY: u64 = 1 << 16;

use super::protection::FileHistory;
use super::{ExportFailure, ExportHooks, call_hook, check_destination, create_temp, panic_text};
use crate::loader;
use crate::metrics;

/// 書く部品1つ。`prims` は形状の番号（描画の順）。
#[derive(Clone, Debug, PartialEq)]
pub struct StlPartSpec {
    pub world: Affine3A,
    pub prims: Vec<u32>,
}

/// 書き出しの依頼。
#[derive(Clone, Debug)]
pub struct StlRequest {
    pub target: PathBuf,
    /// この作業で「開く」から開いたファイル。書き出し先にできない。
    pub forbidden: Vec<PathBuf>,
    /// 作業中のファイル（書き出した GLB を含む作業の対象と、レビュー）。書き出し先にできない。
    pub working: Vec<PathBuf>,
    /// 保存先を選んだときの、保存先の様子。
    pub approved: super::Approved,
    /// 開いたモデルの形状と、足した形状（番号は、開いたモデルの分の後ろに続く）。
    pub base: Arc<Model>,
    pub added: Vec<Arc<Primitive>>,
    pub parts: Vec<StlPartSpec>,
    /// 部品の表を作る前の、プロセスのメモリ。増え方の起点にする（無ければ、書き出しの始めに採る）。
    pub start_mem: Option<u64>,
    pub options: StlWriteOptions,
}

/// 閉じた形の検査の合計。検査は部品ごとで、部品どうしのつながりは見ない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shells {
    /// 閉じていない部品の数。
    pub open_parts: u64,
    /// すき間か重なりのある辺の数の合計。
    pub open_edges: u64,
    /// 同じ3点を使う面が重なっている所の数の合計。
    pub repeated_faces: u64,
    /// 辺は合っているが厚みの無い部品の数（`open_parts` に含む）。
    pub flat_parts: u64,
}

impl Shells {
    fn add(&mut self, report: &ShellReport) {
        if !report.is_closed() {
            self.open_parts += 1;
            self.open_edges += report.open_edges;
            self.repeated_faces += report.repeated_faces;
            self.flat_parts += u64::from(report.flat);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StlDone {
    pub path: PathBuf,
    pub written: StlWritten,
    pub shells: Shells,
    /// 閉じた形の検査を行った回数（部品ごとに1回。直前の部品の結果を使い回した分は入れない）。
    pub inspections: u64,
    pub inspect_time: Duration,
    pub write_time: Duration,
    /// 書き出しの間に増えた常駐メモリ（取れなければ `None`）。
    pub mem_growth: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StlFailure {
    /// 保存先を使えない（GLB と同じ理由）。
    Destination(ExportFailure),
    Write(String),
    Io(String),
}

impl StlFailure {
    pub fn message_ja(&self) -> String {
        match self {
            Self::Destination(failure) => failure.message_ja(),
            Self::Write(reason) => reason.clone(),
            Self::Io(detail) => format!("書き出せませんでした: {detail}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StlEvent {
    /// 閉じた形を調べている。調べ終えた三角形の数と、全体の数。
    Inspecting {
        done: u64,
        total: u64,
    },
    /// 書いている。済んだ三角形の数と、全体の数。
    Progress {
        done: u64,
        total: u64,
    },
    Done(Box<StlDone>),
    Failed(StlFailure),
    Cancelled,
}

/// 実行中の書き出し。
pub struct StlHandle {
    events: Receiver<StlEvent>,
    cancel: Arc<AtomicBool>,
}

impl StlHandle {
    /// 届いた知らせを取り出す（待たない）。
    pub fn drain(&self) -> Vec<StlEvent> {
        self.events.try_iter().collect()
    }

    /// やめるように伝える。仕事は次の区切りで止まり、`Cancelled` を返す。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

enum End {
    Cancelled,
    Failed(StlFailure),
}

impl From<ExportFailure> for End {
    fn from(failure: ExportFailure) -> Self {
        Self::Failed(StlFailure::Destination(failure))
    }
}

impl From<StlWriteError> for End {
    fn from(error: StlWriteError) -> Self {
        match error {
            StlWriteError::Cancelled => Self::Cancelled,
            other => Self::Failed(StlFailure::Write(other.message_ja())),
        }
    }
}

fn send(tx: &Sender<StlEvent>, wake: &Option<egui::Context>, event: StlEvent) {
    if tx.send(event).is_ok()
        && let Some(ctx) = wake
    {
        ctx.request_repaint();
    }
}

/// 書き出しを始める。`hooks` は試験用（`before_write` だけを使う）。
pub(crate) fn start(
    request: StlRequest,
    hooks: ExportHooks,
    wake: Option<egui::Context>,
    history: FileHistory,
) -> StlHandle {
    let (tx, events) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, flag, wake_thread) = (tx.clone(), cancel.clone(), wake.clone());
    let spawned = thread::Builder::new()
        .name("model-export-stl".to_owned())
        .spawn(move || {
            let wake = wake_thread;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&request, &history, &hooks, &flag, &sender, &wake)
            }));
            let event = match outcome {
                Ok(Ok(done)) => StlEvent::Done(Box::new(done)),
                Ok(Err(End::Cancelled)) => StlEvent::Cancelled,
                Ok(Err(End::Failed(failure))) => StlEvent::Failed(failure),
                Err(payload) => {
                    let detail = panic_text(payload);
                    log::error!("stl export thread panicked: {detail}");
                    StlEvent::Failed(StlFailure::Io(format!("内部エラー（{detail}）")))
                }
            };
            send(&sender, &wake, event);
        });
    if let Err(err) = spawned {
        log::error!("failed to spawn stl export thread: {err}");
        send(
            &tx,
            &wake,
            StlEvent::Failed(StlFailure::Io(format!(
                "書き出しを始められませんでした（{err}）"
            ))),
        );
    }
    StlHandle { events, cancel }
}

fn prim_of(request: &StlRequest, index: u32) -> Option<&Primitive> {
    let base = request.base.primitives.len();
    let index = index as usize;
    if index < base {
        request.base.primitives.get(index)
    } else {
        request.added.get(index - base).map(Arc::as_ref)
    }
}

fn io_failure(what: &str, err: &std::io::Error) -> End {
    End::Failed(StlFailure::Io(format!(
        "{what}（{}）",
        loader::io_error_ja(err)
    )))
}

fn run(
    request: &StlRequest,
    history: &FileHistory,
    hooks: &ExportHooks,
    cancel: &AtomicBool,
    tx: &Sender<StlEvent>,
    wake: &Option<egui::Context>,
) -> Result<StlDone, End> {
    let destination = super::resolve_destination(&request.target)?;
    let check = || -> Result<(), End> {
        if super::any_same_file(&request.forbidden, &request.target, &destination) {
            return Err(ExportFailure::SameAsOpened.into());
        }
        if super::any_same_file(&request.working, &request.target, &destination) {
            return Err(ExportFailure::SameAsWorking.into());
        }
        Ok(check_destination(
            &request.forbidden,
            &[],
            &request.target,
            &destination,
            history,
        )?)
    };
    check()?;
    if destination.is_dir() {
        return Err(End::Failed(StlFailure::Io(
            "保存先がフォルダです".to_owned(),
        )));
    }
    let now_mem = metrics::sample_memory();
    let start_mem = request.start_mem.or(now_mem);
    // 最大値は、起点と今の大きい方から始める（表を作った分を入れる）。
    let mut peak_mem = start_mem.max(now_mem);
    let sample = |peak: &mut Option<u64>| {
        if let Some(now) = metrics::sample_memory() {
            *peak = Some(peak.map_or(now, |prev| prev.max(now)));
        }
    };

    // 1. 数える・調べる。
    let started = Instant::now();
    let parts: Vec<StlPart<'_>> = request
        .parts
        .iter()
        .map(|part| StlPart {
            world: part.world,
            prims: part
                .prims
                .iter()
                .filter_map(|index| prim_of(request, *index))
                .collect(),
        })
        .collect();
    // 座標の確かめは、箱の角が上限を越えた形状だけ頂点を読む。その間も「やめる」を聞く。
    // 済ませた印を書く段へ渡し、同じ確かめをもう一度しない。
    let (total, surveyed) = match survey_with(&parts, &request.options, &mut || {
        !cancel.load(Ordering::Relaxed)
    }) {
        Err(StlWriteError::Cancelled) => return Err(End::Cancelled),
        other => other?,
    };
    if total == 0 {
        return Err(StlWriteError::NoTriangles.into());
    }
    // 部品ごとに、書く座標で調べる（丸めた後の座標と、書かない面を反映する）。控えは使い回す。
    // 直前の部品と同じ形状で、丸めた後の頂点が厳密に同じ変位にあるときは、結果も使い回す。
    send(tx, wake, StlEvent::Inspecting { done: 0, total });
    let mut inspector = Inspector::new(solid::DEFAULT_BUDGET);
    let mut cache = ShellCache::new(ShellCache::DEFAULT_VERTICES);
    let mut shells = Shells::default();
    // 進み具合は部品をまたいで数える。`shown` は知らせた最大値（組を増やしてやり直すと、部品の
    // 中の見込みが増えて値が下がるので、下がった値は知らせない）。
    let mut before = 0u64;
    let mut shown = 0u64;
    let mut told = 0u64;
    for part in &parts {
        if cancel.load(Ordering::Relaxed) {
            return Err(End::Cancelled);
        }
        let own: u64 = part
            .prims
            .iter()
            .map(|p| (p.indices.len() / 3) as u64)
            .sum();
        let mut tick = |visited: u64, expected: u64| {
            sample(&mut peak_mem);
            // この部品の中の進み（延べの数 ÷ 見込み）を、三角形の数に直して知らせる。
            // 見込みを超えた延べの数（組を分け直したとき）も、部品が終わるまでは満たさない。
            let within = (u128::from(own) * u128::from(visited.min(expected.saturating_sub(1)))
                / u128::from(expected.max(1))) as u64;
            shown = shown.max(before + within);
            send(tx, wake, StlEvent::Inspecting { done: shown, total });
            call_hook(&hooks.inspecting);
            !cancel.load(Ordering::Relaxed)
        };
        let Some(report) = inspect_part_cached(
            part,
            &request.options,
            &mut inspector,
            &mut cache,
            &mut tick,
        ) else {
            return Err(End::Cancelled);
        };
        shells.add(&report);
        before += own;
        shown = shown.max(before);
        // 小さな部品が並ぶと、部品の中の知らせは一度も出ない。部品の切れ目でも知らせる。
        if shown - told >= INSPECT_TELL_EVERY {
            told = shown;
            sample(&mut peak_mem);
            send(tx, wake, StlEvent::Inspecting { done: shown, total });
            call_hook(&hooks.inspecting);
        }
    }
    // 実際に調べた回数（直前の結果を使い回した部品は数えない）。
    let inspections = parts.len() as u64 - cache.reused();
    // 検査の控えを持っている間の量も、増え方に入れる。
    sample(&mut peak_mem);
    drop(inspector);
    let inspect_time = started.elapsed();
    send(tx, wake, StlEvent::Progress { done: 0, total });

    // 2. 一時ファイルへ書く。
    call_hook(&hooks.before_write);
    if cancel.load(Ordering::Relaxed) {
        return Err(End::Cancelled);
    }
    let started = Instant::now();
    let (file, temp) =
        create_temp(&destination).map_err(|detail| End::Failed(StlFailure::Io(detail)))?;
    let mut writer = BufWriter::new(file);
    let written = model_reviewer_stl::write_surveyed(
        &mut writer,
        &parts,
        &request.options,
        surveyed,
        &mut |done| {
            sample(&mut peak_mem);
            send(tx, wake, StlEvent::Progress { done, total });
            !cancel.load(Ordering::Relaxed)
        },
    )?;
    let file = writer
        .into_inner()
        .map_err(|err| End::Failed(StlFailure::Io(format!("書き込めません（{}）", err.error()))))?;
    file.sync_all()
        .map_err(|err| io_failure("書き込めません", &err))?;
    drop(file);
    let write_time = started.elapsed();

    // 3. 長さと、書き戻した数を確かめる。
    verify_length(&temp.path, &written)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(End::Cancelled);
    }
    call_hook(&hooks.before_verify);
    check()?;
    // 確かめは保存先の中身を読むので長くかかることがある。その間の「やめる」も聞く。
    if cancel.load(Ordering::Relaxed) {
        return Err(End::Cancelled);
    }
    temp.commit(&destination, &request.approved)?;
    sample(&mut peak_mem);
    Ok(StlDone {
        path: destination,
        written,
        shells,
        inspections,
        inspect_time,
        write_time,
        mem_growth: start_mem
            .zip(peak_mem)
            .map(|(start, peak)| peak.saturating_sub(start)),
    })
}

fn verify_length(path: &std::path::Path, written: &StlWritten) -> Result<(), End> {
    let broken = || {
        End::Failed(StlFailure::Io(
            "書いたファイルの長さが三角形の数と合いません".to_owned(),
        ))
    };
    let mut file =
        File::open(path).map_err(|err| io_failure("書いた一時ファイルを読めません", &err))?;
    let len = file
        .metadata()
        .map_err(|err| io_failure("書いた一時ファイルを読めません", &err))?
        .len();
    if len != file_len(written.triangles) {
        return Err(broken());
    }
    let mut count = [0u8; 4];
    file.seek(SeekFrom::Start(80))
        .and_then(|_| file.read_exact(&mut count))
        .map_err(|err| io_failure("書いた一時ファイルを読めません", &err))?;
    if u64::from(u32::from_le_bytes(count)) != written.triangles {
        return Err(broken());
    }
    Ok(())
}

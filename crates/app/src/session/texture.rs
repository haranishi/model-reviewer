//! 貼る部品は受付時に決め、復号が終わってから文書と履歴を一緒に更新する。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use model_reviewer_core::doc::{DocError, Document, DrawLook, NodeKey};
use model_reviewer_core::history::{Edit, Step};
use model_reviewer_core::identity::ModelIdentity;
use model_reviewer_core::scene::{Draw, NodeId, SceneRead};
use model_reviewer_core::texture::{
    IDENTITY_TRANSFORM, ImageHash, ImageId, Mime, MipChain, Sampling, TexUse, UvMap, plan_levels,
    sniff,
};
use model_reviewer_core::units::Units;
use model_reviewer_texture::{TexError, decode, dimensions, strip_metadata};

use super::{Session, edit};
use crate::loader::{TextureOptions, TextureReady};

const SELECT_PART: &str = "貼る部品を選んでから、画像を貼ってください";
const NO_FACES: &str = "この部品には、貼る面がありません";
const BUSY: &str = "読み込み中・書き出し中は貼れません";
const FLAT_PART: &str =
    "大きさが 0 の部品が入っているため、貼れません。その部品を選択から外してください";
const NO_BOX: &str = "スキンかモーフのある部品には、この貼り方では貼れません";
pub(super) const CHANGED: &str = "貼る間に文書が変わったため、貼りませんでした";
const FILE_LIMIT: u64 = 64 << 20;
pub(super) const PENDING_EXPORT: &str = "画像の貼り付けが終わってから書き出してください";
pub(super) const PENDING_REVIEW: &str = "画像の貼り付けが終わってからレビューを保存してください";
/// 受け付けてからこの時間で読み終わらなければ貼り付けをやめ、書き出しと保存を使えるようにする。
pub const PASTE_TIMEOUT: Duration = Duration::from_secs(60);
const TIMED_OUT: &str = "画像の読み込みが 60 秒で終わらないため、貼り付けをやめました（応答しない場所のファイルかもしれません）";

/// 試験用の関数。本番は空。
#[derive(Clone, Default)]
pub struct PasteHooks {
    /// 読み取りの前に、読み取りのスレッドで呼ぶ（読み取りが終わらない場合を再現する）。
    pub before_read: Option<Arc<dyn Fn() + Send + Sync>>,
    /// ドロップしたファイルの種類を調べる直前に、読み取りスレッドで呼ぶ。
    pub before_probe: Option<Arc<dyn Fn() + Send + Sync>>,
    /// 貼り付け結果の送信が終わったときに呼ぶ。
    pub after_send: Option<Arc<dyn Fn() + Send + Sync>>,
    /// `PASTE_TIMEOUT` の代わりに使う時間。
    pub timeout: Option<Duration>,
    /// 期限の前後を待ち時間なしで確かめる時計。
    pub clock: Option<Arc<dyn Fn() -> Instant + Send + Sync>>,
}

impl PasteHooks {
    pub(super) fn now(&self) -> Instant {
        self.clock
            .as_ref()
            .map_or_else(Instant::now, |clock| clock())
    }

    pub(super) fn deadline(&self) -> Instant {
        self.now() + self.timeout.unwrap_or(PASTE_TIMEOUT)
    }
}

pub struct TextureView {
    pub key: NodeKey,
    pub doc_rev: u64,
    pub units: Units,
    pub state: String,
    pub has_image: bool,
    pub has_box: bool,
    pub world_size: Option<f32>,
    pub paste_block: Option<&'static str>,
    pub locked: bool,
}

/// 箱形で貼るのに使える倍率か。
fn has_size(k: f32) -> bool {
    k.is_finite() && k > 0.0
}

fn scale(doc: &Document, node: NodeId) -> f32 {
    doc.world(node).matrix3.determinant().abs().cbrt()
}

fn vertex_mapping(doc: &Document, draw: &Draw) -> Option<TexUse> {
    let tex = *doc.tex_use(draw.tex?)?;
    let UvMap::Vertex { info_from, .. } = tex.map else {
        return None;
    };
    if doc.prim_uvs(draw.prim).is_empty() {
        return None;
    }
    if tex.image.is_some() {
        return Some(tex);
    }
    let from = info_from?;
    // 外した MASK は閾値だけで書き出す。再び貼る場合は読み込んだ材質の UV とサンプラを使う。
    doc.base().textures.uses.iter().copied().find(|old| {
        matches!(old.map, UvMap::Vertex { info_from: Some(i), .. } if i == from)
            && old.image.is_some()
    })
}

pub(super) fn forbids_box(doc: &Document, node: NodeId, extra: &HashSet<u32>) -> bool {
    doc.file_index(node)
        .or(doc.nodes()[node.0 as usize].template)
        .is_some_and(|file| {
            doc.base()
                .textures
                .no_box_nodes
                .binary_search(&file)
                .is_ok()
                || extra.contains(&file)
        })
}

/// 同じ部品を映している間は子孫を走査し直さない。転送の進み具合は表示のたびに読む。
#[derive(Clone, Copy)]
pub(super) struct Selection {
    key: NodeKey,
    revision: u64,
    image: Option<ImageId>,
    count: usize,
    has_uv: bool,
    has_box: bool,
    world_size: Option<f32>,
    blocked: Option<&'static str>,
}

fn selection(session: &Session) -> Option<Selection> {
    let doc = session.doc.as_ref()?;
    let id = session.selection?;
    let key = doc.key(id)?;
    let revision = session.history.doc_rev();
    // 控えは選択を替えるたびに消える（`parts::set_selection`）。集計は根の全部を数える。
    if let Some(cached) = session.texture_cache.get()
        && cached.key == key
        && cached.revision == revision
    {
        return Some(cached);
    }
    let roots = session.selection_roots();
    let mut images = HashSet::new();
    let mut has_uv = false;
    let mut has_box = false;
    let mut first_size = None;
    let mut mixed_size = false;
    let mut has_faces = false;
    let mut forbidden = false;
    let mut flat = false;
    for node in roots.iter().flat_map(|root| doc.subtree(*root)).map(NodeId) {
        let draws = doc.draws(node);
        if draws.is_empty() {
            continue;
        }
        let k = scale(doc, node);
        // 頂点の UV で貼る描画は、部品の倍率を使わない。箱形で貼る描画だけが倍率を要る。
        let needs_box = draws.iter().any(|draw| vertex_mapping(doc, draw).is_none());
        if has_size(k) {
            has_faces = true;
            forbidden |= needs_box && forbids_box(doc, node, &session.exported_no_box);
        } else if needs_box {
            flat = true;
        } else {
            has_faces = true;
        }
        for tex in draws.iter().filter_map(|draw| doc.tex_use(draw.tex?)) {
            let Some(image) = tex.image else { continue };
            images.insert(image);
            match tex.map {
                UvMap::Unresolved { .. } => {}
                UvMap::Vertex { .. } => has_uv = true,
                UvMap::Box { size, .. } => {
                    has_box = true;
                    let world = size * k;
                    let first = *first_size.get_or_insert(world);
                    mixed_size |=
                        (first - world).abs() > 4.0 * f32::EPSILON * first.abs().max(world.abs());
                }
            }
        }
    }
    let selected = Selection {
        key,
        revision,
        image: images.iter().next().copied(),
        count: images.len(),
        has_uv,
        has_box,
        world_size: first_size.filter(|_| !mixed_size),
        blocked: if forbidden {
            Some(NO_BOX)
        } else if !has_faces {
            Some(NO_FACES)
        } else if flat {
            // 貼れる部品と貼れない部品が混ざる。一部だけに貼って成功とは出さない。
            Some(FLAT_PART)
        } else {
            None
        },
    };
    session.texture_cache.set(Some(selected));
    Some(selected)
}

pub(crate) fn paste_block(session: &Session) -> Option<&'static str> {
    let Some(selected) = selection(session) else {
        return Some(SELECT_PART);
    };
    if session.is_loading() || session.is_exporting() || session.textures_busy() {
        Some(BUSY)
    } else if !session.texture_options.enabled {
        Some("画像の読み込みが無効です")
    } else {
        selected.blocked
    }
}

pub fn texture_view(session: &Session) -> Option<TextureView> {
    let selected = selection(session)?;
    let state =
        if session.paste_job.as_ref().is_some_and(|job| {
            job.key == selected.key && job.generation == session.shown_generation
        }) {
            "読み込み中…".to_owned()
        } else if selected.count > 1 {
            format!("複数の画像（{}枚）", selected.count)
        } else if let Some(image) = selected.image {
            let mapping = match (selected.has_uv, selected.has_box) {
                (true, true) => "モデルの UV と箱形の投影",
                (_, true) => "箱形の投影",
                _ => "モデルの UV",
            };
            if let Some([w, h]) = session.textures.display_size(image) {
                let shrunk = if session
                    .textures
                    .planned_shrinks
                    .binary_search(&image)
                    .is_ok()
                {
                    "、縮小して表示"
                } else {
                    ""
                };
                format!("{w} × {h}（{mapping}{shrunk}）")
            } else if session.textures_busy() {
                "読み込み中…".to_owned()
            } else {
                format!("画像は表示されていません（{mapping}）")
            }
        } else {
            "画像はありません".to_owned()
        };
    Some(TextureView {
        key: selected.key,
        doc_rev: selected.revision,
        units: session.units,
        state,
        has_image: selected.count > 0,
        has_box: selected.has_box,
        world_size: selected.world_size,
        paste_block: paste_block(session),
        locked: session.edits_locked(),
    })
}

struct PreparedImage {
    canonical: PathBuf,
    original: ModelIdentity,
    bytes: Arc<[u8]>,
    mime: Mime,
    size: [u32; 2],
    chain: Option<MipChain>,
    shrunk: bool,
}

/// 画像を貼る宛先。`key` は基準の部品、`roots` は貼る根の全部（選択が1個なら `key` だけ）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PasteTarget {
    pub key: NodeKey,
    pub roots: Vec<NodeKey>,
}

pub(super) struct PasteJob {
    key: NodeKey,
    /// 貼る根の全部。
    roots: Vec<NodeKey>,
    generation: u64,
    revision: u64,
    pub(super) stale: bool,
    path: PathBuf,
    result: mpsc::Receiver<PasteOutcome>,
    /// これを過ぎても結果が来なければ打ち切る。
    deadline: Instant,
}

/// 読めた原本の識別は、貼り付けが中止になっても書き出し先から守る。
struct PasteOutcome {
    seen: Option<ModelIdentity>,
    result: Result<PreparedImage, String>,
}

fn read_image(
    path: &Path,
    options: TextureOptions,
    available: u64,
    resident: HashSet<ImageHash>,
    seen: &mut Option<ModelIdentity>,
) -> Result<PreparedImage, String> {
    let io_message =
        |err: io::Error| TexError::Broken(crate::loader::io_error_ja(&err)).message_ja();
    let canonical = fs::canonicalize(path).map_err(io_message)?;
    if !fs::metadata(&canonical).map_err(io_message)?.is_file() {
        return Err(super::open::NOT_REGULAR_FILE.into());
    }
    let file = File::open(&canonical).map_err(io_message)?;
    let length = file.metadata().map_err(io_message)?.len();
    let too_large = "画像が大きすぎます（64 MiB まで）";
    if length > FILE_LIMIT {
        return Err(too_large.into());
    }
    let mut raw = Vec::with_capacity(length as usize);
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut raw)
        .map_err(io_message)?;
    if raw.len() as u64 > FILE_LIMIT {
        return Err(too_large.into());
    }
    let original = ModelIdentity::from_bytes(&raw);
    *seen = Some(original.clone());
    let mime = sniff(&raw).ok_or_else(|| TexError::Unsupported.message_ja())?;
    let bytes = strip_metadata(&raw, mime).map_err(|e| e.message_ja())?;
    drop(raw);
    let size = dimensions(&bytes).map_err(|e| e.message_ja())?;
    // 同じ画像が表示中なら追加の GPU 容量は要らない。付帯情報を落とした結果は毎回確かめる。
    let reuse = !resident.is_empty() && resident.contains(&ImageHash::of(&bytes));
    let skip = if reuse {
        u8::MAX
    } else {
        plan_levels(&[size], options.max_side, available)[0].ok_or_else(|| {
            format!(
                "画像のメモリの上限（{} MiB）に空きがありません",
                options.budget_mib
            )
        })?
    };
    let chain = decode(&bytes, skip).map_err(|e| e.message_ja())?;
    Ok(PreparedImage {
        canonical,
        original,
        bytes: bytes.into(),
        mime,
        size,
        chain: (!reuse).then_some(chain),
        shrunk: skip > 0,
    })
}

pub(super) fn paste_target(session: &Session) -> Result<PasteTarget, &'static str> {
    if let Some(reason) = paste_block(session) {
        return Err(reason);
    }
    let key = selection(session).map(|s| s.key).ok_or(SELECT_PART)?;
    let doc = session.doc.as_ref().ok_or(SELECT_PART)?;
    let roots: Vec<NodeKey> = session
        .selection_roots()
        .iter()
        .filter_map(|root| doc.key(*root))
        .collect();
    if roots.is_empty() {
        return Err(SELECT_PART);
    }
    Ok(PasteTarget { key, roots })
}

pub fn paste(session: &mut Session, path: PathBuf) {
    session.accept_input(&path);
    match paste_target(session) {
        Ok(target) => {
            let deadline = session.paste_hooks.deadline();
            paste_at(session, target, path, deadline);
        }
        Err(reason) => reject(session, reason.into()),
    }
}

pub(super) fn paste_at(
    session: &mut Session,
    target: PasteTarget,
    path: PathBuf,
    deadline: Instant,
) {
    session.paste_error = None;
    session.accept_input(&path);
    let doc = session.doc.as_ref().unwrap();
    let resident = doc
        .images()
        .enumerate()
        .filter(|(i, _)| session.textures.is_resident(ImageId(*i as u32)))
        .map(|(_, image)| image.hash)
        .collect();
    let options = session.texture_options;
    let available = (u64::from(options.budget_mib) << 20).saturating_sub(session.textures.bytes);
    let (tx, result) = mpsc::channel();
    let wake = session.egui_ctx.clone();
    let input = path.clone();
    let before_read = session.paste_hooks.before_read.clone();
    let after_send = session.paste_hooks.after_send.clone();
    let spawned = std::thread::Builder::new()
        .name("texture-paste".into())
        .spawn(move || {
            if let Some(hook) = before_read {
                hook();
            }
            let mut seen = None;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                read_image(&input, options, available, resident, &mut seen)
            }))
            .unwrap_or_else(|_| Err("画像を読めません: 画素の復号に失敗しました".into()));
            let _ = tx.send(PasteOutcome { seen, result });
            if let Some(hook) = after_send {
                hook();
            }
            if let Some(ctx) = wake {
                ctx.request_repaint();
            }
        });
    if spawned.is_err() {
        reject(session, "画像の読み込みを始められませんでした".into());
        return;
    }
    // 受け付けてから確定か中止までは、書き出しとレビュー保存を断る（`PENDING_*`）。
    session.paste_job = Some(PasteJob {
        key: target.key,
        roots: target.roots,
        path,
        result,
        stale: false,
        generation: session.shown_generation,
        revision: session.history.doc_rev(),
        deadline,
    });
    // 画面が描き直されなくても、時間切れの判定が走るようにする。
    if let Some(ctx) = &session.egui_ctx {
        ctx.request_repaint_after(deadline.saturating_duration_since(session.paste_hooks.now()));
    }
    session.status_text = "画像を読み込んでいます".into();
}

pub(super) fn reject(session: &mut Session, message: String) {
    session.paste_error = Some(message.clone());
    session.status_text = message;
}

pub(super) fn time_out(session: &mut Session, path: &Path, message: &str) {
    session.remember_opened_file(path);
    session.store.remember_document(path);
    reject(session, message.into());
}

pub(super) fn poll(session: &mut Session) -> bool {
    let Some(job) = session.paste_job.as_ref() else {
        return false;
    };
    let result = match job.result.try_recv() {
        Ok(PasteOutcome { seen, result }) => {
            // 中止でも原本の中身の識別は残し、改名・移動の後も上書きを断る。
            if let Some(original) = seen {
                session.file_history.remember_opened(&original);
            }
            result
        }
        Err(mpsc::TryRecvError::Empty) => {
            let now = session.paste_hooks.now();
            if now < job.deadline {
                if let Some(ctx) = &session.egui_ctx {
                    ctx.request_repaint_after(job.deadline - now);
                }
                return false;
            }
            // 読み取りのスレッドは止められないので、結果を待たずに捨てる。受け付けたパスは、
            // 読めたかどうか分からないので書き出し先から守る。
            let job = session.paste_job.take().unwrap();
            time_out(session, &job.path, TIMED_OUT);
            return true;
        }
        Err(mpsc::TryRecvError::Disconnected) => Err("画像の読み込みが中断されました".into()),
    };
    let job = session.paste_job.take().unwrap();
    if job.stale
        || job.generation != session.shown_generation
        || job.revision != session.history.doc_rev()
        || session.is_loading()
        || session.is_exporting()
    {
        reject(session, CHANGED.into());
    } else if let Err(reason) = result.and_then(|image| finish(session, job, image)) {
        reject(session, reason);
    }
    true
}

fn finish(session: &mut Session, job: PasteJob, image: PreparedImage) -> Result<(), String> {
    let started = Instant::now();
    let doc = session.doc.as_mut().ok_or(CHANGED)?;
    // 箱形で貼るときの1枚の大きさは、根ごとの外形の一番長い辺。
    // 根の番号から引く（根が10万個でも、描画ごとに並びを先頭から探さない）。
    let mut sizes = std::collections::HashMap::with_capacity(job.roots.len());
    for key in &job.roots {
        let root = doc.id_of(*key).ok_or(CHANGED)?;
        let bounds = doc.subtree_bounds(root);
        let longest = (bounds.max - bounds.min).max_element();
        let world_size = if longest > 0.0 && longest.is_finite() {
            longest
        } else {
            1.0
        };
        sizes.insert(root, world_size);
    }
    // 断られたとき（1回分が取り消しの記録に入らないなど）は、ここで足した画像を文書から外す。
    // 外さないと、成功した貼り付けが無くても保持の上限（256 MiB）が埋まっていく。
    let mark = doc.texture_mark();
    let image_id = doc
        .try_add_image(image.bytes, image.mime)
        .map_err(|err| match err {
            DocError::TooLarge => "貼った画像のメモリの上限（256 MiB）に空きがありません",
            _ => "画像を文書に追加できませんでした",
        })?;
    let applied = change_looks(
        session,
        &job.roots,
        "画像の貼り付け",
        "画像を貼りました",
        started,
        |doc, draw, k, root| {
            let own = vertex_mapping(doc, draw);
            // 箱形で貼る描画だけが倍率を要る（選ぶ時点で、大きさ 0 の部品が混ざる選択は断っている）。
            if own.is_none() && !has_size(k) {
                return None;
            }
            let world_size = sizes.get(&root).copied().unwrap_or(1.0);
            let old = draw.tex.and_then(|id| doc.tex_use(id));
            let mut tex = own.unwrap_or(TexUse {
                image: None,
                sampling: Sampling::default(),
                map: UvMap::Box {
                    size: match old.map(|tex| tex.map) {
                        Some(UvMap::Box { size, .. }) => size,
                        _ => world_size / k,
                    },
                    aspect: image.size[0] as f32 / image.size[1] as f32,
                },
                cutoff: old.and_then(|tex| tex.cutoff),
                baked_box: None,
            });
            tex.image = Some(image_id);
            Some(([1.0, 1.0, 1.0, draw.base_color[3]], Some(tex)))
        },
    );
    let applied = match applied {
        Ok(applied) => applied,
        Err(reason) => {
            if let Some(doc) = session.doc.as_mut() {
                doc.rollback_textures(mark);
            }
            return Err(reason.into());
        }
    };
    if !applied {
        session.status_text = "画像を貼りました".into();
    }
    session.remember_opened_file(&job.path);
    session.remember_opened_file(&image.canonical);
    session.file_history.remember_opened(&image.original);
    session.protect_document(&job.path);
    if let Some(chain) = image.chain {
        session.textures.queue_pasted(
            TextureReady {
                generation: job.generation,
                image: image_id,
                chain,
            },
            image.shrunk,
        );
    }
    Ok(())
}

/// 根の全部の描画の見た目を `change` で替え、履歴の1回分にする（根ごとの `SetLooks` を並べる。
/// 根が1つなら、今までと同じ1つ）。`change` は文書・描画・部品の倍率・根の番号を受け取る。
fn change_looks(
    session: &mut Session,
    roots: &[NodeKey],
    label: &'static str,
    message: &str,
    started: Instant,
    change: impl Fn(&Document, &Draw, f32, NodeId) -> Option<([f32; 4], Option<TexUse>)>,
) -> Result<bool, &'static str> {
    let doc = session.doc.as_mut().ok_or(SELECT_PART)?;
    // 確定できなかったときは、ここで足した貼り方を文書から外す。
    let mark = doc.texture_mark();
    let mut edits = Vec::with_capacity(roots.len());
    let mut collect = || -> Result<(), &'static str> {
        for &key in roots {
            let id = doc.id_of(key).ok_or(CHANGED)?;
            let before = doc.subtree_looks(key).map_err(|_| CHANGED)?;
            let mut after = before.clone();
            let mut at = 0;
            for node in doc.subtree(id).map(NodeId) {
                let k = scale(doc, node);
                for slot in 0..doc.draws(node).len() {
                    let draw = doc.draws(node)[slot];
                    if let Some((base_color, use_)) = change(doc, &draw, k, id) {
                        let tex = use_
                            .map(|tex| doc.add_tex_use(tex))
                            .transpose()
                            .map_err(|_| "貼り方を文書に追加できませんでした")?;
                        after[at] = DrawLook { base_color, tex };
                    }
                    at += 1;
                }
            }
            if before != after {
                edits.push(Edit::SetLooks { key, before, after });
            }
        }
        Ok(())
    };
    if let Err(reason) = collect() {
        doc.rollback_textures(mark);
        return Err(reason);
    }
    if edits.is_empty() {
        doc.rollback_textures(mark);
        return Ok(false);
    }
    let step = if let [only] = roots {
        Step::new(label, edits, Some(*only))
    } else {
        let doc = &*doc;
        let primary = session.selection.and_then(|id| doc.key(id));
        Step::new(label, edits, primary).with_selection(session.picked.keys(doc))
    };
    let Some(applied) = edit::execute(session, step) else {
        if let Some(doc) = session.doc.as_mut() {
            doc.rollback_textures(mark);
        }
        return Err("画像の変更を確定できませんでした");
    };
    if applied.retextured {
        session.scene_dirty.instances = true;
        session.pending_patches.clear();
    }
    session.metrics.edit_commit = Some(started.elapsed());
    if session.history.can_undo() {
        session.status_text = message.into();
    }
    Ok(true)
}

#[derive(Clone, Copy)]
pub(super) enum Adjustment {
    Remove,
    Size(f32),
}

pub(super) fn adjust(session: &mut Session, adjustment: Adjustment) {
    if session.block_edit_if_locked() {
        return;
    }
    if session.selection.is_none() {
        return;
    }
    let Some(doc) = session.doc.as_ref() else {
        return;
    };
    let roots: Vec<NodeKey> = session
        .selection_roots()
        .iter()
        .filter_map(|root| doc.key(*root))
        .collect();
    if roots.is_empty() {
        return;
    }
    let (label, message) = match adjustment {
        Adjustment::Remove => ("画像を外す", "画像を外しました"),
        Adjustment::Size(size) if size.is_finite() && size > 0.0 => {
            ("画像の大きさ", "画像の大きさを変えました")
        }
        Adjustment::Size(_) => {
            session.status_text =
                "1枚の大きさには、0 より大きい有限の長さを入力してください".into();
            return;
        }
    };
    if let Err(reason) = change_looks(
        session,
        &roots,
        label,
        message,
        Instant::now(),
        |doc, draw, k, _| {
            let mut tex = *doc.tex_use(draw.tex?)?;
            tex.image?;
            match adjustment {
                Adjustment::Remove => {
                    let info_from = match tex.map {
                        UvMap::Vertex { info_from, .. } => info_from,
                        UvMap::Box { .. } | UvMap::Unresolved { .. } => None,
                    };
                    let mask = tex.cutoff.map(|cutoff| TexUse {
                        image: None,
                        sampling: Sampling::default(),
                        cutoff: Some(cutoff),
                        baked_box: None,
                        map: UvMap::Vertex {
                            transform: IDENTITY_TRANSFORM,
                            tex_coord: 0,
                            info_from,
                        },
                    });
                    Some((draw.base_color, mask))
                }
                Adjustment::Size(world) => {
                    let UvMap::Box { aspect, .. } = tex.map else {
                        return None;
                    };
                    let size = world / k;
                    if !(size.is_finite() && size > 0.0) {
                        return None;
                    }
                    tex.map = UvMap::Box { size, aspect };
                    Some((draw.base_color, Some(tex)))
                }
            }
        },
    ) {
        session.status_text = reason.into();
    }
}

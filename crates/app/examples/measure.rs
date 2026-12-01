//! 軽さを測る道具（起動から表示までの時間、使用メモリ、`report.json` の集計、基準との比の判定）。
//!
//! 使い方（リポジトリの直下で実行する。測り方と判定の決まりは `docs/measurements-lightness.md`）:
//!
//! ```text
//! measure launch  --bin <実行ファイル> --kind open|empty|new [--model <ファイル>] --name <名前>
//!                 --work <作業フォルダ> --result <結果.json> [--runs 5] [--settle-secs 3]
//! measure plan    --plan crates/app/examples/measure-plan.json --bin <実行ファイル>
//!                 --work <作業フォルダ> --result <結果.json> [--only launch|script]
//! measure script  --bin <実行ファイル> --script <手順.json> --work <作業フォルダ> [--runs 5]
//!                 --result <結果.json> --pick <名前>=<sampleの名前>:<項目> ...
//! measure collect --result <結果.json> --pick <名前>=<sampleの名前>:<項目> ... <report.json> ...
//! measure compare <基準.json> <比べる版.json> [--max <名前>=<上限>] ...
//! measure tally   <cargo test の記録> ...
//! measure suite   --bin <実行ファイル> --work <新しい作業フォルダ> <手順.json> ...
//! ```
//!
//! `launch` はアプリを `--script` で起動する（画面は透明のまま）。起動した時刻から、手順が
//! 合図のファイルを書き終えるまでを測り、その `--settle-secs` 秒後に macOS の `footprint` で
//! 使用メモリを読む。読んだら、自分が起動したプロセスだけを終わらせる。合図は、ファイルを
//! 開くときはレビューの保存（どの版も同じ中身を書く）、ほかは状態の書き出し。
//! `compare` の終了コードは、上限の中なら 0、越えたら 1、使い方の誤りは 2。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

const USAGE: &str = "measure plan|launch|script|collect|compare|tally ...（説明は crates/app/examples/measure.rs の先頭）";
/// 合図のファイルの名前（手順の `dump_state` が `--out` に書く）。
const READY: &str = "ready.json";
const READY_TIMEOUT: Duration = Duration::from_secs(180);

/// 判定の決まり。名前の先頭で種類を見分ける。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    /// 基準に対する比の上限。
    ratio: f64,
    /// 基準がこの値より小さいときは、比ではなく「この値以下」で判定する。
    floor: Option<f64>,
    /// 基準によらず、この値より小さくなければならない。
    below: Option<f64>,
}

fn rule_for(name: &str) -> Option<Rule> {
    let rule = |ratio, floor, below| {
        Some(Rule {
            ratio,
            floor,
            below,
        })
    };
    match name.split('.').next()? {
        "launch_s" | "first_present_ms" => rule(1.10, None, None),
        "footprint_mib" => rule(1.05, None, None),
        "frame_ms" => rule(1.10, Some(2.0), Some(16.7)),
        "edit_ms" => rule(1.10, Some(2.0), None),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Verdict {
    Pass,
    Fail(String),
    /// 判定の決まりが無い（記録だけ）。
    Recorded,
}

fn judge(name: &str, base: Option<f64>, value: Option<f64>, max: Option<f64>) -> Verdict {
    let Some(value) = value else {
        return if base.is_some() || max.is_some() {
            Verdict::Fail("比べる版の値がありません（未測定）".to_owned())
        } else {
            Verdict::Recorded
        };
    };
    if let Some(max) = max
        && value > max
    {
        return Verdict::Fail(format!("上限 {max} を越えています"));
    }
    let Some(rule) = rule_for(name) else {
        return if max.is_some() {
            Verdict::Pass
        } else {
            Verdict::Recorded
        };
    };
    if let Some(below) = rule.below
        && value >= below
    {
        return Verdict::Fail(format!("{below} 未満ではありません"));
    }
    let Some(base) = base else {
        return if max.is_some() || rule.below.is_some() {
            Verdict::Pass
        } else {
            Verdict::Recorded
        };
    };
    match rule.floor {
        Some(floor) if base < floor => {
            if value <= floor {
                Verdict::Pass
            } else {
                Verdict::Fail(format!("基準が {floor} 未満なので、{floor} 以下が上限です"))
            }
        }
        _ if value <= base * rule.ratio => Verdict::Pass,
        _ => Verdict::Fail(format!(
            "基準 {base} の {:.2} 倍（{:.4}）を越えています",
            rule.ratio,
            base * rule.ratio
        )),
    }
}

/// 中央値。空なら `None`。偶数個なら中の2つの平均。
fn median(values: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    })
}

/// 結果のファイル（`{"metrics": {名前: {"values": [...], "median": 値}}}`）に値を足して書く。
fn merge_result(path: &Path, metrics: &BTreeMap<String, Vec<f64>>) -> Result<(), String> {
    let mut root = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|err| format!("{} を読めません: {err}", path.display()))?,
        Err(_) => json!({}),
    };
    let object = root
        .as_object_mut()
        .ok_or_else(|| "結果のファイルはオブジェクトです".to_owned())?;
    let slot = object
        .entry("metrics")
        .or_insert_with(|| Value::Object(Map::new()));
    let table = slot
        .as_object_mut()
        .ok_or_else(|| "metrics はオブジェクトです".to_owned())?;
    for (name, values) in metrics {
        table.insert(
            name.clone(),
            json!({ "values": values, "median": median(values) }),
        );
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let text = serde_json::to_string_pretty(&root).map_err(|err| err.to_string())?;
    fs::write(path, text + "\n").map_err(|err| format!("{} に書けません: {err}", path.display()))
}

/// 今回測らなかった項目を、結果のファイルから外す。同じファイルを使い回したときに、前回の
/// 値が今回の値として残らないようにする。ファイルが無ければ何もしない。
fn forget_result(path: &Path, names: &[String]) -> Result<(), String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(());
    };
    let mut root: Value = serde_json::from_str(&text)
        .map_err(|err| format!("{} を読めません: {err}", path.display()))?;
    let Some(table) = root.get_mut("metrics").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let before = table.len();
    for name in names {
        table.remove(name);
    }
    if table.len() == before {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&root).map_err(|err| err.to_string())?;
    fs::write(path, text + "\n").map_err(|err| format!("{} に書けません: {err}", path.display()))
}

/// `--settle-secs`。負の数や有限でない数は、引数の誤りにする。
fn settle_of(args: &Args) -> Result<Duration, String> {
    Duration::try_from_secs_f64(args.number("settle-secs", 3.0)?)
        .map_err(|_| "--settle-secs は 0 以上の秒数です".to_owned())
}

fn read_medians(path: &Path) -> Result<BTreeMap<String, Option<f64>>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("{} を読めません: {err}", path.display()))?;
    let root: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    let table = root
        .get("metrics")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{} に metrics がありません", path.display()))?;
    Ok(table
        .iter()
        .map(|(name, entry)| (name.clone(), entry.get("median").and_then(Value::as_f64)))
        .collect())
}

/// `from`（フォルダ）から `to` への相対パス。どちらも正規化済みの絶対パス。
fn relative_from(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in shared..from.len() {
        out.push("..");
    }
    for part in &to[shared..] {
        out.push(part);
    }
    out
}

/// 手順の見本の `open_model` を、渡されたモデルへ向け直す（`--out` からの相対パス）。
fn retarget(template: &str, model_from_out: &Path) -> Result<String, String> {
    let mut root: Value = serde_json::from_str(template).map_err(|err| err.to_string())?;
    let steps = root
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "手順に steps がありません".to_owned())?;
    let step = steps
        .iter_mut()
        .find(|step| step.get("op").and_then(Value::as_str) == Some("open_model"))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "手順に open_model がありません".to_owned())?;
    let path = model_from_out
        .to_str()
        .ok_or_else(|| "モデルのパスを文字にできません".to_owned())?
        .replace('\\', "/");
    step.insert("path".to_owned(), Value::String(path));
    step.insert("relative_to".to_owned(), Value::String("out".to_owned()));
    serde_json::to_string_pretty(&root).map_err(|err| err.to_string())
}

/// `footprint` の出力から使用メモリ（バイト）を読む。
fn parse_footprint(output: &str) -> Option<f64> {
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("phys_footprint:")?;
        rest.split_whitespace().next()?.parse::<f64>().ok()
    })
}

/// 使用メモリ（MiB）。`footprint` が無い OS では `None`（未測定）。
fn footprint_mib(pid: u32) -> Option<f64> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let output = Command::new("footprint")
        .args(["-f", "bytes", "--noCategories", "-p", &pid.to_string()])
        .output()
        .ok()?;
    parse_footprint(&String::from_utf8_lossy(&output.stdout)).map(|bytes| bytes / 1_048_576.0)
}

struct Args {
    flags: BTreeMap<String, Vec<String>>,
    rest: Vec<String>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut flags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(name) = arg.strip_prefix("--") {
            let value = iter
                .next()
                .ok_or_else(|| format!("--{name} の値がありません"))?;
            flags
                .entry(name.to_owned())
                .or_default()
                .push(value.clone());
        } else {
            rest.push(arg.clone());
        }
    }
    Ok(Args { flags, rest })
}

impl Args {
    fn one(&self, name: &str) -> Result<&str, String> {
        self.flags
            .get(name)
            .and_then(|values| values.last())
            .map(String::as_str)
            .ok_or_else(|| format!("--{name} が必要です"))
    }

    fn opt(&self, name: &str) -> Option<&str> {
        self.flags
            .get(name)
            .and_then(|values| values.last())
            .map(String::as_str)
    }

    fn number(&self, name: &str, default: f64) -> Result<f64, String> {
        match self.opt(name) {
            Some(text) => text
                .parse()
                .map_err(|_| format!("--{name} は数です: {text}")),
            None => Ok(default),
        }
    }
}

/// 合図のファイルが書き終わっているか。時計は、名前が現れた時ではなく、ここで止める。
/// 版によって、ファイルを作ってから中身を書くか、書き終えてから名前を替えるかが違うので、
/// 名前が現れた時点では、含まれる仕事がそろわない。合図の JSON（レビューと状態）は、字下げの
/// 無い閉じ括弧で終わる（状態は改行が続く。途中の閉じ括弧には必ず字下げがある）。
fn ready_complete(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    let mut buffer = [0u8; 3];
    let take = len.min(3);
    let tail = &mut buffer[..take as usize];
    file.seek(SeekFrom::Start(len - take)).is_ok()
        && file.read_exact(tail).is_ok()
        && (tail.ends_with(b"\n}\n") || tail.ends_with(b"\n}"))
}

fn launch(args: &Args) -> Result<(), String> {
    let bin = fs::canonicalize(args.one("bin")?).map_err(|err| format!("--bin: {err}"))?;
    let kind = args.one("kind")?;
    let name = args.one("name")?;
    let result = PathBuf::from(args.one("result")?);
    let runs = args.number("runs", 5.0)? as usize;
    let settle = settle_of(args)?;
    let scripts = PathBuf::from(args.opt("scripts").unwrap_or("crates/app/e2e"));
    let template = fs::read_to_string(scripts.join(format!("measure-{kind}.json")))
        .map_err(|err| format!("measure-{kind}.json を読めません: {err}"))?;
    let model = match (kind, args.opt("model")) {
        ("open", Some(model)) => {
            Some(fs::canonicalize(model).map_err(|err| format!("--model: {err}"))?)
        }
        ("open", None) => return Err("--kind open には --model が必要です".to_owned()),
        _ => None,
    };
    let work = PathBuf::from(args.one("work")?).join(format!("{kind}-{name}"));
    let mut seconds = Vec::new();
    let mut memory = Vec::new();
    for run in 0..runs {
        let out = work.join(format!("run-{run}"));
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let out = fs::canonicalize(&out).map_err(|err| err.to_string())?;
        let ready = out.join(READY);
        let _ = fs::remove_file(&ready);
        let script_text = match &model {
            Some(model) => retarget(&template, &relative_from(&out, model))?,
            None => template.clone(),
        };
        let script = out.join("script.json");
        fs::write(&script, script_text).map_err(|err| err.to_string())?;
        let started = Instant::now();
        let mut child = Command::new(&bin)
            .arg("--script")
            .arg(&script)
            .arg("--out")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("起動できません: {err}"))?;
        let elapsed = loop {
            if ready_complete(&ready) {
                break started.elapsed();
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("合図の前にアプリが終わりました（{status}）"));
            }
            if started.elapsed() > READY_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err("合図が時間内に届きませんでした".to_owned());
            }
            sleep(Duration::from_micros(500));
        };
        sleep(settle);
        let footprint = footprint_mib(child.id());
        let _ = child.kill();
        let _ = child.wait();
        println!(
            "{kind}.{name} run {run}: {:.3} s, {}",
            elapsed.as_secs_f64(),
            footprint.map_or_else(
                || "footprint 未測定".to_owned(),
                |mib| format!("{mib:.1} MiB")
            )
        );
        seconds.push(elapsed.as_secs_f64());
        memory.extend(footprint);
    }
    let mut metrics = BTreeMap::new();
    metrics.insert(format!("launch_s.{kind}.{name}"), seconds);
    if memory.len() == runs {
        metrics.insert(format!("footprint_mib.{kind}.{name}"), memory);
    }
    merge_result(&result, &metrics)
}

/// `report.json` の中から `<sampleの名前>:<項目>` の値を取る。`metrics:<項目>` は終了時の性能値。
/// `<後のsample>--<前のsample>:<項目>` と書くと、2つの sample の差（積算値の増えた分）を取る。
fn pick_value(report: &Value, source: &str) -> Option<f64> {
    let (label, field) = source.rsplit_once(':')?;
    if let Some((later, earlier)) = label.split_once("--") {
        let later = pick_value(report, &format!("{later}:{field}"))?;
        return Some(later - pick_value(report, &format!("{earlier}:{field}"))?);
    }
    if label == "metrics" {
        return report.get("metrics")?.get(field)?.get("value")?.as_f64();
    }
    report
        .get("samples")?
        .as_array()?
        .iter()
        .find(|sample| sample.get("label").and_then(Value::as_str) == Some(label))?
        .get(field)?
        .as_f64()
}

/// 手順を `--runs` 回流し（1回ごとに別の `--out`）、`report.json` から `--pick` の値を集める。
/// 手順が失敗したら、そこで止まる。
fn script(args: &Args) -> Result<(), String> {
    let bin = fs::canonicalize(args.one("bin")?).map_err(|err| format!("--bin: {err}"))?;
    let steps = PathBuf::from(args.one("script")?);
    let work = PathBuf::from(args.one("work")?);
    let runs = args.number("runs", 5.0)? as usize;
    let mut reports = Vec::new();
    for run in 0..runs {
        let out = work.join(format!("run-{run}"));
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let status = Command::new(&bin)
            .arg("--script")
            .arg(&steps)
            .arg("--out")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("起動できません: {err}"))?;
        if !status.success() {
            return Err(format!(
                "{} の {run} 回目が失敗しました（{status}）。{} を見てください",
                steps.display(),
                out.join("report.json").display()
            ));
        }
        reports.push(out.join("report.json"));
    }
    collect_reports(args, &reports)
}

/// 自動操作の手順を順に流し、通ったかを出す（`docs/verify.md` の表の確認）。続きものの手順
/// （`flow-1`・`flow-2` など、名前の末尾の番号だけが違うもの）は、同じ `--out` を使う。
/// キーの割り当てを保存する手順（`keys-*`・`guide-09-*`）には、その `--out` の中の
/// `keymap.json` を `--keymap` で渡す。`--work` は新しいフォルダにする。
fn suite(args: &Args) -> Result<bool, String> {
    let bin = fs::canonicalize(args.one("bin")?).map_err(|err| format!("--bin: {err}"))?;
    let work = PathBuf::from(args.one("work")?);
    let mut failed = Vec::new();
    for script in &args.rest {
        let stem = Path::new(script)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| format!("手順の名前を読めません: {script}"))?;
        let family = match stem.rsplit_once('-') {
            Some((head, tail)) if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => {
                head
            }
            _ => stem,
        };
        let out = work.join(family);
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let mut command = Command::new(&bin);
        command.arg("--script").arg(script).arg("--out").arg(&out);
        if stem.starts_with("keys-") || stem.starts_with("guide-09") {
            command.arg("--keymap").arg(out.join("keymap.json"));
        }
        let started = Instant::now();
        let status = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("起動できません: {err}"))?;
        let seconds = started.elapsed().as_secs_f64();
        // 続きものは同じフォルダへ書くので、結果を手順ごとの名前で残す。
        let report = out.join(format!("report-{stem}.json"));
        let _ = fs::copy(out.join("report.json"), &report);
        if status.success() {
            println!("{stem}: 成功（{seconds:.1} 秒）");
        } else {
            let reason = fs::read_to_string(&report)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| {
                    let steps = value.get("steps")?.as_array()?;
                    let step = steps.iter().find(|step| {
                        step.get("status").and_then(Value::as_str) == Some("failed")
                    })?;
                    Some(format!(
                        "手順 {}（{}）: {}",
                        step.get("index")?,
                        step.get("op")?.as_str()?,
                        step.get("message")?.as_str()?
                    ))
                })
                .unwrap_or_else(|| format!("{status}"));
            println!("{stem}: 失敗。{reason}");
            failed.push(stem.to_owned());
        }
    }
    println!(
        "手順 {} 本のうち、失敗 {} 本 {failed:?}",
        args.rest.len(),
        failed.len()
    );
    Ok(failed.is_empty())
}

/// 測る項目の一覧（`crates/app/examples/measure-plan.json`）を上から順に流す。`launch` と `script` を
/// 同じ `--bin`・`--work`・`--result` で呼ぶのと同じ。素材のファイルが無い項目は飛ばして、
/// 「未測定」と出す（公開していないモデルなど）。
fn plan(args: &Args) -> Result<(), String> {
    let text = fs::read_to_string(args.one("plan")?).map_err(|err| format!("--plan: {err}"))?;
    let root: Value = serde_json::from_str(&text).map_err(|err| format!("--plan: {err}"))?;
    let only = args.opt("only");
    let text_of = |entry: &Value, key: &str| -> Result<String, String> {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("一覧の項目に {key} がありません"))
    };
    let shared = |entry: &Value| -> Result<Args, String> {
        let mut flags = args.flags.clone();
        flags.remove("plan");
        flags.remove("only");
        if let Some(runs) = entry.get("runs").and_then(Value::as_u64) {
            flags.insert("runs".to_owned(), vec![runs.to_string()]);
        }
        Ok(Args {
            flags,
            rest: Vec::new(),
        })
    };
    let entries = |key: &str| -> Vec<Value> {
        if only.is_some_and(|only| only != key) {
            return Vec::new();
        }
        root.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for entry in entries("launch") {
        let mut one = shared(&entry)?;
        let name = text_of(&entry, "name")?;
        one.flags
            .insert("kind".to_owned(), vec![text_of(&entry, "kind")?]);
        if let Some(model) = entry.get("model").and_then(Value::as_str) {
            if !Path::new(model).exists() {
                println!("{name}: 素材 {model} が無いので未測定");
                let kind = text_of(&entry, "kind")?;
                forget_result(
                    Path::new(args.one("result")?),
                    &[
                        format!("launch_s.{kind}.{name}"),
                        format!("footprint_mib.{kind}.{name}"),
                    ],
                )?;
                continue;
            }
            one.flags.insert("model".to_owned(), vec![model.to_owned()]);
        }
        one.flags.insert("name".to_owned(), vec![name]);
        launch(&one)?;
    }
    for entry in entries("script") {
        let mut one = shared(&entry)?;
        let name = text_of(&entry, "name")?;
        if let Some(missing) = entry
            .get("needs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|path| !Path::new(path).exists())
        {
            println!("{name}: 素材 {missing} が無いので未測定");
            let stale: Vec<String> = entry
                .get("picks")
                .and_then(Value::as_object)
                .map(|picks| picks.keys().cloned().collect())
                .unwrap_or_default();
            forget_result(Path::new(args.one("result")?), &stale)?;
            continue;
        }
        let work = PathBuf::from(args.one("work")?).join(&name);
        one.flags
            .insert("work".to_owned(), vec![work.to_string_lossy().into_owned()]);
        one.flags
            .insert("script".to_owned(), vec![text_of(&entry, "script")?]);
        let picks = entry
            .get("picks")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{name}: picks がありません"))?;
        one.flags.insert(
            "pick".to_owned(),
            picks
                .iter()
                .filter_map(|(metric, source)| Some(format!("{metric}={}", source.as_str()?)))
                .collect(),
        );
        script(&one)?;
    }
    Ok(())
}

fn collect(args: &Args) -> Result<(), String> {
    let reports: Vec<PathBuf> = args.rest.iter().map(PathBuf::from).collect();
    collect_reports(args, &reports)
}

fn collect_reports(args: &Args, paths: &[PathBuf]) -> Result<(), String> {
    let result = PathBuf::from(args.one("result")?);
    let picks = args
        .flags
        .get("pick")
        .ok_or_else(|| "--pick が必要です".to_owned())?;
    let mut reports = Vec::new();
    for path in paths {
        let text = fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
        reports.push(
            serde_json::from_str::<Value>(&text)
                .map_err(|err| format!("{}: {err}", path.display()))?,
        );
    }
    if reports.is_empty() {
        return Err("report.json を1つ以上渡してください".to_owned());
    }
    let mut metrics = BTreeMap::new();
    for pick in picks {
        let (name, source) = pick
            .split_once('=')
            .ok_or_else(|| format!("--pick は 名前=sample:項目 です: {pick}"))?;
        let values: Vec<f64> = reports
            .iter()
            .filter_map(|report| pick_value(report, source))
            .collect();
        if values.len() != reports.len() {
            return Err(format!(
                "{source} が {} 件中 {} 件にしかありません",
                reports.len(),
                values.len()
            ));
        }
        println!(
            "{name}: 中央値 {:?}（{} 回）",
            median(&values),
            values.len()
        );
        metrics.insert(name.to_owned(), values);
    }
    merge_result(&result, &metrics)
}

fn compare(args: &Args) -> Result<bool, String> {
    let [base, candidate] = args.rest.as_slice() else {
        return Err("compare <基準.json> <比べる版.json>".to_owned());
    };
    let base = read_medians(Path::new(base))?;
    let candidate = read_medians(Path::new(candidate))?;
    let mut caps = BTreeMap::new();
    for cap in args.flags.get("max").map(Vec::as_slice).unwrap_or_default() {
        let (name, value) = cap
            .split_once('=')
            .ok_or_else(|| format!("--max は 名前=上限 です: {cap}"))?;
        let value: f64 = value
            .parse()
            .map_err(|_| format!("--max の上限は数です: {cap}"))?;
        caps.insert(name.to_owned(), value);
    }
    let mut names: Vec<&String> = base
        .keys()
        .chain(candidate.keys())
        .chain(caps.keys())
        .collect();
    names.sort();
    names.dedup();
    // 比べる項目が1つも無いのは、測定が動いていないときである。成功にしない。
    if names.is_empty() {
        return Err("比べる項目が1つもありません（結果のファイルに測定値がありません）".to_owned());
    }
    let mut ok = true;
    for name in names {
        let b = base.get(name).copied().flatten();
        let c = candidate.get(name).copied().flatten();
        let verdict = judge(name, b, c, caps.get(name).copied());
        let show = |v: Option<f64>| v.map_or_else(|| "未測定".to_owned(), |v| format!("{v:.4}"));
        let mark = match &verdict {
            Verdict::Pass => "合格".to_owned(),
            Verdict::Recorded => "記録のみ".to_owned(),
            Verdict::Fail(reason) => {
                ok = false;
                format!("不合格: {reason}")
            }
        };
        println!("{name}: 基準 {} → {} … {mark}", show(b), show(c));
    }
    Ok(ok)
}

/// `cargo test` の記録から、試験の件数を数える（検証の記録に書く数）。
fn tally_text(text: &str) -> [u64; 4] {
    let mut totals = [0u64; 4];
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("test result:") else {
            continue;
        };
        totals[0] += 1;
        for (slot, word) in [(1, "passed"), (2, "failed"), (3, "ignored")] {
            let count = rest
                .split(';')
                .find_map(|part| part.trim().strip_suffix(word))
                .and_then(|part| part.split_whitespace().last())
                .and_then(|number| number.parse::<u64>().ok());
            totals[slot] += count.unwrap_or(0);
        }
    }
    totals
}

fn tally(args: &Args) -> Result<bool, String> {
    let mut totals = [0u64; 4];
    for path in &args.rest {
        let text = fs::read_to_string(path).map_err(|err| format!("{path}: {err}"))?;
        for (total, part) in totals.iter_mut().zip(tally_text(&text)) {
            *total += part;
        }
    }
    let [suites, passed, failed, ignored] = totals;
    println!("試験の組 {suites}、成功 {passed}、失敗 {failed}、ignored {ignored}");
    Ok(failed == 0 && suites > 0)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, tail)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let parsed = match parse_args(tail) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let outcome = match command.as_str() {
        "launch" => launch(&parsed).map(|()| true),
        "script" => script(&parsed).map(|()| true),
        "plan" => plan(&parsed).map(|()| true),
        "collect" => collect(&parsed).map(|()| true),
        "compare" => compare(&parsed),
        "tally" => tally(&parsed),
        "suite" => suite(&parsed),
        _ => Err(USAGE.to_owned()),
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_or_broken_wait_is_an_argument_error() {
        let args =
            |value: &str| parse_args(&["--settle-secs".to_owned(), value.to_owned()]).unwrap();
        for bad in ["-1", "nan", "inf", "1e400"] {
            assert!(settle_of(&args(bad)).is_err(), "{bad}");
        }
        assert_eq!(settle_of(&args("0.5")), Ok(Duration::from_millis(500)));
        assert_eq!(
            settle_of(&parse_args(&[]).unwrap()),
            Ok(Duration::from_secs(3))
        );
    }

    #[test]
    fn compare_needs_metrics_and_skipped_items_lose_old_values() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/measure-empty");
        fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty.json");
        fs::write(&empty, "{\"metrics\":{}}\n").unwrap();
        let path = empty.to_str().unwrap().to_owned();
        // 測った値が1つも無い比較は、成功にしない。
        assert!(compare(&parse_args(&[path.clone(), path]).unwrap()).is_err());

        // 今回飛ばした項目に、前回の値を残さない。
        let result = dir.join("result.json");
        let _ = fs::remove_file(&result);
        let mut metrics = BTreeMap::new();
        metrics.insert("launch_s.open.heavy".to_owned(), vec![1.0; 5]);
        metrics.insert("launch_s.open.sample".to_owned(), vec![0.3; 5]);
        merge_result(&result, &metrics).unwrap();
        forget_result(&result, &["launch_s.open.heavy".to_owned()]).unwrap();
        let medians = read_medians(&result).unwrap();
        assert!(!medians.contains_key("launch_s.open.heavy"));
        assert_eq!(medians["launch_s.open.sample"], Some(0.3));
        // 結果のファイルがまだ無いときは、何もしない。
        forget_result(&dir.join("none.json"), &["x".to_owned()]).unwrap();
        assert!(!dir.join("none.json").exists());
    }

    #[test]
    fn ready_signal_needs_the_whole_state_file() {
        let dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/measure-ready-signal");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ready.json");
        let _ = fs::remove_file(&path);
        assert!(!ready_complete(&path));
        // 0.1.0 はファイルを作ってから中身を書く。途中の閉じ括弧は字下げつきなので、合図にしない。
        fs::write(&path, "").unwrap();
        assert!(!ready_complete(&path));
        fs::write(
            &path,
            "{\n  \"nodes\": [\n    {\n      \"closed\": true\n    }\n",
        )
        .unwrap();
        assert!(!ready_complete(&path));
        fs::write(&path, "{\n  \"nodes\": []\n}\n").unwrap();
        assert!(ready_complete(&path));
        // レビューのファイルは、閉じ括弧の後に改行が無い。途中の閉じ括弧は合図にしない。
        fs::write(&path, "{\n  \"model\": {\n    \"size_bytes\": 1\n  }").unwrap();
        assert!(!ready_complete(&path));
        fs::write(&path, "{\n  \"views\": []\n}").unwrap();
        assert!(ready_complete(&path));
    }

    #[test]
    fn median_of_odd_even_and_empty() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[f64::NAN, 5.0]), Some(5.0));
    }

    #[test]
    fn ratio_limit_is_inclusive() {
        // 起動の時間は 1.10 倍まで、使用メモリは 1.05 倍まで。ちょうどは通り、越えると落ちる。
        assert_eq!(
            judge("launch_s.open.sample", Some(1.0), Some(1.10), None),
            Verdict::Pass
        );
        assert!(matches!(
            judge("launch_s.open.sample", Some(1.0), Some(1.11), None),
            Verdict::Fail(_)
        ));
        assert_eq!(
            judge("footprint_mib.open.sample", Some(400.0), Some(420.0), None),
            Verdict::Pass
        );
        assert!(matches!(
            judge("footprint_mib.open.sample", Some(400.0), Some(420.1), None),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn small_values_use_the_two_ms_floor() {
        // 基準が 2 ミリ秒未満なら、比ではなく「2 ミリ秒以下」。
        assert_eq!(
            judge("edit_ms.commit", Some(0.5), Some(1.9), None),
            Verdict::Pass
        );
        assert!(matches!(
            judge("edit_ms.commit", Some(0.5), Some(2.1), None),
            Verdict::Fail(_)
        ));
        assert!(matches!(
            judge("edit_ms.copy", Some(10.0), Some(11.5), None),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn frame_time_must_stay_below_one_frame() {
        assert!(matches!(
            judge("frame_ms.orbit", Some(16.0), Some(16.7), None),
            Verdict::Fail(_)
        ));
        assert_eq!(
            judge("frame_ms.orbit", Some(11.0), Some(12.0), None),
            Verdict::Pass
        );
        // 基準が無くても、1コマの上限は掛かる。
        assert_eq!(
            judge("frame_ms.drag1000", None, Some(12.0), None),
            Verdict::Pass
        );
        assert!(matches!(
            judge("frame_ms.drag1000", None, Some(17.0), None),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn caps_and_missing_values() {
        assert_eq!(
            judge("stl_s.heavy", None, Some(2.0), Some(2.0)),
            Verdict::Pass
        );
        assert!(matches!(
            judge("stl_s.heavy", None, Some(2.01), Some(2.0)),
            Verdict::Fail(_)
        ));
        assert_eq!(
            judge("history_bytes.x", Some(1.0), Some(9.0), None),
            Verdict::Recorded
        );
        assert!(matches!(
            judge("launch_s.open.sample", Some(1.0), None, None),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn compare_exit_follows_the_verdicts() {
        let dir = std::env::temp_dir().join(format!("measure-selftest-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, value: f64| {
            let path = dir.join(name);
            let _ = fs::remove_file(&path);
            let mut metrics = BTreeMap::new();
            metrics.insert("launch_s.open.sample".to_owned(), vec![value; 5]);
            merge_result(&path, &metrics).unwrap();
            path.to_str().unwrap().to_owned()
        };
        let base = write("base.json", 0.30);
        let same = write("same.json", 0.33);
        let slow = write("slow.json", 0.34);
        let run = |candidate: &str| {
            compare(&parse_args(&[base.clone(), candidate.to_owned()]).unwrap()).unwrap()
        };
        assert!(run(&same));
        assert!(!run(&slow));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn script_is_pointed_at_the_model() {
        let out = Path::new("/work/target/measure/open-x/run-0");
        let model = Path::new("/work/assets/samples/a.glb");
        let relative = relative_from(out, model);
        assert_eq!(relative, Path::new("../../../../assets/samples/a.glb"));
        let text = retarget(
            r#"{"steps":[{"op":"open_model","path":"x.glb"},{"op":"wait_idle"}]}"#,
            &relative,
        )
        .unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value["steps"][0]["path"],
            "../../../../assets/samples/a.glb"
        );
        assert_eq!(value["steps"][0]["relative_to"], "out");
    }

    #[test]
    fn tally_sums_the_result_lines() {
        let log = "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured\n\
                   noise\n  test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured\n";
        assert_eq!(tally_text(log), [2, 5, 1, 1]);
    }

    #[test]
    fn footprint_and_report_values_are_read() {
        let text = "Auxiliary data:\n    phys_footprint: 3097128 B\n    phys_footprint_peak: 9 B\n";
        assert_eq!(parse_footprint(text), Some(3_097_128.0));
        assert_eq!(parse_footprint("nothing"), None);
        let report = json!({
            "metrics": {"first_present_ms": {"value": 17.5}},
            "samples": [{"label": "opened", "frame_cpu_avg_ms": 0.1}],
        });
        assert_eq!(pick_value(&report, "metrics:first_present_ms"), Some(17.5));
        assert_eq!(pick_value(&report, "opened:frame_cpu_avg_ms"), Some(0.1));
        assert_eq!(pick_value(&report, "missing:frame_cpu_avg_ms"), None);
        let drag = json!({"samples": [
            {"label": "step3:press", "uploaded_bytes": 100},
            {"label": "step3:before-release", "uploaded_bytes": 100},
        ]});
        let source = "step3:before-release--step3:press:uploaded_bytes";
        assert_eq!(pick_value(&drag, source), Some(0.0));
    }
}

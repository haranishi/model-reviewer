# Implementation Plan（段階A）

設計は [design-a.md](design-a.md) と分冊。この文書と、各タスクが挙げる設計の文書だけを渡された実装者が進められるように書いた。後半（まとめる・STL・計測・仕上げ）は [tasks-a-2.md](tasks-a-2.md) に続く。

## 全体の順
```
0 測る土台   M1 道具と 0.1.0 の測り直し ─▶ M2 配布物の大きさの判定
1 型         C0 契約の先置き（振る舞いを変えない）
2 選ぶ       R1 描画 ・ D1 文書と履歴 ─▶ S1 集合をつなぐ ─▶ S2 操作を全部に当てる ─▶ S3 入力と画面
3 まとめる   T1 名前 ─▶ T2 付け替えの計算 ─▶ T3 まとめる・ばらす・ドラッグ ─▶ T4 そろえる      （tasks-a-2.md）
4 渡す・測る X1 検査と書く処理 ─▶ X2 つなぐ ─▶ X3 状態と回数 ／ Q1 角度と円
5 仕上げ     F1 文書 ─▶ F2 検証と軽さの判定
```
- 上から順に進める。1タスクが1回の commit で、どのタスクの後もビルドと全試験が通る。
- **利用者に見える入口は、中身がそろったタスクで開ける。** 複数選択は S3、まとめるは T3、STL は X2 で初めて画面とキーから届く。それまでは `Command` と試験からだけ届く。
- R1 と D1 は触るファイルが重ならない。どちらを先にしてもよい。

## 進め方の約束
- **着手前に読むもの**: [design-a.md](design-a.md)、[design-a-decisions.md](design-a-decisions.md)（落とし穴9件と未確認）、[design-a-testing.md](design-a-testing.md)、自分のタスクが挙げる文書、第3段階の「3つの OS で同じ結果にするための決まり」。
- **共通の合格条件**（下の「確かめる」では「共通4つ」と書く）:
  `cargo fmt --all --check` ／ `cargo clippy --all-targets --workspace --locked -- -D warnings` ／ `cargo test --workspace --locked` ／ `cargo build --release --locked`
- 既存の試験を消さず、弱めない。期待する値を直すときは、比べる項目を減らさず、直した試験を報告する。既存の自動操作の手順（35 本）は書き換えない。
- 外部のクレートを足さない。`Cargo.lock` の差分は 0 行にする。要ると分かったら、作業を止めて理由を伝える。
- 境界に書いたファイルの外を変えない。型に項目を足したせいで通らなくなる組み立ては、足した分だけ直してよい（直したファイルを報告する）。
- 実機の自動操作は `target/release/model-reviewer --script crates/app/e2e/<名前>.json --out target/e2e/<名前>` で流す。画面は透明のまま動く。GPU の試験（`--include-ignored`）と実機の手順を実行していなければ、「未確認」と報告する。
- 「要確認」と書いた項目は、使う前に依存の実物か小さな試験で確かめ、結果を報告する。API を推測で書かない。
- 文書とコードに、個人名・メール・ホームの絶対パス・作業に使った道具の名前を書かない。画面の言葉は日本語にする。

- [x] 0. 測る土台
- [x] 0.1 M1 測る道具と、0.1.0 の測り直し（[design-a-lightness.md](design-a-lightness.md) の「足りない道具」）
  - 道具は Rust で書く（2026-12-01 に変更。残す道具を Rust 以外の言語で増やさない決まり）: `crates/app/examples/measure.rs`（`plan`・`launch`・`script`・`collect`・`compare`・`tally`）と、測るための手順 `measure-open.json`・`measure-empty.json`・`measure-new.json`・`measure-orbit.json`、一覧 `crates/app/examples/measure-plan.json`。0.1.0 にもある手順の種類だけで書く
  - タグ `v0.1.0` を別のフォルダでビルドし、L1〜L9 を5回ずつ測る。機械・OS・条件・回数と値を `docs/measurements-lightness.md` に書く。測れなかった値は「未測定」と書く
  - 追加する試験: 同じファイルの中の自己試験（中央値、比の判定、上限を越えたときの結果を、置いた JSON で確かめる）。`cargo test` が流す
  - 確かめる: 共通4つ、実機で `measure launch` を見本に対して1回
  - 済み（2026-12-01）: 自己試験 10 件、0.1.0 を一覧どおり5回ずつ測定。公開していない机の見本と重いモデルは未測定（素材が無い）
  - _Boundary: `crates/app/examples/measure.rs`、`crates/app/Cargo.toml`（example の宣言だけ）、`crates/app/e2e/measure-*.json`、`docs/measurements*.md`、`docs/verify.md`_ ／ _Depends: なし_ ／ _Requirements: 1.1, 1.2, 1.10_
- [x] 0.2 M2 配布物の大きさの判定（同じ文書の「配布物の大きさ」）
  - `scripts/release/size-baseline.json`（0.1.0 の3つの配布物のバイト数と、段階ごとの倍率）。`package.py` が上限を越えたら失敗で止まる。配布の CI がこの判定を通る
  - 0.1.0 のバイト数は公開版のリリースから取った値（2026-12-01。依頼者から受け取った）
  - 追加する試験: `python3 scripts/release/package.py --selftest`（上限ちょうどは通り、1 バイト越えると失敗。新しい `.py` は足さない）
  - 確かめる: 共通4つ、`python3 scripts/release/package.py --selftest`。手元の配布物の手順は F2 で行う
  - _Boundary: `scripts/release/`、`.github/workflows/release.yml`、`docs/build.md`_ ／ _Depends: なし_ ／ _Requirements: 1.4, 1.11_

- [x] 1. 型
- [x] 1.1 C0 契約の先置き（[design-a-data.md](design-a-data.md)。**振る舞いを変えない**）
  - 済み（2026-12-01）: 全試験 873 件、`smoke` の画像が 0.1.0 とバイト単位で同じ。`Step.select` は公開の項目から `select()` に替えた（並びを足しても `Step` を 80 バイトに保つため。変形1回の履歴は 224 バイトのまま）
  - `core::selection`（`SelectionSet` を中身まで）。`SourceFacts` と `Model.source`（既定は空。組み立てている所を全部直す）。`Step::with_selection` と `Applied.selection`。`FrameParams.others`・`primary`（描画器はまだ読まない）
  - 追加する試験（単体）: `selection.rs` の中に、足す・外す・基準の移り方、根の並び、範囲のつなぎ方、鍵からの引き直し。既存の試験は値を変えずに通り、件数が減らない
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core selection`、実機で `smoke`・`flow-1`・`edit-1`（画像が変わらない）
  - _Boundary: `core/src/{selection,scene,history,lib}.rs`、`render/src/plan.rs`、組み立ての直し（全クレート。機械的な直しだけ）_ ／ _Depends: なし_ ／ _Requirements: 2.6, 2.7, 3.6, 3.9_

- [x] 2. まとめて選ぶ
- [x] 2.1 R1 描画：複数の範囲（[design-a-data.md](design-a-data.md) の「描画との境界」）
  - 済み（2026-12-01）: GPU なし 4 件（`plan.rs` 3、定数のバイト列 1）、GPU 4 件。`--include-ignored` で全 961 件が通る。撮った画像で、基準が太く、ほかが細いことを目で確かめた。範囲を分ける関数は `render::plan::split_selection`
  - 印（`FLAG_PICKED`）と、前との差だけを書く処理。インスタンスを作り直した後の付け直し。強調・変形・輪郭のシェーダー。輪郭の2段階と、低い値用のパイプライン（初めて要るときに作る）。`RenderStats` に印を書いた回数とパイプラインを作った回数
  - 追加する試験（単体）: `render/tests/plan.rs` に、範囲の並びから印を付ける位置が決まること、差だけを書くこと、1個のときの定数のバイト列が今と同じこと。GPU（`#[ignore]`）: `two_parts_get_outlines_and_the_primary_is_thicker`、`picked_parts_move_with_the_drag`、`single_selection_image_is_unchanged`、`flags_survive_instance_rebuild`
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-render`、GPU のある環境で `cargo test -p model-reviewer-render --locked -- --include-ignored`
  - _Boundary: `render/src/{lib,instances,outline,pipelines,plan,display}.rs`、`render/src/shaders/`、`render/tests/`_ ／ _Depends: C0_ ／ _Requirements: 1.6, 3.4, 3.5, 3.9_
- [x] 2.2 D1 文書と履歴：まとめた構造変更（[design-a-data.md](design-a-data.md) の「履歴」「文書」）
  - 済み（2026-12-01）: `core/tests/batch.rs` 8 件（乱数 200 通り）、`history.rs` に 6 件。付け替えは `world` に触れない形に変えた（理由は設計）。`Applied.batches` を足した（S1 の引き直しと、X3 の回数に使う）
  - `doc/batch.rs`（まとめた削除・挿入・付け替え）、`set_name`、`empty_piece`、`Edit` の4種と適用、表示の設定と注釈の並べ替え
  - 追加する試験（単体）: `core/tests/batch.rs`（1個ずつの結果と一致、取り消しでビット単位に戻る、断ると変わらない、種を固定した乱数 200 通り）。`core/tests/history.rs` に4種の前進・取り消し・やり直しと、途中で断られたときの巻き戻し
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core --test batch --test history`
  - _Boundary: `core/src/{doc,history,visibility,review}.rs`、`core/src/doc/batch.rs`、`core/tests/{batch,history,doc}.rs`_ ／ _Depends: C0_ ／ _Requirements: 2.2, 2.3, 2.9, 3.7, 4.1, 4.2, 4.5_
- [x] 2.3 S1 集合をつなぐ（[design-a-selection.md](design-a-selection.md) の型 C・D の行）
  - 済み（2026-12-01）: `multi.rs` 9 件、`dump_state_has_selected`、`frame_selection_is_one_range_for_a_single_part`。全 902 件。実機で `flow-1`→`flow-2`・`edit-3`・`smoke`（画像は同じ時刻に流した 0.1.0 とバイト単位で同じ）
  - 既存の試験は `Session.selection` へ直に書く（10 箇所）。書き換えずに通すため、直に書かれた値は次の `apply` で基準1個の集合として受け入れ、`apply` の終わりで食い違いを確かめる形にした。直した既存の試験は `dims.rs` の `DimsView` の組み立て3か所（`count` を足しただけ）
  - `Session.picked`、書く口 `parts::set_selection`、`apply` の終わりの確かめ、選択の版。`Command` の `SelectToggle`・`SelectRows`・`SelectAll`・`ViewClickAdd`（画面とキーにはまだつながない）。適用の前後の鍵の控えと引き直し。描画へ渡す範囲の控え。「選択を表示」と外形を選択全体に。状態の `selected` と `nodes[i].parent`
  - 追加する試験（単体）: `app/tests/multi.rs`（新規）に、足す・外す・範囲・全部・Esc、構造の変更の後も選択が同じ部品を指すこと、描画へ渡す値が1個のとき今と同じこと。自動操作の `dump_state_has_selected`
  - 確かめる: 共通4つ、`cargo test -p model-reviewer --test multi --test select --test undo`、実機で `flow-1`→`flow-2`・`edit-3`
  - _Boundary: `app/src/session/{mod,parts,pick,edit,camera,dims,notes,persist}.rs`、`app/src/{command,gpu_view}.rs`、`app/src/automation/state.rs`、`app/tests/`_ ／ _Depends: C0、R1_ ／ _Requirements: 2.5, 3.3, 3.4, 3.6, 3.9, 3.10_
- [x] 2.4 S2 操作を選択の全部に当てる（同じ文書の型 B の行）
  - 済み（2026-12-01）: `multi.rs` に 7 件（矢印・キーの数値・ハンドル・複製・削除・非表示と色・数値の欄。3通りずつ）、`texture.rs` に 1 件（貼る・大きさ・外す）。全 910 件。実機で `edit-1`〜`edit-3`・`color-1`・`keymove-1`・`tex-2`・`flow-1`→`flow-2`。`heavy-edit` は1回流し、変形100回の履歴が 22,400 バイトで 0.1.0 と同じ、値の桁も同じ（5回ずつの判定は F2）
  - 自動操作をまとめて流す `measure suite` を足した（手順の本数が増えるため）
  - 変形（ハンドル・キー・矢印）、複製、削除、非表示、色、画像を貼る・外す・大きさ。根が1つなら今の `Edit`、2つ以上なら並べるか、まとめた変更。複数のときの拡大は同じ倍率だけ。色と画像の欄の集計
  - 追加する試験（単体）: 一覧の型 B の行ごとに、1個・複数・親子まじりの3通り（`app/tests/multi.rs` と、既存の `edit`・`undo`・`color`・`texture`・`keymove` に足す）。どれも「操作 → 取り消し → やり直し」で文書がビット単位に戻る
  - 確かめる: 共通4つ、`cargo test -p model-reviewer`、実機で `edit-1`〜`edit-3`・`color-1`・`keymove-1`・`tex-2`・`heavy-edit`（値の桁が変わらない）
  - _Boundary: `app/src/session/{edit,keymove,parts,color,texture,mod}.rs`、`app/tests/`_ ／ _Depends: D1、S1_ ／ _Requirements: 2.2, 3.5, 3.6, 3.7, 3.9_
- [x] 2.5 S3 入力と画面（[design-a-ui.md](design-a-ui.md) の「見分け」「一覧の選択」「右のパネル」）
  - 済み（2026-12-01）: 全 917 件。実機で既存 35 本と `multi-1`・`multi-2` の計 37 本。危険①の表は [verification-a-selection.md](verification-a-selection.md)（未確認 2 欄）。**要確認**は `select::shift_click_adds_and_shift_drag_pans_without_selecting` で確かめた（egui 0.37 で、クリックとドラッグは同じ押下で両方立たない）
  - 設計からの変更: Cmd+A はキーの表に足さず役目の決まったキーにした。印は行の右端。理由は design-a-ui.md。直した既存の試験: `toolrail.rs` のヘルプの行の一覧（1行足した）、`gizmo_view.rs` の入力の組み立て、`automation/tests.rs` の `ClickWidget` の照合
  - 3D ビューの Shift とクリック、一覧の Cmd・Shift とクリックと行の印、Cmd+A（キーの表に足す）、右のパネルの「N 個を選択」、状態欄、ヘルプ。自動操作の `click_widget` の `modifiers`。**要確認**（クリックとドラッグが両方立たないこと）を先に確かめる
  - 追加する試験: 単体は `app/tests/{view,tree,inspector,layout,keymap}.rs` に、Shift とクリック／ドラッグの4通り、行の印、修飾キーつきのクリックが積む `Command`、幅 960。自動操作は `multi-1.json`・`multi-2.json`（新規）と、`click_widget_takes_modifiers`
  - `verification-a.md` を作り、危険①の表の行を3つの列で埋める（空の欄を残さない）
  - 確かめる: 共通4つ、実機で `multi-1`・`multi-2` と、既存の 35 本（特に `color-1`・`keymove-1`・`inspect-1`）
  - _Boundary: `app/src/ui/{viewport,tree,mod,status,help,ids,inspector}.rs`、`app/src/{app,command}.rs`、`app/src/keymap/actions.rs`、`app/src/automation*`、`app/e2e/`、`app/tests/`、`.kiro/specs/shape-editing/verification-a.md`_ ／ _Depends: S2_ ／ _Requirements: 2.4, 3.1, 3.2, 3.3, 3.4, 3.8, 3.9_

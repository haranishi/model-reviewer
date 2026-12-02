# Implementation Plan（段階A の後半）

[tasks-a.md](tasks-a.md) の続き。進め方の約束と「共通4つ」は、そちらに書いたとおりである。

- [x] 3. まとめる・親子・名前・そろえる
- [x] 3.1 T1 名前を変える（[design-a-tree.md](design-a-tree.md) の「名前」）
  - 済み（2026-12-01）: 全 922 件（`tree.rs` 2、`multi.rs` 1、`undo.rs` 1、`gltf/tests/export.rs` 1 を追加）。入力を始めると今の名前を全部選ぶ。F2 の合図は egui の一時の記憶で一覧へ渡す。境界の外で直したもの: 手順書 `docs/guide/09-shortcuts.md` のキーの表（1行足し、100 行に収めるため見出しの下の空行を詰めた）、`toolrail.rs` のヘルプの行の一覧（1行足した）
  - `Command::Rename`、行の上の入力欄（ダブルクリックと F2。Enter で確定、Esc で戻す。空は受け付けない）、キーの表、ヘルプ
  - 追加する試験: 単体は `app/tests/tree.rs` に、入力の始め方・確定・取り消し・空の名前、`app/tests/undo.rs` に取り消しとやり直し、`gltf/tests/export.rs` に `renamed_node_round_trips`。自動操作は T3 の `group-1` に含める
  - 確かめる: 共通4つ、`cargo test -p model-reviewer --test tree --test undo`、`cargo test -p model-reviewer-gltf --test export`
  - _Boundary: `app/src/session/{tree,mod}.rs`（`tree.rs` は新規）、`app/src/ui/{tree,ids,help}.rs`、`app/src/{app,command}.rs`、`app/src/keymap/actions.rs`、`app/tests/`、`gltf/tests/export.rs`_ ／ _Depends: D1、S3_ ／ _Requirements: 4.5, 4.8_
- [x] 3.2 T2 付け替えの計算と、親を替えられないノード（同じ文書の「見た目を保つ」「断る条件」）
  - 済み（2026-12-01）: 全 928 件（`reparent.rs` 5、`detect.rs` 1）。関数は `into_parent`（付け替えとまとめる）・`out_of_group`（ばらす）・`group_place`（まとめ役の場所）・`is_fixed`。逆行列は倍精度で計算する（単精度だと、保つ桁が 1e-6 に届かない場合がある）。ばらせない条件（形を持つ・子が無い）もここで断る
  - `core::reparent`（新規。行き先と根の並びから、移した後の `local` と断る理由を返す純粋な関数）。`gltf` の読み込みが、スキンを持つノード・骨・アニメーションの対象を `Model.source.fixed_parents` に入れる
  - 追加する試験（単体）: `core/src/reparent.rs` の中に、同じ親なら `local` が1ビットも変わらないこと、ワールド行列が相対 1e-6 以内で保たれること、自分の子孫・分けられない行列・大きさ 0 の親・替えられないノードを断ること。`gltf/tests/detect.rs` に `fixed_parents_lists_skins_joints_and_animation_targets`（素材は、スキン・骨・アニメーションを持つ今ある `testdata::rich_glb`）
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core reparent`、`cargo test -p model-reviewer-gltf --test detect`
  - _Boundary: `core/src/{reparent,lib}.rs`、`gltf/src/build.rs`、`gltf/tests/detect.rs`_ ／ _Depends: C0、D1_ ／ _Requirements: 4.3, 4.4_
- [x] 3.3 T3 まとめる・ばらす・行のドラッグ（同じ文書の全部）
  - 済み（2026-12-01）: 全 946 件（`group.rs` 11、`tree.rs` 3、`export.rs` 1、`gltf/tests/export.rs` 2、`automation` 1）。実機で `group-1`・`group-2`・`edit-3`・`desk-1` が成功。設計へ足した点: 見出しの行を落とし先にした、ばらすのやり直しは出した子の全部を選ぶ、一覧の送りをその回のうちに詰める（[design-a-tree.md](design-a-tree.md)）。境界の外で直したもの: `core/src/history.rs`（やり直しの後の選択）、`core/src/reparent.rs`（断る文の語順）、`docs/guide/09-shortcuts.md` と `toolrail.rs`（キーの行）
  - `Command` の `Group`・`Ungroup`・`MoveInto`、キー（Cmd+G、Shift+Cmd+G）、行のドラッグと落とせる行の枠、断る理由の文、取り消しの後の選択。自動操作の `drag_widget` の `to`
  - 追加する試験: 単体は `app/tests/group.rs`（新規）に、まとめる → 取り消し → やり直し、ばらす、付け替え、断る条件の全部（断った後に文書が変わらない）、書きかけの注釈。`gltf/tests/export.rs` に `reparented_and_grouped_scene_reopens_within_1e_5` と `exporting_grouped_scene_twice_adds_nothing`。自動操作は `group-1.json`・`group-2.json`（新規）と `drag_widget_takes_a_target`
  - 確かめる: 共通4つ、`cargo test -p model-reviewer --test group`、`cargo test -p model-reviewer-gltf --test export`、実機で `group-1`・`group-2` と既存の `edit-3`・`desk-1`
  - _Boundary: `app/src/session/{tree,mod,edit}.rs`、`app/src/ui/{tree,ids,help}.rs`、`app/src/{app,command}.rs`、`app/src/keymap/actions.rs`、`app/src/automation*`、`app/e2e/`、`app/tests/`、`gltf/tests/export.rs`_ ／ _Depends: T1、T2_ ／ _Requirements: 2.3, 2.4, 4.1, 4.2, 4.3, 4.4, 4.8_
- [x] 3.4 T4 そろえる・床に置く（同じ文書の「そろえる」）
  - 済み（2026-12-01）: 全 959 件（`core/src/align.rs` 4、`app/tests/align.rs` 9。画面のボタンの試験も `align.rs` に入れた）。実機で `align-1` が成功（大きさの違う箱3つを、数値の欄で打った期待の位置と 1e-6 で照合）。設計へ足した点: 位置だけを変える、丸めの範囲の差は 0 にする、「床に置く」は「寸法」の見出しの行に重ねる（[design-a-tree.md](design-a-tree.md)）
  - `core::align`、`Command` の `Align`・`DropToFloor`、右のパネルの「そろえる」（9個のボタンと「床に置く」）
  - 追加する試験: 単体は `core/src/align.rs` の中に3つの場所 × 3つの軸と空の外形、`app/tests/align.rs`（新規）に1回分の履歴・基準が動かないこと・親子まじり。自動操作は `align-1.json`（新規）
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core align`、`cargo test -p model-reviewer --test align`、実機で `align-1`
  - _Boundary: `core/src/{align,lib}.rs`、`app/src/session/{align,mod}.rs`、`app/src/ui/{align,mod,ids}.rs`、`app/src/command.rs`、`app/e2e/`、`app/tests/`_ ／ _Depends: S3_ ／ _Requirements: 4.6, 4.7_

- [x] 4. STL で渡す・角度と円を測る
- [x] 4.1 X1 閉じた形の検査と、STL を書く処理（[design-a-stl.md](design-a-stl.md) の「書くもの」「同じバイト列」「検査」）
  - 済み（2026-12-01）: 全 974 件（`core/tests/solid.rs` 6、`stl/tests/write.rs` 8、`error.rs` 1）。GPU の 70 件と、自動操作 40 本（既存 35 本を含む）も通した。書く前の確かめ（`survey`）は、形状の外形の8つの角で座標の上限を見る。進み具合は 65,536 枚ごとに知らせ、偽が返ればやめる。試験名は目安から変えたものがある（`removing_one_triangle_leaves_three_open_edges`、`zero_area_triangles_are_left_out_and_counted` など）
  - `core::solid`（辺の向きの差、体積、作業領域の上限）と `stl::write`（換算、面の向き、鏡写し、面積 0 の除外、ヘッダ、数の書き戻し）。画面にはつながない
  - 追加する試験（単体）: `core/tests/solid.rs`（新規）と `stl/tests/write.rs`（新規）。[design-a-testing.md](design-a-testing.md) の「閉じた形」「STL を書く」の行の全部。試験名の目安: `shapes_are_closed_and_plane_is_open`、`split_by_material_is_closed_together`、`small_budget_gives_the_same_report`、`written_file_reopens_within_1e_6`、`twenty_mm_box_has_coordinate_twenty`、`mirrored_part_faces_outward`、`same_input_same_bytes`、`header_has_no_solid_prefix`
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core --test solid`、`cargo test -p model-reviewer-stl --test write`
  - _Boundary: `core/src/{solid,lib}.rs`、`core/tests/solid.rs`、`stl/src/{write,lib,error}.rs`、`stl/tests/write.rs`_ ／ _Depends: なし（C0 の後ならいつでも）_ ／ _Requirements: 2.9, 5.2, 5.4, 5.6, 5.8_
- [x] 4.2 X2 STL の書き出しをつなぐ（同じ文書の「仕事の流れ」「小窓と結果」）
  - 済み: 試験 `export_stl` 7 件と `export_stl_parses_options`、実機で `stlout-1`〜`3`・`stl-1`〜`3`・`new-1`・`guide-08-export` が成功。手順 `assert_state_value` を足した（[design-a-data.md](design-a-data.md)）。小窓の形式は開くたびに GLB へ戻す
  - 別スレッドの仕事（進み具合と「やめる」）、保存先の保護、小窓「書き出し」、結果の一覧、`Command`、自動操作の `export_stl`、状態の `export_copy`、性能値（時間とメモリの増え方）。作業の対象と未書き出しの印を変えない
  - 追加する試験: 単体は `app/tests/export_stl.rs`（新規）に、書いた後も作業の対象・`ModelRef`・未書き出しの印が同じこと、開いたファイルと保護しているファイルを断ること、三角形が無いと断ること、やめると何も残らないこと、選んだ部品だけ、非表示の数。`app/tests/export.rs` は今のまま通す（小窓を開く `Command` に替わる試験だけ、比べる項目を減らさずに直す）。自動操作は `stlout-1`〜`stlout-3`（新規）と `export_stl_parses_options`
  - 確かめる: 共通4つ、`cargo test -p model-reviewer --test export_stl --test export`、実機で `stlout-1`→`stlout-2`・`stlout-3` と既存の `stl-1`〜`stl-3`・`new-1`
  - _Boundary: `app/src/{exporter,command,app,metrics}.rs`、`app/src/session/{export_stl,export,mod}.rs`、`app/src/ui/{export_panel,dialogs,status,toolbar,ids,help}.rs`、`app/src/keymap/actions.rs`、`app/src/automation*`、`app/e2e/`、`app/tests/`、`docs/stl.md`_ ／ _Depends: X1、S3_ ／ _Requirements: 1.7, 2.1, 2.3, 2.4, 5.1, 5.2, 5.3, 5.5, 5.7, 5.9, 5.10_
- [x] 4.3 X3 状態の部品ごとの値と、作った回数（[design-a-data.md](design-a-data.md) の「状態の書き出し」、[design-a-lightness.md](design-a-lightness.md) の `lazy`）
  - 済み（2026-12-01）: 全 985 件（`automation` 3）。実機で `smoke`（5項目とも 0）・`flow-1`（検査 5、ほか 0）・`flow-2`・`stlout-1`・`multi-1`・`group-1`・`heavy-inspect`・`heavy-edit` が成功。部品10万個（`stress-nested.glb`）の状態の書き出しは1回 172〜188 ミリ秒・検査 1 回（X3 の前の値は測っていない）。`flow-1` の期待を設計で直した（書き出しを1つ含むため）。`gpu_view.rs` は触らず、既にある数を `report.json` へ出した
  - 状態の `nodes[i]` に三角形の数・外形・体積・閉じた形か・加工の一覧（空）。`report.json` の `lazy`（5項目）
  - 追加する試験: 単体は `app/src/automation/tests.rs` に `dump_state_has_part_geometry`（立方体の体積、平面は閉じていない）、`shared_draw_lists_are_inspected_once`、`lazy_counters_stay_zero_without_use`。自動操作は `smoke`・`flow-1` の `report.json` で5項目が 0
  - 確かめる: 共通4つ、`cargo test -p model-reviewer automation`、実機で `smoke`・`flow-1`→`flow-2`・`heavy-inspect`（状態を書く手順の時間が桁で変わらない）
  - _Boundary: `app/src/automation*`、`app/src/metrics.rs`、`app/src/gpu_view.rs`、`app/tests/`_ ／ _Depends: X2_ ／ _Requirements: 1.5, 2.5_
- [x] 4.4 Q1 角度と円の計測（[design-a-ui.md](design-a-ui.md) の「角度と円」）
  - 済み（2026-12-01）: 全 998 件（`core/src/measure.rs` 6、`measure.rs` 2、`measure_panel.rs` 3、`measure_view.rs` 2）。実機で `measure-2`（角度 90.00°、一直線の理由、直径 1 → 2）と既存の `measure-1`・`inspect-1`・`guide-03-measure`・`guide-04-section`・`view-1` が成功。画像で2本の線と弧、輪と中心の印、値の文字を確かめた。設計へ足した点は [design-a-ui.md](design-a-ui.md) の「実装で決めた点」。`measure-2` の一直線は、立方体の同じ辺に吸着した3点で作る（順は 角度 → 一直線 → 円 → 拡大）
  - `MeasureMode`、3点目、`angle_deg`・`circle_through`、種類のボタン、値と理由の文、3D ビューの線・弧・輪、状態の `measure.mode`・`angle_deg`・`circle`
  - 追加する試験: 単体は `core/src/measure.rs` の中に直角・正三角形・既知の円・一直線・同じ場所、`app/tests/{measure,measure_panel,measure_view}.rs` に種類の切り替え・4回目のクリック・部品を動かすと値が変わること・距離の計測が今と同じこと。自動操作は `measure-2.json`（新規）
  - 確かめる: 共通4つ、`cargo test -p model-reviewer-core measure`、`cargo test -p model-reviewer --test measure --test measure_panel --test measure_view`、実機で `measure-2` と既存の `measure-1`・`inspect-1`
  - _Boundary: `core/src/measure.rs`、`app/src/session/{measure,pick,mod}.rs`、`app/src/ui/{measure_panel,measure_view,viewport,status,ids}.rs`、`app/src/command.rs`、`app/src/automation/state.rs`、`app/e2e/`、`app/tests/`_ ／ _Depends: C0_ ／ _Requirements: 6.1, 6.2, 6.3, 6.4_

- [x] 5. 仕上げ
- [x] 5.1 F1 文書（[design-a-testing.md](design-a-testing.md) の「文書」）
  - 済み（2026-12-01）: 全 998 件（`guide.rs` 6）。実機で `guide-13-multi`・`guide-14-stl-out` が成功し、4枚の画像を開いて確かめた。計測の章は文だけを足した（`guide-03-measure.json` は既存の手順で、書き換えない）。`docs/verify.md` が 100 行を越えたので、画像の素材の節を `docs/verify-textures.md` へ分けた。**足した4枚の画像は縮小と256色への変換をしていない**（`ffmpeg` が使えなかった。2560×1600、1枚 0.7〜1.3 MB）
  - README（日本語と英語）の「できること」「制限」、手順書の章「まとめて選ぶ・まとめる」「STL で渡す」と計測の章、`docs/verify.md`・`docs/roadmap.md`。円の計測が「クリックした3点から計算した値」であることを書く。画像は自動操作で撮る
  - 追加する試験: `app/tests/guide.rs`（手順書の章と画像の対応）に足した章を入れる。手順は `guide-13-multi.json`・`guide-14-stl-out.json`（新規）
  - 確かめる: 共通4つ、`cargo test -p model-reviewer --test guide`、実機で足した `guide-*` を流し、画像を開いて確かめる
  - _Boundary: `README.md`、`README.ja.md`、`docs/`、`app/e2e/guide-*.json`、`app/tests/guide.rs`_ ／ _Depends: T4、X2、Q1_ ／ _Requirements: 2.10, 2.11, 6.5_
- [x] 5.2 F2 検証と、軽さの判定（[design-a-lightness.md](design-a-lightness.md) の「段階A で足す測定」）
  - 済み（2026-12-01）。**公開の判定は依頼者へ戻した**（理由は次の行）。手順 `select_parts` と `heavy-multi`・`heavy-stl` を足し、自動操作 48 本（既存 35 本を含む）と `--include-ignored` の全試験が成功。検証で見つけた2点を直した: 1,000 個の移動の確定（301 → 1.6 ミリ秒。全体の境界を1回分に1回だけ作り直す）、部品10万個の状態の書き出し（141〜185 → 24〜27 ミリ秒。部品の一覧を木を作らずに流す）。記録は [verification-a.md](verification-a.md) と、その3つの分冊
  - 判定の結果: 時間の比（L の起動・初回表示・1コマ・編集）は交互に測って全項目が 1.10 倍の中。足した測定も上限の中（1,000 個のドラッグ 14.2／13.7 ミリ秒、転送 0 バイト、編集 22 ミリ秒以下）。**定まらなかったもの**: 使用メモリ（同じ実行ファイルでも約 121 MiB 離れた二つの山に分かれ、同じ山どうしでは 1.00〜1.04 倍）、部品10万個の回転中の1コマの「16.7 ミリ秒未満」（夜の組では 0.1.0 も 25.7 ミリ秒で越えた）。**未確認**: L6（配布物）、L12（重いモデル）、スライサー。道具は `compare.py` ではなく `measure compare`（Rust）
  - 実機で、既存の 35 本と足した手順を全部流す。GPU の試験を `--include-ignored` で通す。`heavy-multi.json`・`heavy-stl.json`（新規）を足して測る
  - 同じ機械で同じ日に、`v0.1.0` と段階A を5回ずつ測り、`compare.py` で L1〜L5・L7〜L9 を判定する。L6 は M2 の判定、L12 と「1,000 個のドラッグ」は足した手順の値で判定する。**1つでも上限を越えたら、公開せず、値と選択肢を依頼者へ戻す**
  - STL を、見本・机の一式・部品10万個・重いモデルで書いて開き直し、三角形の数と外形を照らす。スライサーを1つ選んで開き、版を記録する
  - `verification-a.md` に、危険①の表、足した手順の結果、測った値、未確認（Windows と Linux の実機、実キー、3D プリンタでの出力）を書く。`docs/measurements.md` を直す。`spec.json` の `phase` を進める
  - 確かめる: 共通4つ、`cargo test --workspace --locked -- --include-ignored`、`python3 scripts/measure/compare.py <0.1.0 の結果> <段階A の結果>`（終了コード 0）
  - _Boundary: `app/e2e/heavy-*.json`、`.kiro/specs/shape-editing/{verification-a.md,spec.json}`、`docs/measurements.md`_ ／ _Depends: 全部_ ／ _Requirements: 1.2, 1.3, 1.8, 2.6, 2.7, 2.12_

## 壊れやすい所（先に読む。詳しくは [design-a-decisions.md](design-a-decisions.md) の「落とし穴」）
1. **1個の道**（S1・S2・R1）。根が1つなら、今の `Edit`・今の関数・今の定数を通す。`heavy-edit` の値と、1個のときの絵が変わったら、そこで止める。
2. **番号のずれ**（D1・S1・T3）。構造を変えた後に、古い番号で選択・下書き・変形の対象を読まない。
3. **印の付け直し**（R1・S1）。インスタンスを作り直した後に印が消えると、選択の一部だけが動かない。
4. **断るときに文書を変えない**（D1・T3・X2）。確かめを全部済ませてから書き換える。
5. **単位と向き**（X1・X2）。式は読み込みと同じ関数を使い、値の試験（20 mm の箱）で向きを止める。
6. **既存の手順の互換**（S3・X2）。入力欄の中の Cmd+A、Shift と矢印、Cmd+E の後の流れを、手順を変えずに通す。

# 検証の記録: 「選択は1つ」を前提にした箇所（危険①）

[設計の一覧](design-a-selection.md) の行を、1個・複数・親子まじりの3通りで確かめた結果。欄の名前は試験の関数名か自動操作の手順で、`multi::` は `crates/app/tests/multi.rs`、`tree::` は `tests/tree.rs`、`select::` は `tests/select.rs`、`texture::` は `tests/texture.rs`、`gpu::` は `crates/render/tests/gpu.rs`、`plan::` は `crates/render/tests/plan.rs` を指す。2026-12-01 に、macOS（Apple Silicon）で全部を実行して通した。「既存」は、0.1.0 からある試験が値を変えずに通ったことを指す。

## アプリ

| 場所 | 1個 | 複数 | 親子まじり |
|---|---|---|---|
| 選択の持ち場（`session/mod.rs`） | `multi::toggle_adds_removes_and_moves_the_primary` | 同左 | `multi::rows_and_select_all`（根は親だけ） |
| 開く・復元で選択を消す | 既存（`open`・`persist`） | `multi::notes_and_new_documents_reset_the_selection_through_the_one_writer` | 同左（集合ごと空にするので、選び方によらない） |
| 変形を中断する操作の表 | 既存（`edit`・`undo`） | `multi::notes_and_new_documents_…`（選択を足すと変形をやめる） | 同左 |
| 1個を選ぶ・足す・範囲・全部（`parts.rs`） | `multi::selecting_the_primary_again_collapses_a_multiple_selection` | `multi::toggle_…`、`multi::rows_and_select_all` | `multi::rows_and_select_all` |
| 選択を非表示 | `multi::hide_and_color_apply_to_every_root` | 同左 | 同左（隠すのは親だけ） |
| クリックで選ぶ（`pick.rs`） | 既存（`select`） | `multi::shift_click_in_the_view_adds_and_a_miss_keeps_the_selection`、`multi-1` | クリックは1個ずつ足すので、親子まじりに固有の道は無い（集合の側は上の行） |
| 変形中の対象 | 既存（`undo`・`edit`） | `multi::handles_drag_every_root_and_only_uniform_scale_is_offered` | `multi::arrows_move_every_root_once`（子は親の動きの1回だけ） |
| ハンドルの中心と軸 | 既存（`gizmo_view`） | `multi::handles_drag_…`（中心は選択全体の外形） | `multi::arrows_move_every_root_once` |
| 変形を始める・数値の欄の見た目 | 既存（`inspector`） | `multi::several_parts_show_a_count_instead_of_number_fields` | `multi::number_fields_are_for_a_single_part` と同じ道（数で分ける） |
| 変形の確定 | `multi::arrows_move_every_root_once`（履歴 224 バイト） | 同左、`multi-1` | 同左、`multi-2` |
| 数値の確定 | 既存（`edit`・`dims`） | `multi::number_fields_are_for_a_single_part` | 同左（2個以上なら欄が無い） |
| 適用の後の番号の付け替えと選び直し | 既存（`undo`・`tree`） | `multi::selection_follows_the_same_parts_through_a_structure_change`、`multi::removed_parts_drop_out_of_the_selection` | `multi::duplicate_copies_every_root_once`（取り消しで親と子の選択に戻る） |
| 選択中の注釈が別の部品なら外す | 既存（`notes`） | `multi::notes_and_new_documents_…`（複数を選ぶと注釈の選択が外れる） | 同左 |
| 複製・削除 | `multi::duplicate_copies_every_root_once`、`multi::delete_removes_every_root_once` | 同左、`multi-2` | 同左、`multi-2`（写しは1つ、削除は1回） |
| キーの変形と矢印（`keymove.rs`） | `multi::key_entry_moves_every_root_and_refuses_axis_scale`、既存（`keymove`） | 同左、`multi::arrows_move_every_root_once` | 同左 |
| 色の表示の控えと、色の変更 | `multi::hide_and_color_apply_to_every_root`、既存（`color`） | 同左、`multi-2` | 同左 |
| 画像の欄の集計、貼る・外す・大きさ | 既存（`texture`） | `texture::paste_size_and_remove_apply_to_every_selected_root` | 同左（車輪・腕・腕の先を選ぶ） |
| 寸法と外形（`dims.rs`） | 既存（`dims`） | `multi::extent_and_fit_cover_the_whole_selection` | 外形は根の部分木の和なので、複数と同じ道 |
| 選択を表示（`camera.rs`） | 既存（`camera`） | `multi::extent_and_fit_cover_the_whole_selection` | 同左（根の和） |
| 注釈の登録・選択で部品を選ぶ | 既存（`notes`・`select`） | `multi::notes_and_new_documents_…`（1個に戻る） | 同左 |
| 描画へ渡す範囲（`gpu_view.rs`） | `gpu_view::tests::frame_selection_is_one_range_for_a_single_part` | 同左（広い範囲と残り） | 同左（子は親の範囲に入る） |
| キーが効く条件（`app.rs`） | 既存（`keys_flow`・`keymove`） | `multi::command_a_selects_everything_except_while_typing`、`multi-2`（Cmd+D・Delete） | `multi-2` |
| 行の強調・送り・クリック（`ui/tree.rs`） | 既存（`tree`） | `tree::command_click_adds_and_removes_a_row`、`tree::shift_click_selects_the_visible_rows_in_between` | `tree::shift_click_…`（畳んだ行の子孫は数えない） |
| 「変形」の欄（`ui/mod.rs`） | 既存（`inspector`） | `multi::several_parts_show_a_count_instead_of_number_fields` | 同左 |
| 状態欄の名前 | 既存（`layout`） | `multi::several_parts_show_…`（幅 960 で重ならない） | 同左 |
| 「選択を表示」が押せるか | 既存（`toolbar` の条件は変えていない） | 条件は「基準がある」のままで、`multi::extent_and_fit_…` が通る | 同左 |
| 計測の点と注釈の印を一緒に動かす | 既存（`measure_view`） | `multi::handles_drag_…`（`transform_moves`） | **未確認**（根が1つで親子を両方選んだときの印の動きは、試験を置いていない。根の範囲で判定するので 1個と同じ道を通る） |
| ドラッグとクリックの振り分け | 既存（`select::screen_click_selects_and_a_drag_does_not`） | `select::shift_click_adds_and_shift_drag_pans_without_selecting` | クリックの判定は選び方によらない |
| 注釈の印を押すと部品を選ぶ | 既存（`select::marker_click_selects_the_note_…`） | `multi::notes_and_new_documents_…`（`SelectAnnotation` で1個に戻る） | 同左 |
| 状態の `selection`・`selected`・色・画像 | `automation::tests::dump_state_has_selected` | 同左、`multi-1`・`multi-2` の状態 | `multi-2` の状態 |

## 描画と履歴

| 場所 | 1個 | 複数 | 親子まじり |
|---|---|---|---|
| 範囲の並びと基準の範囲（`plan.rs`） | `plan::the_widest_range_goes_to_the_uniform_and_the_rest_get_flags` | 同左 | 範囲は根の部分木なので、複数と同じ |
| 定数と輪郭（`lib.rs`） | `uniform_tests::single_selection_uniform_bytes_do_not_change`、`gpu::single_selection_image_is_unchanged` | `gpu::two_parts_get_outlines_and_the_primary_is_thicker` | 同左（描画は範囲だけを見る） |
| 輪郭に描く範囲の控え・印 | 既存（`gpu`） | `plan::flags_mark_the_instances_of_the_picked_parts`、`gpu::flags_survive_instance_rebuild` | 同左 |
| 強調と差分のシェーダー | 既存（`display`） | `gpu::picked_parts_move_with_the_drag` | 同左 |
| 輪郭の2段階 | `gpu::single_selection_image_is_unchanged` | `gpu::two_parts_get_outlines_and_the_primary_is_thicker` | 基準が親の子のときの見え方は**未確認**（範囲は渡る。`gpu_view` の試験で値だけ確かめた） |
| 取り消しの後に選ぶ並び（`history.rs`） | `history::with_selection_keeps_single_steps_as_they_were` | `history::applied_carries_the_selection_through_undo_and_redo` | `multi::duplicate_copies_every_root_once` |

## 実機で見たこと
- `multi-1` の画像で、2個の選択のうち基準（台）の輪郭が太く、右のパネルと状態欄に「2 個を選択」が出て、一覧の基準の行に「●」が付くことを確かめた。移動のハンドルを動かすと、2個が一緒に動いた。
- 基準でない選択の細い輪郭は、縮小した画像では見分けにくい。太さの差は `gpu::two_parts_get_outlines_and_the_primary_is_thicker` の画像（320×200）で確かめた。
- 一覧は見えている行しか描かないので、自動操作で行を押すときは、見えている行（番号の小さい行）を使った。

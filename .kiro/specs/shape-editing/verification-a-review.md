# 段階A の点検で出た指摘の対応（2026-12-02〜）

[検証の記録](verification-a.md)の一部です。読み取り専用の点検で出た指摘 29 件を、重い順に確かめて直した結果です。番号は点検の指摘の番号です。「確かめ」は、直す前に失敗することを見た試験か、試験にできない理由です。2回目の点検の指摘は[2回目の対応の記録](verification-a-review-2.md)にあります。

| 番号 | 結果 | 確かめ | 直した内容・直さなかった理由 |
|---|---|---|---|
| 1 | 直した | `working_glb_and_reviews_are_refused`（直す前は STL が作業中の GLB を置き換えた） | STL は、作業の対象（書き出した GLB）と、読み込んだ・保存したレビューを保存先にしない。GLB の書き出しも、レビューを保存先にしない |
| 2 | 直した | `state_dump_protects_inputs_and_replaces_whole_files` | 状態と画像の書き出しは、開いたファイル・作業中のファイル・内容が同じ写しを断る。状態と `report.json` は、同じフォルダの一時ファイルに書き終えてから名前を替える（装置への書き切りは待たない） |
| 25 | 直した。値は 2026-12-02 に測り直した | `ready_signal_needs_the_whole_state_file` | 測定の道具は、合図のファイルが最後の閉じ括弧まで書かれた時に時計を止める。そのあと、開く場合の合図をレビューの保存に替えて起動を測り直した（状態の書き出しは段階A だけ形の検査を含むため。[軽さの記録](verification-a-lightness.md)） |
| 12 | 直した | `select_all_with_nothing_visible_clears_the_selection` | 見える部品が無いときの「全部を選ぶ」は、選択を空にする |
| 19 | 直した | `duplicate_copies_every_root_once`（やり直しの後の選択） | 根が2つ以上の複製は、やり直しの後も写しの全部を選ぶ |
| 13 | 直した | `rotated_parts_meet_the_floor_and_the_base_at_their_vertices`（直す前は下の端が 0.119 浮いた） | そろえる・床に置くの外形を、回した箱でなく頂点から求める（`Document::subtree_exact_bounds`） |
| 20 | 直した | `escape_cancels_a_row_drag_and_keeps_the_selection`、`the_gap_between_rows_belongs_to_a_row_and_dropping_inside_itself_gives_the_reason` | 運ぶものを掴んだときに決め、Esc と選択の変化でやめる。行のすき間は近い行に入れる。自分の中へ落とすと理由を出す |
| 3 | 直した | `files_that_appear_or_change_after_the_choice_are_kept`、`cancelling_during_the_last_check_keeps_the_destination`、GLB は `a_file_that_appears_after_the_choice_is_kept` | 選んだときに無かった保存先は、在るファイルを置き換えない方法で確定する。在った保存先は、選んだときの版のままなら置き換える。最後の確かめの後にも「やめる」を聞く |
| 5 | 直した（断る） | `fixed_parents_refuse_but_their_descendants_move`（直す前は、動く部品の子を最上位へ出せた）、`parts_driven_by_bones_or_animation_keep_their_parent` | 付け替えの前後で、一番近い「骨・アニメーションの対象の祖先」が違う操作を断る。設計の前提（子孫は動きも保たれる）を直した |
| 7 | 直した（断る） | `branches_shared_with_another_scene_keep_their_structure`、`structure_changes_under_a_node_another_scene_uses_are_refused`、`reachable_follows_children_from_the_scene_roots` | ほかのシーンからも届くノードを読み込みで覚え、その子の並びを変える操作（足す・消す・移す・まとめる）を編集の時点で断る。書き出しの組み立ても断り、照合は各シーンから届く部品を比べる |
| 8 | 直した（断る） | `nodes_that_carry_data_are_not_ungrouped`、`payload_nodes_lists_nodes_that_carry_data` | カメラ・メッシュ（線や点だけでも）・スキン・拡張・`extras` を持つノードを読み込みで覚え、「ばらす」を断る |
| 14 | 直した（部品をまたぐ照合はしない） | `inspection_follows_the_written_coordinates`（直す途中の版は、つぶした箱を閉じた形と答えた）、`faces_laid_on_each_other_and_crowded_edges_are_not_closed`、`closed_is_judged_on_what_was_written_and_says_it_is_per_part` | STL の検査を、書く座標（丸めた後）で、書く面だけを使って部品ごとに行う。辺は「向きの違う2枚の面にちょうど1回ずつ」のときだけ合っているとし、重なった面と、厚みの無い形（表と裏を貼り合わせた板）も閉じていない扱いにする。結果の文を「部品ごとに調べて、どれも閉じた形です」に変えた |
| 15 | 直した | `many_copies_of_one_triangle_stay_within_the_budget`、`inspection_stops_when_told_to`、`the_shape_check_shows_progress_and_can_be_cancelled` | 控えは上限を超えて確保しない（同じ鍵は2件まで。入りきらない組は分け直す）。形状が入りきるときは走査が1回で済む。検査の途中でも 65,536 枚ごとに「やめる」を聞き、進み具合を「STL の形を調べています N%」と出す |
| 16 | 5つのうち3つを直した。2つは直していない | `setting_one_part_only_looks_at_its_own_branch`（直す前は 73 秒、直した後は 0.01 秒）、`many_selected_ranges_cover_the_same_instances_as_one_by_one`。画像の貼り付けは、結果が同じで時間だけが変わるので試験を足していない | 直した: 表示の切り替えは、その部品の枝だけを計算し直す。画像の貼り付けは、根の寸法を表から引く。選択の輪郭は、選んだ部品のインスタンスをまとめて引く。`batch_rebuilds` は作り直しの回数を数える。直していない: まとめ役を大量にばらすときの作り直し（まとめ役ごとに1回のまま）と、注釈の付いた部品の大量の削除・復元（下の「直していないもの」） |
| 4 | 直した | `quit_and_the_end_of_a_script_wait_for_a_running_export`（直す前は、書き出しの途中で成功の報告を書いて終わった） | 自動操作の `quit` と手順の終わりは、動いている書き出しが終わるのを待つ。待った書き出しが失敗したら、手順も失敗にする |
| 9 | 直した（断る） | `moves_that_cannot_hold_the_place_are_refused`（断る種類を新しく足したので、直す前の版では組み立てられない） | 付け替えと「ばらす」で、移した後の `local` から倍精度で `world` を作り直し、元から相対 1e-5 を超えてずれる移動を断る |
| 10 | 直した（断る） | `a_change_that_breaks_a_descendant_is_refused_whole`、`scaling_a_parent_is_refused_when_a_child_would_overflow`（直す前の `set_local` は、入れる行列だけを見ていた。直す前の失敗は走らせていない） | 位置・回転・大きさの確定とそろえるで、子孫の `world` と外形まで先に計算し、1つでも有限でなければ何も変えずに断る。文書の `set_local` も同じ計算を先に済ませる |
| 11 | 直した（断る） | `limits_drop_the_oldest_steps_and_the_rest_still_undo`、`oversized_recolor_is_refused_without_changes`、アプリは `color_marks_document_unexported`（色と削除）。どれも前の決まり（実行して履歴を空にする）を確かめていた試験を書き換えた | 1回分が記録の上限を超える操作は、反映した分を戻して行わず、理由を状態欄に出す（削除の「削除しました」で上書きされない）。取り消しの後にも上限を掛け、取り消しの列を空にしても収まらなければ、やり直しの列を遠い順に捨てる。取り消しで1回分が大きくなる手順を作れなかったので、取り消し側の試験は足していない |
| 18 | 直した | `paste_reaches_uv_parts_whose_size_is_zero`（直す前は、大きさ 0 の部品だけ元の画像のままで「画像を貼りました」と出た） | 頂点の UV で貼る描画は、部品の大きさが 0 でも貼る。箱形で貼る描画を持つ大きさ 0 の部品が選択に混ざるときは、貼る前に「大きさが 0 の部品が入っているため、貼れません。その部品を選択から外してください」と断る |
| 6 | 注意を足した。骨の張り直しはしない | `duplicates_copy_the_template_json_and_share_its_mesh`（直す前は、親ごと複製したスキン付きの部品に注意が出ないことを確かめていた） | スキンの付いた部品の写しを書き出すと、動かしたかどうかに関係なく、結果の一覧に「写しは元の骨で変形し、複製した骨にはつながりません」と出す。骨の参照は張り直さない（限界として `docs/glb.md` に書いた） |
| 17 | 行列式を直した。殻の入れ子は直していない | `tiny_mirrored_part_faces_outward`（直す前は、倍率 1e-16 の鏡写しの箱の面が内を向いた） | STL の面の向きと、状態の体積の倍率を、倍精度の行列式で決める |
| 28 | 2点を直した。計画からの照合は入れていない | `compare_needs_metrics_and_skipped_items_lose_old_values`（直す前の失敗は走らせていない。前の `compare` は項目が無いと何も出さずに成功を返した） | `measure compare` は、比べる項目が1つも無いと失敗にする。`measure plan` は、素材が無くて飛ばした項目を結果のファイルから外す（前回の値を今回の値として残さない） |
| 29 | 直した | `negative_or_broken_wait_is_an_argument_error` | `--settle-secs` の負の数・有限でない数を、引数の誤り（終了コード 2）にする |
| 23 | 直した | `a_right_angle_between_a_short_and_a_long_arm_is_measured`（直す前は「同じ場所」と答えた） | 角度と円で、「同じ場所」は座標の大きさに対する単精度の刻み（4 倍まで）で、「一直線」は向きをそろえた2辺の角の正弦（1e-6 以下）で決める。辺の長さの比は使わない |
| 24 | 直した | `limits_follow_the_real_vertices_and_the_reader`（直す前は、頂点が収まる三角形を箱の角で断った） | STL の座標の確かめは、箱の角が上限を越えた形状だけ本当の頂点で確かめる。三角形の数の上限を読み込みと同じ 1,431,655,765 枚にした（書く前は、面積の無い三角形も含めた元の数で断る） |
| 21 | 直した（字下げを打ち切る） | `deep_rows_keep_room_for_the_name`（字下げの計算だけの試験。深い枝を画面で見る手順は無く、画像では確かめていない） | 一覧の字下げを、開閉の印と名前の幅（96 ポイント）が残る所で打ち切る。打ち切った先の行は同じ字下げに並ぶ |
| 22 | 直した | `a_part_that_already_meets_the_base_gets_exactly_zero`（直す前は、X = 1,000,000 の 1 m の差を動かさなかった）、`a_very_small_parent_is_not_taken_for_zero_size`（直す前は「大きさ 0」と断った）。そろえるの親の逆行列（1e-7 倍の親）は、試験を足していない | 「そろっている」の幅を、単精度の刻みの 4 倍にした。そろえると付け替えの逆行列は倍精度で求め、行列式が 0 のときだけ大きさ 0 とする（位置を保てない付け替えは 9 の確かめが断る） |
| 26 | 直した（値の試験は無い） | メモリの値は実行のたびに変わるので、試験にしていない。検査の途中で採ることは `the_shape_check_shows_progress_and_can_be_cancelled` が通る道で確かめた | STL の書き出しのメモリは、部品の表を作る前を起点にし、検査の途中（65,536 枚ごと）と、検査の控えを放す前にも採って、最大値を残す |
| 27 | 直した | `asserting_one_value_outside_the_parts_does_not_inspect_shapes` | `assert_state_value` は、部品の一覧（`/nodes`）を見ない照合では一覧を作らず、形状も調べない |

## 全体の確かめ（2026-12-02、最後のコミットの後）

- `cargo fmt --all --check`、`cargo clippy --all-targets --workspace --locked -- -D warnings`、`cargo build --release --locked` は通った。
- `cargo test --workspace --locked`: 試験の組 91、成功 1,037、失敗 0、ignored 70。`-- --include-ignored`: 成功 1,107、失敗 0。
- 自動操作の手順: 48 本（`measure-empty`・`measure-new`・`measure-open`・`measure-orbit` を除く全部）を release の版で流し、失敗 0 本。足した手順は無い。画像は `stl-out-result.png`（新しい文）と `group-1-grouped.png`（一覧の字下げ）を開いて見た。

## 直していないもの

- 28 のうち「比べる対象を測定計画から決め、回数がそろった項目だけを合格にする」: `compare` は今も、2つの結果のファイルにある名前を比べる。基準にある項目が比べる版に無ければ不合格になるが、両方に無い項目は気づけない。計画のファイルを `compare` に渡す形にすると呼び出し方が変わるので、入れていない。

- 17 のうち「殻の入れ子」: 状態の `volume` は、三角形の符号付き体積の合計である。殻が別の殻の中にあるとき（向きが同じなら）体積を二重に数える。どの殻がどの殻の中にあるかの判定は入れていない。

- 16 のうち「まとめ役を大量にばらす」: まとめ役ごとに「子を出す → 空のまとめ役を消す」を並べるので、文書の表をまとめ役の数だけ作り直す。1回で済ませるには、行き先がいくつもある付け替えを1つの編集として足す必要があり（取り消し・表示・注釈・選択の引き直しを含む）、今回の範囲では入れていない。回数は `batch_rebuilds` に出る。
- 16 のうち「注釈の付いた部品の大量の削除・復元」: 注釈ごとに並びを探す作りのまま。注釈の数の2乗に比例するが、部品の数には比例しない。注釈が数千件を超える使い方が出たら直す。

## 分かれ道で決めたこと（後で変えられる）

- 1: GLB の書き出しは、今までどおり作業の対象（自分で書き出した GLB）へ書き直せる。レビューのファイルだけを新しく断る。
- 3: GLB の書き出しにも同じ確定を入れた。レビューの保存は今までどおり（小さなファイルで、書く時間が短い）。ハードリンクを作れない保存先では、確かめと付け替えの間にわずかな隙が残る。
- 5: 骨を含む枝を、動く祖先の無い所どうしで移すのは通す。1つのスキンの骨が別々の根に分かれないか（glTF の「共通の根」）は調べていない。
- 7: 断るのは構造の変更だけ。共有するノードの位置・名前・色の変更は通し、ほかのシーンにも現れる（ノードを共有するファイルの作りのため）。枝を編集用に複製する方法は採らなかった（元の番号を変えない決まりと、拡張が指す番号を直せないため）。
- 20: 掴んだ行そのものへ戻して離したときは、理由を出さない（やめる操作として扱う）。
- 14: 同じ形状でも部品ごとに調べるので、検査の時間は書く三角形の数に比例する（前は形状の種類の数に比例した）。部品10万個・三角形 2,000 万枚の見本（`heavy-stl`、1回）では、検査が 8.0 ミリ秒から 2,027 ミリ秒に増え、書き込みと合わせて 2.59 秒になった。L12 の仮の上限（2 秒）を超えるので、上限を見直すか、同じ形状・同じ置き方の部品の検査をまとめるかを、頼んだ人が決める。「すき間のある辺」の数え方は、向きの数の差の合計から、合っていない辺の本数に変えた（穴1つ・板1枚では同じ値になる）。向きが逆の殻と正しい殻を1つの部品に入れて体積が打ち消し合う形も、厚みが無い扱いになる。
- 14: 手順書の画像 `stl-out-result.png` は、前の文「閉じた形です」のままである（画像は進行役が撮り直す）。
- 11: 断るのは全部の編集（色の変更も含む）。0.1.0 は、大きすぎる色の変更を実行して履歴を空にしていたので、ここは動きが変わる。上限は 64 MiB のままなので、普通の大きさでは起きない。依頼者は 2026-12-02 に、この動きを採ると決めた（[設計の決定](design-a-decisions.md)）。
- 9: ずれの許す幅は相対 1e-5（単精度の丸めの約100倍）。これより厳しくすると、普通の付け替えも断ることがある。
- 2: 自動操作の画像（`screenshot`）にも同じ確かめを入れた。画像は一時ファイルを経由しない（保存の関数が拡張子で形式を決めるため）。

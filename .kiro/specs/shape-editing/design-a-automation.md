# 自動操作（`--script`）に足すもの

[データの持ち方](design-a-data.md) の続き（100 行を越えたので分けた）。既存の手順の意味は変えない。

| 足すもの | 中身 | 互換 |
|---|---|---|
| `click_widget` の `modifiers` | 行の Shift・Cmd とクリック | 省略すると今と同じ |
| `drag_widget` の `to` | 別の部品の中心まで運ぶ（行から行へ） | `delta` だけなら今と同じ。両方は書けない |
| `export_stl` | `path`・`unit`・`up`・`selected_only` | 新しい手順。断られても待ちを止めず、理由を状態の `export_copy_error` に入れる（断られることを手順で確かめるため） |
| `assert_state_value` | `pointer`・`equals`・`tolerance` | 新しい手順。状態の1か所を値と比べる（三角形の数などを手順の中で照らす手段が無かった） |
| `select_parts` | `first`・`count`・`step` | 新しい手順（F2 で足した）。部品を番号で選ぶ。一覧は見えている行だけを部品として登録するので、部品10万個のうちの散らばった 1,000 個を、行のクリックでは選べなかった。範囲の外は誤りにする |
- `assert_state_equals` は `export_copy`・`export_copy_error` を比べない。STL を書いても作業の状態が同じことを、前後の状態の照合で示すためである。
- ほかの操作は、今の手順（`key`・`click_widget`・`click_view`・`type_text`）で届く。Cmd+A・Cmd+G・F2・そろえるのボタン・計測の種類は、キーか名前つきの部品にする。
- 既存の手順と、既存の状態の項目は、1つも意味を変えない。既存の 35 本の手順は、書き換えずに通す。

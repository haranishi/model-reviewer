# データの持ち方・状態の書き出し・自動操作との互換

[入口](design-a.md) の続き。型は約束として書く。項目の並びや補助の関数は実装で決めてよい。

## 選択（`core::selection`。新規。画面にも GPU にも依存しない）
```rust
pub struct SelectionSet { order: Vec<NodeId> }           // 選んだ順。最後が基準の部品。重複なし
impl SelectionSet {
    pub fn primary(&self) -> Option<NodeId>;              // 基準の部品
    pub fn contains(&self, id: NodeId) -> bool;           // 行の強調に使う。選択の数の対数の手間
    pub fn set_single(&mut self, id: Option<NodeId>);     // 今の「選ぶ」
    pub fn toggle(&mut self, id: NodeId);                 // 足す（基準になる）か、外す（基準は1つ前へ）
    pub fn set_many(&mut self, ids: Vec<NodeId>, primary: NodeId);   // 範囲と「全部」
    pub fn roots(&self, scene: &impl SceneRead) -> Vec<NodeId>;      // 祖先が選ばれていない部品。番号順
    pub fn ranges(&self, scene: &impl SceneRead) -> Vec<Range<u32>>; // 根の部分木の範囲。昇順で、隣り合えばつなぐ
    pub fn keys(&self, doc: &Document) -> Vec<NodeKey>;   // 構造を変える前に控える
    pub fn from_keys(doc: &Document, keys: &[NodeKey]) -> Self;      // 無くなった鍵は落とす
}
```
- `Session` は `picked: SelectionSet` と、今の `selection: Option<NodeId>`（基準）を持つ。`selection` は試験が 93 箇所で読むので、名前と意味を変えない。
- 根と範囲は、選択か部品の表が変わったときに1回だけ作り、`Session` が控える。描画には `Arc` で渡し、フレームごとに確保しない。
- 選択を番号で持つのは、読む側（描画・一覧・当たり判定）が番号で動くからである。番号がずれる操作の前後だけ、鍵に直して引き直す。

## 履歴（`core::history`）
```rust
Edit::RemoveMany { cuts: Vec<Cut> }      // 2個以上の部分木の削除を1回の作り直しで
Edit::InsertMany { cuts: Vec<Cut> }      // 2個以上の部分木の挿入（複製）
Edit::MoveNodes  { to: Place, moved: Vec<Moved> }   // 親の付け替え。まとめる・ばらすも同じ
Edit::Rename     { key: NodeKey, before: Arc<str>, after: Arc<str> }
pub struct Cut   { pub at: u32, pub parent: Option<NodeKey>, pub piece: Subtree }   // at は、部分木が入っている側の文書での根の番号
pub struct Moved { pub key: NodeKey, pub from_at: u32, pub from_parent: Option<NodeKey>,
                   pub before: Affine3A, pub after: Affine3A }                      // from_at は移す前の番号
impl Step { pub fn with_selection(self, keys: Vec<NodeKey>) -> Self; }              // 取り消しの後に選ぶ並び。基準は今の `select`
```
- 並びは「操作の前に選んでいた部品」（選んだ順。最後が基準）。2個以上を選んでいる間の操作には、`session::edit::execute` が自動で付ける（根が1つでも、親と子を両方選んでいれば付く。1個のときは付けない）。取り消しでは、この並びを選び直す。やり直しでは、操作が選び直した部品（`select` が並びに無い鍵＝写しやまとめ役）があればそれを1個、無ければ同じ並びを選ぶ。
- 実装での変更（2026-12-01）: `Step.select` は公開の項目をやめ、`select()` と `selection()` で読む。並びを別の項目で足すと `Step` が 80 バイトから増え、選択が1個の操作の履歴の大きさ（変形1回 224 バイト）が変わるためである。1個までは鍵をそのまま、複数のときだけ並びを別に確保する。
- **1個のときは今の `Edit` を使う。** `Remove`・`Insert`・`SetLocal`・`SetColors`・`SetLooks`・`SetVisible` の意味と大きさは変えない（L8 と、履歴のバイト数の記録が変わらない）。
- 複数の変形・色・画像・非表示は、今の `Edit` を根の数だけ並べる。新しい種類は要らない。
- 戻す場所を「移す前の番号」で持つのは、`Place`（親と次の兄弟の鍵）だと、次の兄弟も一緒に動いた場合に順に解くしかなく、1回の作り直しにできないからである。履歴は1列なので、取り消すときの文書は進んだ直後と同じ形である（`SetColors` と同じ頼り方）。
- `MoveNodes` は部分木を写さない。1件が約 130 バイトで、子孫の数によらない。適用済みの `InsertMany` と取り消し済みの `RemoveMany` は、今の `Insert`・`Remove` と同じく根の1件だけを残す。
- 版の進め方: 4種とも文書の版を進める。レビューの版を進めるのは `RemoveMany` と `InsertMany`（表示の設定と注釈が一緒に動く）だけである。
- `Applied` には `selection: Vec<NodeKey>` を足す。`remaps` は今の2種のままにし、まとめた変更では空にして `structure` を立てる。`Session` は `structure` を見て、鍵から選択と下書きを引き直す。

## 文書（`core::doc` と、子モジュール `doc/batch.rs`）
```rust
impl Document {
    pub fn set_name(&mut self, key: NodeKey, name: Arc<str>) -> Result<Arc<str>, DocError>;   // 前の名前を返す
    pub fn empty_piece(&mut self, name: &str, place: Place) -> Result<(Place, Subtree), DocError>;  // 形状を持たない部品1個
    pub fn remove_subtrees(&mut self, roots: &[NodeKey]) -> Result<Batch<Vec<Cut>>, DocError>;
    pub fn insert_subtrees(&mut self, cuts: Vec<Cut>) -> Result<Batch<()>, (DocError, Vec<Cut>)>;
    pub fn move_subtrees(&mut self, to: Place, moved: &[Moved], forward: bool) -> Result<Batch<()>, DocError>;
}
pub struct Batch<T> { pub value: T, pub new_of_old: Vec<u32> }   // 古い番号 → 新しい番号。消えた部品は u32::MAX
```
- 3つとも、新しい並びを1回で作り、親の番号・部分木の終わり・深さ・描画の範囲・鍵の表を1回の走査で付け直す。行きがけ順では、深さの並びだけで木の形が決まることを使う。手間は部品の数に比例し、動かす数にはよらない。
- **確かめを全部済ませてから書き換える。** 断るときは文書を1ビットも変えない。
- 付け替えは、動かした部分木の `world` と外形に触れない（変えるのは `local`・親・深さ・並び）。取り消した後の文書は、元とビット単位で等しい。実装での変更（2026-12-01）: 最初の案は「親の `world` × `local` で作り直す」だったが、見た目を保つ操作で `world` の最後の桁が動き、元の `world` がこの式どおりでない文書（`−0` を含む行列など）では取り消しでビットが戻らない。触れなければ、どちらも起きない。
- 表示の設定（`Visibility`）と注釈の番号は、`new_of_old` で並べ替える。親が替わると「親により非表示」が変わるので、実効の表示は全体を作り直す。
- 今の `remove_subtree`・`insert_subtree`・`duplicate_subtree` は変えない。

## 読み込んだモデル（`core::scene`）
```rust
pub struct SourceFacts { pub fixed_parents: Vec<u32> }   // 親を替えられないノード（ファイルの番号。昇順）
pub struct Model { /* 今の項目 */ pub source: SourceFacts }   // 既定は空
```
`gltf` の読み込みが、スキンを持つノード・骨（`skins[].joints` と `skeleton`）・アニメーションの対象を入れる。STL と新規の文書は空である。

## 描画との境界（`render`）
```rust
pub struct FrameParams { /* 今の項目 */
    pub selected: Option<Range<u32>>,     // 定数で送る範囲（選択の範囲のうち一番広い1つ）。1個のときは今と同じ値
    pub others: Arc<[Range<u32>]>,        // 残りの範囲。昇順・重なりなし。既定は空
    pub primary: Option<Range<u32>>,      // 基準の部品の範囲（輪郭を太くする）
}
```
- `others` の部品のインスタンスには、印（`FLAG_PICKED`）を付ける。描画器は前の `others` との差だけを書き直す。インスタンスを作り直した後は、付け直す。
- 強調と輪郭は「`selected` の範囲、または印つき」。変形中の差分は「`drag.nodes` の範囲、または印つき（`others` が空でないとき）」に掛ける。定数は 304 バイトのままで、空いていた `drag.z` を「印つきも動かす」に使う。
- 輪郭のマスクは2段階にする。選択の全部を低い値で描き、基準を高い値で上書きする。低い値用のパイプラインは、初めて要るときに作る。
- `others` が空で `primary == selected` のとき、絵も送るバイト数も今と同じである。

## 状態の書き出し（`dump_state`）
足すだけで、今の項目の名前と意味は変えない（要件2.5・2.6・3.10）。
| 項目 | 中身 |
|---|---|
| `selection` | 今のまま。基準の部品の番号 |
| `selected` | 選んだ部品の番号。昇順 |
| `nodes[i].parent` | 親の番号（根は `null`） |
| `nodes[i].triangles`・`extent`・`volume`・`closed`・`features` | 部品ごとの三角形の数、外形の大きさ、体積（閉じていなければ `null`）、閉じた形か、加工の一覧（段階A では空） |
| `selection_dims.count` | 選んだ数。`extent` は選択全体の外形になる（1個のときは今と同じ値） |
| `measure.mode`・`angle_deg`・`circle`・`error` | 計測の種類、角度、円の直径・中心・面の向き、値が決まらない理由の文 |
| `export_copy` | 直近の STL の書き出しの結果（単位・向き・三角形の数・省いた数・すき間の辺の数・含めなかった部品の数）。無ければ `null` |
- 体積と「閉じた形か」は、同じ描画の並びを持つ部品を1回だけ計算する。控えは、その書き出しの間だけ持つ。
- `extent` は、部品そのもの（子を含まない）のワールドの外形の箱の大きさで、形状が無い部品は `null`。体積は、形状の体積に部品の拡大の行列式の絶対値を掛ける。
- `selection_color` と `selection_texture` は、根の全部を数える。1個のときは今と同じ値になる。

## 自動操作（`--script`）
| 足すもの | 中身 | 互換 |
|---|---|---|
| `click_widget` の `modifiers` | 行の Shift・Cmd とクリック | 省略すると今と同じ |
| `drag_widget` の `to` | 別の部品の中心まで運ぶ（行から行へ） | `delta` だけなら今と同じ。両方は書けない |
| `export_stl` | `path`・`unit`・`up`・`selected_only` | 新しい手順。断られても待ちを止めず、理由を状態の `export_copy_error` に入れる（断られることを手順で確かめるため） |
| `assert_state_value` | `pointer`・`equals`・`tolerance` | 新しい手順。状態の1か所を値と比べる（三角形の数などを手順の中で照らす手段が無かった） |
- `assert_state_equals` は `export_copy`・`export_copy_error` を比べない。STL を書いても作業の状態が同じことを、前後の状態の照合で示すためである。
- ほかの操作は、今の手順（`key`・`click_widget`・`click_view`・`type_text`）で届く。Cmd+A・Cmd+G・F2・そろえるのボタン・計測の種類は、キーか名前つきの部品にする。
- 既存の手順と、既存の状態の項目は、1つも意味を変えない。既存の 35 本の手順は、書き換えずに通す。

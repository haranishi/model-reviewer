# テクスチャの試験素材と照合

[検証の手順](verify.md) のうち、画像を使う自動操作（`tex-1`〜`tex-3`）の分です。

作業場所の直下で次の3つを生成します。`textured` の数は画像の枚数・正方形の辺の画素数・部品数です。`pattern` は向きと繰り返しを見分けるための 128 × 128 画素の4色の PNG を作ります。

```sh
cargo run --release --locked -p model-reviewer-testdata -- textured 4 256 4 target/tex/scene.glb
cargo run --release --locked -p model-reviewer-testdata -- pattern target/tex/quadrants.png
cargo run --release --locked -p model-reviewer-testdata -- stl-sample target/tex/box.stl
```

`cargo build --release --locked` の後、GPU と画面のある環境で `python3 crates/app/e2e/check-textures.py` を実行します。3つの JSON を個別に起動し、`target/e2e/tex-1` ～ `tex-3` に結果を残します。箱形を UV に変換した前後では画像のハッシュと基本色を比べます。STL と PNG は手順3の直前と直後にファイル全体を照合します。

- `{"op":"paste_texture","path":"../../../target/tex/quadrants.png"}` は選んだ部品とその子に貼ります。貼る画像のパスは手順 JSON のフォルダから指定します。`"relative_to":"out"` を付けると `--out` が基準になります。直後の `wait_idle` は貼り付けと画像転送の完了まで待ちます。モデルの読み込み・貼り付け・書き出しが失敗すると手順も失敗します。
- `dump_state` の `textures` は `total`（省いた参照も含む枚数）、`displayed`（転送済み）、`shrunk`（縮小）、`failed`（省略・失敗）、`bytes`（縮小版を含む転送バイト数）、`shown`（表示の入・切）です。表示を切っても転送済みの枚数とバイト数は保たれます。
- `selection_texture` は未選択なら `null` です。`total` は選択と子孫の描画数、`draws` は先頭8件まで。各描画には画像の BLAKE3 の先頭16桁 `hash`、貼り方 `map`（`uv`／`box`）、`size`（箱形の画像の長い辺を部品内の座標で表した長さ、UV は `null`）が入り、画像のない描画は `null` です。


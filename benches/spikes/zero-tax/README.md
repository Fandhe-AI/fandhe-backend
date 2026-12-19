# zero-tax スパイク

公開クレート（`crates/`）へ入れず、patch と実行スクリプトで再現するスパイク群の置き場。
patch は適用先コミットの `crates/` にだけ当たる。当たらなくなったら patch を作り直す（手で直さない）。

## #1104 同期ハンドラの直接呼び出し（S3 項目 2）

- 目的: `Router::route`（同期登録）が毎リクエスト払う `Box::pin(ready(..))` 1 回と動的ディスパッチを避ける。
  `handle_streaming` と同じ形の provided method（既定は従来経路へ委譲）で非破壊に足す。
- 期待値: #1101（`benches/reports/issue1101-l1-breakdown.md`）の見込みは CPU/req の約 0.1% で、
  速度向上は主張しない。成果物は「比較できるビルド」と「alloc 削減の証明」。
- 設計: `Dispatch { Ready(Response), Pending(HandlerFuture) }` を `Router::dispatch_direct` が返し、
  `Handler::handle_direct`（既定は `Pending(self.handle(..))`）が接続ループから呼ばれる。戻り値を
  `Option<Response>` にしないのは、非同期ルートで lookup が 2 回走るのを避けるため。
  `dispatch` は `dispatch_direct(..).into_future()` への薄い委譲で、登録 API は不変。
  直接経路の応答は `map_response` → `finalize_response` と同じ変数に入るため後処理を飛ばさない。
  `Dispatch` の名前は仮で、本実装（#1119）では公開 API の追加として扱う。
- patch: `patches/1104-sync-direct.patch`（適用先 `0285e25a6fcc54fb5fa1fe2472033b50a136bd3b`。
  `Cargo.lock` は含めず cargo が自動更新する）。

### 実行

```sh
bash benches/spikes/zero-tax/run-1104.sh                       # 適用して fmt/clippy/test を実行
bash benches/spikes/zero-tax/run-1104.sh --build-bench /abs/dir # core-bench-base / core-bench-1104 を出力
```

`--build-bench` の 2 本が #1107 の比較対象。差は本項目だけ（`core-bench` は `handle` と
`handle_direct` が同じ `respond` を呼ぶ）。

### 結果

- alloc（`crates/routes/tests/alloc_sync_direct.rs`、`stats_alloc`）: 同期ルートは 1 → 0（差分 1）、
  非同期ルートは両経路とも 1。
- AC18（`extension_matrix`）: 既定経路・直接経路のどちらも golden とバイト一致
  （`cors` / `compression` / 両方の各構成）。直接経路で `Ready` が返ったことも表明。golden は無変更。
- `dispatch_direct` と `dispatch` の応答一致（静的・パラメータ・404・405・`options_fallback`・
  `FallbackPolicy` 両方）とハンドラの実行回数 1 回を `tests/dispatch_direct.rs` で固定。
- `Router::dispatch_direct` と `Dispatch::into_future` には最小の doc test を付けた。

## #1103 導出フラグ分岐（S3 項目 1）

`crates/` は変更せず、項目ごとの
unified diff パッチを `variant.sh` が BASE コミットの書き出し先へ当てて検証・ビルドする。
CI 非対象・公開クレート非変更。

### 使い方

```
variant.sh check <item>          # 書き出し・適用・Server 構造体不変の確認
variant.sh test <item>           # extension_matrix（4 構成）・limits_golden・core 全テスト・clippy
variant.sh test-negative <item>  # わざと壊した版を extension_matrix が検出すること
variant.sh build <item|base>     # core-bench を release ビルドしパスを出力
```

`base` はパッチなし。base と項目は同じ BASE から作るため差はパッチだけになる。
出力は `target/`（gitignore）。

### 項目

| 項目 | イシュー | 内容 |
|------|---------|------|
| `derived-flags/` | #1103 | 登録済み拡張点から導出したフラグで未登録の処理を飛ばす |

## #1105 時刻取得の削減（S3 項目 3）

接続ループの単調時計の読み取りを共有して減らす版。`time/` 配下に別のパッチ群と `run.sh` を持つ
（適用先は #1104 と同じ `BASE_REV`）。手順・結果は `time/README.md` と
`benches/reports/issue1105-s3-time.md`。

## #1107 項目ごとの計測

3 項目（#1103・#1104・#1105）を腕として同じ手順で測り、M1・M3・M5 の比と Go / No-Go を出すハーネスは
[s3/README.md](s3/README.md)。手順書の出力先 `benches/reports/issue1107-s3-items.{json,md}` は例の名前で、
このファイルはリポジトリに無い。実測結果は `benches/reports/issue1107-s3-production.{json,md}` にある。

# S3 時刻取得スパイク（`time`）

接続ループ（`crates/core/src/server.rs` の `handle_connection_with_permit`）の単調時計の読み取りを、
期限判定を緩めずに減らす版を、パッチとして持つ。公開クレートへは反映しない（本実装は #1120）。

## 構成

| ファイル | 内容 |
|---------|------|
| `BASE_REV` | パッチを作った base のコミット |
| `00-baseline-instrument.patch` | 時計の入口 `clock.rs`・判定の純関数化・境界テスト・計数テスト。挙動は base と同じ |
| `01-share-now.patch` | 00 の上に当てる。時刻の共有（本スパイクの変更） |
| `run.sh` | 一時ディレクトリへ展開・適用し、テスト・計数・ベンチ用ビルドを行う |

結果は `benches/reports/issue1105-s3-time.md`。

## 使い方

```bash
bash benches/spikes/zero-tax/time/run.sh --layer instrument --test   # 00 層
bash benches/spikes/zero-tax/time/run.sh --layer time --test         # 00+01 層（fmt・clippy・全 feature 構成の test・AC18）
bash benches/spikes/zero-tax/time/run.sh --layer time --count        # 時刻取得の回数
bash benches/spikes/zero-tax/time/run.sh --build-bench OUTDIR        # base と s3-time の core-bench（#1107 の比較腕）
```

`CARGO_TARGET_DIR` で成果物の置き場を変えられる。`--keep` で展開先を残す。パッチが当たらないときは
exit 1 で止まる。

## BASE_REV の更新

パッチが当たらなくなったら、新しい base を展開して `git apply --3way` で当て直し、`crates/` の
差分を 00（`git diff --cached`）と 01（00 を stage した後の `git diff`）に分けて書き出し、
`BASE_REV` を更新する。

## 限界

- 計数は `cfg(test)` の入口経由のカウンタで、libc の `clock_gettime` 回数ではない（tokio 内部の読み取りは数えない）
- ストリーミング経路は対象外（回数は表に載せるが変更しない）
- `rebind_serves_connection_racing_with_swap` は macOS で不定期に落ちた旧統合テスト（#1307 で削除）。
  展開した base に残っているときだけ、`run.sh` は本体から除外して最大 3 回の再試行で確かめる

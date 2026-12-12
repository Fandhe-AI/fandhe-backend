# derived-flags（#1103）

拡張点が未登録のとき、毎リクエストの gate・Upgrade 判定・`Interceptor`・`finalize_response`
の呼び出しを飛ばす。

## 変更点（`derived-flags.patch`、`crates/core/src/{server,plugin}.rs` のみ）

- フラグは `Server` のフィールドにしない。`gates` / `upgrade_handlers` / `interceptors` の
  `is_empty()` と、新設 `plugin::has_response_finalizers`（CORS・圧縮の登録設定から導出）で
  毎回判定する。別フラグを持つと登録とずれて gate や CORS が飛ぶ（fail-open）ため。
- `variant.sh` が `Server` 構造体の不変と、パッチが `crates/core/src/` 内に限ることを機械確認する。
- `has_response_finalizers` は `finalize_response` と同じ getter を見る。後処理を足すときは両方に足す。

## 対象外

- `plugin::try_intercept`: AC18 ハーネスの組合せに static・openapi・graphql が無く検証できない。
- ストリーミング経路・Middleware ループ: 測定経路外、または既に安い。
- `Instant::now()`: #1105（時刻取得）の範囲。#1105 と併用すると相互作用がありうる。
- 本実装（#1118）では、ハーネスを広げてから `try_intercept` へ適用するか検討する。

## 検証結果（BASE は `BASE` ファイル）

- `test`: `extension_matrix` 4 構成（features なし / cors / compression / cors,compression）、
  `limits_golden`、core 全テスト、clippy `-D warnings`（2 構成）すべて pass。
- `test-negative`: `has_response_finalizers` を常に `false` にした版で
  `responses_match_golden_for_all_combinations` が失敗し、検出を確認。
- `build base` / `build derived-flags`: どちらも core-bench を生成（#1107 で比較可能）。
- shellcheck: 通過。
- 期待値: #1101 のレポート（`benches/reports/issue1101-l1-breakdown.md`）は拡張点ゼロ構成で
  この項目の取り分を 0.1% 未満と見ており、効果の判定は #1107 が行う。

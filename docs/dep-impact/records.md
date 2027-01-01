# 依存インパクト記録台帳

`docs/dep-impact/README.md` の運用手順に従い、`crates/plugin-*` 追加・変更時の依存
インパクト計測結果を追記する。エントリは新しい順に追加する。

> 注記: 2026-07 の crate・import 一括改名（#202、`fandhe-backend` 体系への改名）以前の
> エントリは旧クレート名（`backend-framework-core` / `bf-http` / `bf-routes` /
> `bf-plugin-*` 等）表記のまま保持している。実測値本文は改変せず、履歴記録として残す
> （`docs/design/framework-naming.md` 7 節の推奨方針）。

> 2026-12 以前の記録は期間別ファイルへ移した（一覧は [README](README.md) の「記録先」）。
> イシュー #1573 の記録にある「下の過去の記録」は [records-2026-12.md](records-2026-12.md) と
> [records-2026-08_09.md](records-2026-08_09.md) にあり、「2026-12-12 に受容した 2 件」は
> [records-2026-12.md](records-2026-12.md) にある。

## 2027-01-02 — `Cargo.lock` をコミットしていない独立 workspace も依存監査の対象にする（イシュー #1584）

依存の追加・更新は無い。次の 8 件を `dep-audit` に加えた。lock はコミットせず、監査のたびに作業ツリーの外で最新の互換版に解決する。

| workspace | 使う設定 | 結果（2027-01-02、ローカル、cargo-deny 0.19.4・cargo-audit 0.22.2） |
|---|---|---|
| `examples/with-{cors,graphql,interceptor,websocket}` | ルートの `deny.toml` | 指摘なし |
| `crates/plugin-webrtc/tests-e2e`・`tools/doc-examples` | ルートの `deny.toml` | 指摘なし（`Cargo.toml` に `license` を足した） |
| `templates/app` | 専用の `deny.toml` | 指摘なし |
| `crates/plugin-jwt/fuzz` | 専用の `deny.toml`（新設） | 指摘なし（`license` を足し、`libfuzzer-sys` の NCSA だけをルートの設定に加えて許可した） |

- **PR でも失敗させる**（schedule だけにしない）: コミット済みの lock の監査と基準をそろえ、見本やテンプレートへ脆弱な依存を足す PR を止めるため。最新の互換版で解決するので、修正版のある勧告は自然に避けられる
- **残るリスク**: 修正版の無い勧告やライセンスの変化で、依存を変えていない PR が失敗することがある
- **crates.io への公開も止める**: `release.yml` の `verify` も `scripts/dep-audit.sh` を実行するので、公開しない 8 件の指摘でも公開は始まらない。止まったら、該当する `Cargo.toml` の版の要求を変えるか、受容する理由を書いた `ignore` を専用の `deny.toml` に足して main に入れ、新しいコミットで公開をやり直す
- **所要時間**: ローカル（darwin aarch64、1 回）で `dep-audit-refs.sh` 全体が 80.6 秒、うち今回の 8 件が 34.0 秒。CI の `dep-audit.sh` のステップは 36 秒から 56 秒になった（各 1 回）

## 2027-01-02 — `benches/microbench` の tokio を 1.53.1 から 1.54.1 へ更新（イシュー #1585）

unsound の勧告 RUSTSEC-2026-0386（`AsyncFd` の構築関数が I/O safety を破る）を解消した。`crates/`・`benches/` に `AsyncFd` を直接使うコードは無い。
変更は `benches/microbench/Cargo.lock` の tokio の 2 行（version・checksum）だけで、新しい依存は無い。版はルートの `Cargo.lock` に合わせた。

| 項目 | 結果（darwin aarch64、rustc 1.100.1） |
|---|---|
| `cargo audit --file benches/microbench/Cargo.lock --deny unsound` | 更新前は RUSTSEC-2026-0386 で失敗、更新後は指摘なし（終了コード 0） |
| `benches/microbench.sh --check` | 更新の前後とも成功。alloc の基準値（`baseline.json`）は変更なし |

公開クレートとルートの `Cargo.lock` は変わらない。

## 2027-01-02 — コミット済みの `Cargo.lock` をすべて依存監査の対象にする（イシュー #1573）

依存の追加・更新は無い。`benches/` 以下の独立 workspace のうち、次の 6 件は CI の `dep-audit` の対象外だったので加えた。
下の過去の記録にある「`dep-audit` の対象外」は、この日から当てはまらない。

| workspace | 使う設定 | 結果（2027-01-01） |
|---|---|---|
| `linger-probe`・`reject`・`spikes/{handoff-check,per-core,skew-client}` | ルートの `deny.toml` | 指摘なし |
| `spikes/probe-null` | 専用の `deny.toml` | 脆弱性なし。2026-12-12 に受容した 2 件（RUSTSEC-2025-0057・RUSTSEC-2026-0441）を `ignore` に書き、ルートの禁止 crate の一覧から `monoio`・`io-uring` だけを除いた |

`benches/microbench` の監査も、`microbench` ジョブから `dep-audit` に移した（使う設定は同じルートの `deny.toml`）。

## 2027-01-01 — `crates/http/fuzz/Cargo.lock` をコミットして版を固定（イシュー #1559）

差分 fuzz の比較対象の版を固定した。新しい依存は無く、ルートの `Cargo.lock` と公開クレートの依存グラフは変わらない。

| 項目 | 値 |
|---|---|
| 固定した主な版 | hyper 1.13.1・hyper-util 0.1.23・http-body-util 0.1.5・httparse 1.10.1・tokio 1.55.1・libfuzzer-sys 0.4.13 |
| 取得元 | 外部 32 クレートすべて crates.io（git 依存なし） |
| `cargo audit --file crates/http/fuzz/Cargo.lock` | 既知の脆弱性なし（終了コード 0） |
| 差分 2 target（各 120 秒、darwin aarch64） | crash・差分なし |

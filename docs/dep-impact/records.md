# 依存インパクト記録台帳

`docs/dep-impact/README.md` の運用手順に従い、`crates/plugin-*` 追加・変更時の依存
インパクト計測結果を追記する。エントリは新しい順に追加する。

> 注記: 2026-07 の crate・import 一括改名（#202、`fandhe-backend` 体系への改名）以前の
> エントリは旧クレート名（`backend-framework-core` / `bf-http` / `bf-routes` /
> `bf-plugin-*` 等）表記のまま保持している。実測値本文は改変せず、履歴記録として残す
> （`docs/design/framework-naming.md` 7 節の推奨方針）。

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

## 過去の記録

古いエントリは原文のまま期間別のファイルへ移した。見出しの検索は `grep -n '^## ' docs/dep-impact/records*.md`。
原文の「上記」「下の」「本ファイル」は分割前の並びを指すので、指す先が別の期間のファイルにあることがある。

| 期間 | ファイル | 件数 |
|---|---|---|
| 2026-12 | [`records-2026-12.md`](records-2026-12.md) | 14 |
| 2026-10 | [`records-2026-10.md`](records-2026-10.md) | 12 |
| 2026-08〜2026-09 | [`records-2026-08_09.md`](records-2026-08_09.md) | 6 |
| 2026-07-20〜2026-07-21 | [`records-2026-07-20_21.md`](records-2026-07-20_21.md) | 6 |
| 2026-07-18〜2026-07-19 | [`records-2026-07-18_19.md`](records-2026-07-18_19.md) | 4 |
| 2026-07-16〜2026-07-17 | [`records-2026-07-16_17.md`](records-2026-07-16_17.md) | 6 |

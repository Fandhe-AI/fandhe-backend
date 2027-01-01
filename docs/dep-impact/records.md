# 依存インパクト記録台帳

`docs/dep-impact/README.md` の運用手順に従い、`crates/plugin-*` 追加・変更時の依存
インパクト計測結果を追記する。エントリは新しい順に追加する。

> 注記: 2026-07 の crate・import 一括改名（#202、`fandhe-backend` 体系への改名）以前の
> エントリは旧クレート名（`backend-framework-core` / `bf-http` / `bf-routes` /
> `bf-plugin-*` 等）表記のまま保持している。実測値本文は改変せず、履歴記録として残す
> （`docs/design/framework-naming.md` 7 節の推奨方針）。

> 2026-07 の記録は期間別ファイルへ移した（一覧は [README](README.md) の「記録先」）。
> 本ファイル内の記録の「TASK-8.1 / TASK-8.4 エントリ」は
> [records-2026-07-16_17.md](records-2026-07-16_17.md) を指す。2026-10-06 の記録の
> 「下の 2026-07-21 の記録」は [records-2026-07-19_21.md](records-2026-07-19_21.md) を指す。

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

## 2026-12-22 — `fandhe-backend-core` の dev-dependency に `stats_alloc` を追加（イシュー #1515）

`crates/core/tests/streaming_chunk_buffer.rs`（大きなチャンクを送った後の待ちで、枠のバッファの容量を抱えないことの回帰テスト）が使う。`crates/http`・`crates/routes` の同名 dev-dependency と同じ版（0.1.10）で、`Cargo.lock` には既にある（core の依存一覧に加わるだけ）。

基準 `81b9cbc9` と変更後を別々の場所へ展開し、`scripts/dep-impact.sh` で比べた（darwin、aarch64）。計測日時のほかは同じ出力だった。

| 項目 | 基準 | 変更後 |
|---|---:|---:|
| 依存クレート数 `--no-default-features` / default / `--all-features` | 243 / 243 / 248 | 243 / 243 / 248 |
| `axum-ref` のサイズ | 1,319,264 B | 1,319,264 B |
| `ws-load-client` のサイズ | 981,440 B | 981,440 B |

- 依存: `cargo tree -p fandhe-backend-core -e normal` は `--no-default-features`・`--all-features` とも変化なし。dev-dependency は利用者のビルドに入らない
- unsafe: 本クレートに `unsafe` は追加しない（`GlobalAlloc` の実装は `stats_alloc` 内に閉じる）。`cargo geiger`（core 起点）の集計は変化なし、`scripts/unsafe-triage.sh` は baseline から変化なし

## 2026-12-21 — `fandhe-backend-routes` の dev-dependency に `stats_alloc` を追加（イシュー #1428）

`crates/routes/tests/alloc_param_miss.rs`（一致しないパラメータ付きルートの照合で確保が起きないことの回帰テスト）が使う。`crates/http` の同名 dev-dependency と同じ版（0.1.10）で、`Cargo.lock` には既にある（routes の依存一覧に加わるだけ）。

- 依存: `cargo tree -p fandhe-backend-routes -e normal` は `fandhe-backend-http` と `rustc-hash` のまま変化なし。dev-dependency は利用者のビルドに入らない
- unsafe: 本クレートに `unsafe` は追加しない（`GlobalAlloc` の実装は `stats_alloc` 内に閉じる）

## 2026-12-17 — `unstable-per-core` 無効時の差分（イシュー #1129、AC5）

基準 `4766db75`（`unstable-per-core` 導入の直前）と比較先 `536a0910`（main の HEAD）を、それぞれ `git archive` で同じ長さのパスへ展開し、`--locked`・release でビルドして比べた。
計測ホスト: darwin（aarch64）と Linux（aarch64、`rust:slim` コンテナ）。per-core の本体は Linux だけでコンパイルされる。

- 依存: `cargo tree -p fandhe-backend-core -e normal --no-default-features` は基準と比較先で同一（パス表記を除く）。`--features unstable-per-core` の有無でも同一（feature は依存を持たない）。新規依存なし
- unsafe: `scripts/unsafe-triage.sh` は終了 0・baseline から変化なし（依存込みで 292 パッケージ・unsafe を持つ crate 153 件・48215 箇所）。`scripts/unsafe-baseline.json`・`unsafe-deps-baseline.json` は基準との差分なし。per-core のソース（`per_core.rs`・`per_core/*.rs`・`workers/multi.rs`）の `unsafe` は 0 件
- ゲート: `scripts/unstable-feature-check.sh` は PASS。feature 無効の `minimal`（`--no-default-features` と default）に `per_core`・`PerCore` を含むシンボルは 0 件。陽性対照として `--features unstable-per-core` の `per_core_accept` には darwin で 185 件・Linux で 281 件
- バイナリサイズ（`--example minimal`、feature 無効）は**ゼロ増ではない**。実測値:

| 環境 | 基準 | 比較先 | 差 |
|------|------|--------|----|
| darwin ファイル全体 | 1,002,656 B | 1,023,776 B | +21,120 B（Mach-O の 16 KiB ページ単位で丸まる） |
| darwin `__text` | 558,324 B | 563,956 B | +5,632 B（+1.0%） |
| Linux ファイル全体（strip なし） | 1,099,880 B | 1,169,360 B | +69,480 B |
| Linux text+data+bss | 787,247 B | 796,647 B | +9,400 B（+1.2%） |

- 増分の出どころ: コミットごとに測ると、`1040a5fa`（feature と N ワーカの追加）は darwin `__text` で -64 B、Linux text+data+bss で +764 B。増分の大半は `bb29980a`（darwin +8,576 B、Linux +3,468 B）と `4cef92d9`（Linux +5,168 B、darwin は -2,816 B）で、`536a0910` はほぼ 0（darwin -64 B・Linux 0）。
  原因は feature の外にある既定経路の変更（`workers.rs` の期限計算の分離 `grace_deadline`/`within_deadline`、`plugin.rs` の `SessionDrain::fire_tracked`、`WorkerSet` の関連定数など）で、ゲート漏れではない（per-core のシンボル・依存は 0）。
  Linux のファイル全体の増分（+69 KB）は text+data+bss の増分（+9.4 KB）より大きく、残りは strip していないシンボル・デバッグ情報などの非ロード領域と見られる（未分解）
- 受容した項目（**要人間判断**）: 無効時にバイナリがゼロ増という AC5 の文言は、既定経路の変更ぶん（約 1% の text）で満たしていない。ゲート漏れではないが、この増分を受容するか削るかは未決で、本イシューでは判断しない。
  tokio の下限 1.51 は下のエントリ（#1125）を参照

## 2026-12-17 — `fandhe-backend-core` の tokio の下限を 1.51 へ引き上げ（イシュー #1125）

`unstable-per-core` が使う `LocalRuntime`（tokio 1.51 で安定化）のため。version の下限は feature で分けられない。

- 変更: `crates/core/Cargo.toml` の `tokio = "1"` を `"1.51"` へ。`Cargo.lock`（tokio 1.54.1）・依存グラフ・tokio の feature は無変更
- 新規依存: なし。`cargo tree -p fandhe-backend-core -e normal --no-default-features` は変更前後で同一
- unsafe: 追加なし（`scripts/unsafe-triage.sh` は baseline から変化なし）
- 受容した項目: 利用者が `tokio < 1.51` に固定していると解決に失敗する

## 2026-12-17 — `crates/http/fuzz` へ差分 fuzz 用の依存を追加（イシュー #1124、PR #1257 codex-review 指摘 P1 対応）

接続レベルの差分 fuzz（`connection_diff_independent`）が hyper・httparse と比べるための依存。fuzz 専用の独立 workspace のみで、公開クレート・root workspace には波及しない。

- 新規依存（`crates/http/fuzz` の独立 workspace のみ・`publish = false`）: `hyper` 1.13（`server`・`http1`、`default-features = false`）・`hyper-util` 0.1.21（`tokio`）・`http-body-util` 0.1.5・`httparse` 1.10・`tokio` 1（`rt`・`time`・`test-util`）。
  推移依存は `http`・`http-body`・`bytes`・`itoa`・`httpdate`・`smallvec`・`pin-project-lite`・`atomic-waker`・`futures-core` など。fuzz の `Cargo.lock` は 35 パッケージ（git 依存なし）
- 隔離: root から exclude した独立 workspace で、root の `Cargo.lock`・`crates/**` の依存は無変更。`cargo tree -p fandhe-backend-core --all-features` に `hyper` は現れない。
  core の差分ハーネスは Cargo feature でなく cargo-fuzz の `cfg(fuzzing)` でだけ有効になり、`--all-features` の公開面・依存に増分はない
- unsafe: 増分は hyper・tokio・bytes 等の既存の定番 crate の推移依存側のみ。公開物には入らず、fuzz 側のコードに `unsafe` は足していない
- 依存監査: `cargo audit --file crates/http/fuzz/Cargo.lock` は脆弱性なし（RustSec 1,651 件）。`cargo deny --manifest-path crates/http/fuzz/Cargo.toml check --config deny.toml bans` は通過
- ライセンス: 新規依存はいずれも MIT または MIT/Apache-2.0。`licenses` の失敗は、従来からある `libfuzzer-sys`（NCSA）と、ライセンス欄のない fuzz クレート自身だけ（今回の追加に由来しない）
- 受容した項目: なし

## 2026-12-16 — `benches/spikes/skew-client`（standalone workspace）を追加（イシュー #1238、PR #1252 codex-review 指摘 P1 対応）

特定ワーカへ寄せた負荷（`AC-L3-2`）を作る計測用クライアント。公開クレート・root workspace には波及しない。

- 新規依存（`benches/spikes/skew-client` の standalone workspace のみ・`publish = false`）: `tokio` 1.54.2
  （`default-features = false`、features は `rt-multi-thread`・`net`・`io-util`・`time`・`macros`）。推移依存は
  `bytes`・`libc`・`mio`・`pin-project-lite`・`socket2`・`tokio-macros`（proc-macro）と、その build 側の `proc-macro2`・`quote`・`syn`・`unicode-ident`
  （`Cargo.lock` で固定、git 依存なし。ロックは 15 パッケージ）
- 隔離: 自身の空 `[workspace]` を持つ standalone。root の `Cargo.lock`・`crates/**` は無変更で、`cargo tree --workspace` に現れない。
  CI の対象外で、負荷生成機（手動計測）でのみビルドする。skew-client 自身は `#![forbid(unsafe_code)]`
- unsafe（`cargo geiger`、2026-12-16）: 依存込みで used の関数 72・式 3,571（tokio・mio・libc・socket2・bytes・syn 等の既存の定番 crate）。
  `unsafe` の増分はすべて推移依存側で、公開物には入らない
- 依存監査: `cargo audit --file benches/spikes/skew-client/Cargo.lock` は脆弱性なし（RustSec 1,651 件、rc 0）
- ライセンス・bans: `cargo deny --manifest-path benches/spikes/skew-client/Cargo.toml check --config deny.toml licenses bans` が `deny.toml` 無変更で通過（許可リストの追加は不要）
- 受容した項目: なし

## 2026-12-15 — `benches/refs` へ alloc-ref を追加（イシュー #1140、standalone workspace のみ）

- 新規依存（`benches/refs` の standalone workspace のみ、optional feature）: `mimalloc` 0.1.52（`libmimalloc-sys` 0.1.49、C 同梱）・`tikv-jemallocator` 0.8.0（`tikv-jemalloc-sys` 0.8.0+5.4.0、C 同梱）。
  build 時のみ `cc`・`find-msvc-tools`・`shlex`。いずれも feature 指定のあるビルドにだけ入り、feature なし（対照）では入らない
- 公開クレートへの波及なし: root の `Cargo.lock`・`crates/**` は無変更。`benches/refs` は root から exclude された別 workspace で、
  root `deny.toml` の `bans`（mimalloc・jemalloc 系）の対象外（構造上の隔離、上の「依存込みの unsafe 計数と `deny.toml` の `bans`」の方針どおり）
- 依存側の unsafe 増分は `benches/alloc-unsafe.sh` で計測し、数値は `benches/reports/issue1140-allocator.md` に記録
- 監査: `scripts/dep-audit-refs.sh`（`benches/refs/deny.toml`・cargo audit）が新メンバーも自動発見して検査する

## 2026-12-12 — `benches/refs` へ xitca-ref を追加（イシュー #1082、standalone workspace のみ）

`benches/refs`（standalone workspace、root から exclude 済み）に比較対象 `xitca-ref` を追加した。
root workspace の依存グラフ・公開 15 クレートには影響しない（`cargo tree --workspace` に
xitca は現れない）。may-minihttp は比較対象にしない（理由は `benches/README.md`）。

- 追加クレート: `xitca-ref`（`xitca-web =0.8.3` + `json` / `params` feature、`serde`、
  `serde_json`）。`=` 完全一致で固定、推移依存は `Cargo.lock` で固定（git 依存なし）
- `Cargo.lock`: 追加のみで、既存パッケージの版変更なし
- unsafe（`cargo geiger` 0.13.0、2026-12-12）: xitca-ref は 34 パッケージで used の unsafe
  関数 120・式 7,408（xitca 系 6 クレートは forbid で 0、`xitca-unsafe-collection` 2 / 237）。
  参照実装自体は `#![forbid(unsafe_code)]`。詳細は `benches/README.md`「xitca-ref の出典と比較条件」
- ライセンス: `xitca-web` は Apache-2.0。許可リストの追加は不要
- 依存監査: `cargo deny ... check --config benches/refs/deny.toml` は `deny.toml` 無変更で
  通過（advisories・bans・licenses・sources ok、2026-12-12 再確認）。xitca 由来の新規勧告はない
- 受容した項目: なし

## 2026-12-12 — 依存込みの unsafe 計数と `deny.toml` の `bans`（アロケータ・io_uring・別ランタイム）

- `scripts/unsafe-triage.sh` が公開 member から normal・build 辺で到達する依存 292 パッケージのソースも走査する
  （`scripts/unsafe-deps-baseline.json`、unsafe を持つ crate 153 件・合計 48215 箇所。dev 辺・`publish = false`
  起点は除く。windows 等の全 target を含むためホスト非依存）。テキスト走査の限界はスクリプト冒頭に記載
- `deny.toml` の `[bans] deny` に mimalloc・jemalloc 系・snmalloc 系・io-uring・tokio-uring・rio・glommio・monoio・
  may・compio・async-std・smol を追加。いずれも root の全 feature・全 target のグラフに無いことを
  `cargo tree --workspace --all-features --target all -i` で確認済み。`async-io`・`polling`・`futures-lite` は
  async-graphql 経由で既存のため対象外、`stats_alloc` は計測用のため対象外
- 実測（cargo-deny 0.19.4）: root で `scripts/dep-audit.sh` と `benches/microbench` を root の deny.toml で検査し
  いずれも bans ok。陰性: 外部の一時 crate が `io-uring` に依存すると `bans FAILED`。`wrappers = ["probe"]` で
  直接の親を許可すると ok、別名の wrappers では FAILED
- 結論: 公開クレートからの禁止は root `deny.toml` で実現できる。benches からだけ許す点は、`benches/refs`・
  `benches/spikes` が root から exclude された別 workspace（専用 deny.toml）で構造上隔離され、root の bans は
  効かないことで満たす。`benches/microbench` は root の deny.toml を再利用するため、候補が必要になったら
  専用 deny.toml へ分けるか `wrappers` で許す

## 2026-12-12 — `benches/spikes/probe-null`（standalone workspace）に monoio とその推移依存を新規導入（上限プローブ、PR #1066 codex-review 指摘 P1 対応）

`benches/spikes/probe-null`（`benches/microbench`・`benches/refs` と同パターンの standalone workspace、
`publish = false`、root `Cargo.toml` の `[workspace] exclude` 登録済み）に、固定応答サーバ 3 本
（tokio 版・monoio epoll 版・monoio io_uring 版）を追加した。直接依存は `tokio`（`rt-multi-thread`・
`net`・`io-util`、root `Cargo.lock` と同じ 1.54 系）と `monoio = { version = "0.2", default-features = false,
features = ["legacy", "iouring", "bytes", "utils"] }`。依存版は `benches/spikes/probe-null/Cargo.lock`
（コミット対象）で固定する。

追記（同日、PR #1066 の P0 指摘対応）: 読み取り量を上限内に絞る `BufMut::limit` のため `bytes = { version = "1", default-features = false }` を直接依存に加えた。tokio と monoio 経由で既に解決済みの 1.12.2 を指すだけで、`Cargo.lock` のパッケージ数・依存クレート数・unsafe 件数は変わらない。

### 採否根拠

- **monoio**: 1 本で legacy（mio 経由の epoll）と io_uring の両ドライバを同じ API・同じ接続処理
  （`src/per_core.rs`）で動かせ、epoll 版と io_uring 版の差を I/O 方式に絞れるため。`FusionDriver` は
  io_uring 不可のとき黙って legacy へ落ちるため使わない
- 計測専用（情報提供用、CI ゲートなし）。公開クレートは `[dependencies]` を含め一切変更しない。
  **CI の `dep-audit`（`scripts/dep-audit.sh`）・依存インパクト計測（`scripts/dep-impact.sh`）の対象外**

### pay-for-what-you-use への影響

root workspace の `cargo metadata`・`cargo tree` のいずれにも現れず（standalone workspace）、
公開 15 クレートの依存グラフ・バイナリサイズ・`unsafe` 集計には**影響しない**。

### 依存クレート数（`cargo tree --locked -e normal --target x86_64-unknown-linux-gnu`、2026-12-12）

| 構成 | 依存クレート数（直接依存・自クレート除く） |
|---|---|
| tokio 版のみ（`probe-tokio`） | 7（tokio, bytes, libc, log, mio 1.x, pin-project-lite, socket2 0.6） |
| spike workspace 全体（monoio 含む） | 22 クレート（重複版 mio 0.8/1.x・socket2 0.5/0.6 を別数えで 24 版） |

`Cargo.lock` 全体（全ターゲット、Windows 向けを含む）は 48 パッケージ。

### unsafe 件数

- 自前コード（lib・3 バイナリ）: 0（すべて `#![forbid(unsafe_code)]`）
- 依存側（`cargo geiger --output-format Ratio`、x86_64 Linux ターゲット、spike workspace 全体）:
  関数 3545/3809・式 116463/131377 が safe。monoio 0.2.4 は関数 167/178・式 9514/11654、io-uring 0.6.4 は
  関数 13/21、nix 0.26.4 は関数 235/250、mio 0.8.11 は関数 160/162 が safe。`SO_REUSEPORT` は monoio の
  `ListenerOpts::reuse_port` で設定し、自前の unsafe を要しない。依存側の `unsafe` は
  `scripts/unsafe-triage.sh` の集計対象外

### ライセンス・既知脆弱性

- `cargo deny --manifest-path benches/spikes/probe-null/Cargo.toml check --config deny.toml licenses bans`:
  ok（root `deny.toml` の許可リストで追加許可不要）
- `cargo audit`（`Cargo.lock`、2026-12-12）: **脆弱性 0 件**、warning 2 件（いずれも unmaintained）:
  `fxhash` 0.2.1（RUSTSEC-2025-0057、monoio の直接依存）・`pin-utils` 0.1.1（RUSTSEC-2026-0441、nix 経由）。
  root `deny.toml` で `cargo deny check advisories` は unmaintained を error 扱いにするが、
  本 workspace は CI の `dep-audit` 対象外のため**受容**する（根拠: 脆弱性ではなく保守終了の警告、
  いずれも monoio の依存で本 workspace 側から差し替えられない、計測専用で外部公開・配布しない）。
  再検討トリガ: monoio が両クレートを置き換えた版を公開した時点で依存を更新する

### 検証コマンド

```
$ cargo audit --file benches/spikes/probe-null/Cargo.lock
$ cargo deny --manifest-path benches/spikes/probe-null/Cargo.toml check --config deny.toml licenses bans
$ cargo geiger --manifest-path benches/spikes/probe-null/Cargo.toml --locked --target x86_64-unknown-linux-gnu
```

## 2026-12-12 — `benches/spikes/per-core` を新設（standalone・新規依存: core_affinity 0.8.3 と推移依存 num_cpus・libc、イシュー #1098）

- 位置づけ: S1 腕 (a) のスパイク。空 `[workspace]`・`publish = false` の standalone で、公開クレート・root workspace の依存グラフ・`cargo package` に現れない（root の `cargo metadata` に `per-core-spike` が出ないことを確認）。
- 依存: `fandhe-backend-{core,routes,http}`（path）・tokio（rt / rt-multi-thread / net / io-util / time / sync / signal / macros）・serde・serde_json・`core_affinity`（CPU 固定。unsafe は依存内に閉じ、自前コードは `#![forbid(unsafe_code)]`）。`cargo tree --locked` は 49 行。
- 監査: `cargo deny check licenses bans` は ok、`cargo audit --file Cargo.lock`（34 crate）は脆弱性なし。

## 2026-12-12 — `benches/spikes/handoff-check` を新設（新規依存: tokio-util 0.7.19 を standalone でのみ使用）

S1 前調査（イシュー #1097）の使い捨てスパイクとして `benches/spikes/handoff-check`（standalone workspace、
`publish = false`）を追加した。root workspace の依存グラフには現れない（root の `cargo metadata` に
`handoff-check` なし）。`crates/` は無変更で、CI の `dep-audit` の対象外。

- 依存は tokio 1.54.1（root と同じ版、`rt` / `rt-multi-thread` / `net` / `io-util` / `sync` / `time`）と
  tokio-util 0.7.19（`rt` のみ。root の `Cargo.lock` には無く `benches/refs` と同じ版）。
  `cargo tree --locked -e normal` は 29 行、`Cargo.lock` は 21 パッケージ
- `cargo deny --manifest-path benches/spikes/handoff-check/Cargo.toml check --config deny.toml licenses bans`
  は ok（`deny.toml` の許可リストに未使用の `ISC` があるという警告のみ）。`cargo audit --file
  benches/spikes/handoff-check/Cargo.lock` は脆弱性なし
- 自前コードは `#![forbid(unsafe_code)]`。pay-for-what-you-use への影響なし
- tokio-util をコアへ入れるかは本記録の範囲外（`benches/reports/issue1097-s1-handoff-preflight.md` 7 節）

## 2026-12-12 — `benches/refs` へ hyper-ref・ntex-ref を追加（新規依存: hyper 1.13.1・hyper-util 0.1.22・http-body-util 0.1.5・ntex 4.12.4 と推移依存）

`benches/refs`（standalone workspace）に比較専用の `hyper-ref`・`ntex-ref` を追加した。root workspace
の依存グラフには現れない（root の `cargo metadata` に `hyper-ref`・`ntex-ref` なし）。版は `=` 固定。

- hyper は `http1`・`server` のみで h2 を引かない。ntex は `tokio` ランタイムのみ（`ws` 既定 feature なし）。
  ntex-ref は HTTP/2 prior knowledge の要求を拒否する（実測）
- `cargo deny --manifest-path benches/refs/Cargo.toml check --config benches/refs/deny.toml` は
  advisories / bans / licenses / sources とも ok。ライセンスの追加なし
- 新規受容: RUSTSEC-2025-0012（backoff）・RUSTSEC-2024-0384（instant）。いずれも unmaintained 通知で、
  ntex-util 経由・修正版なし。`deny.toml` に理由と再検討トリガ付きで登録
- 既存パッケージの更新: tokio 1.53.1 → 1.53.3（RUSTSEC-2026-0386 の解消）、libc 0.2.189 → 0.2.191（解決上の追従）

## 2026-12-11 — `benches/refs` の cookie 0.18.2 → 0.18.3 と RUSTSEC-2026-0594 の受容（`Cargo.lock` のみ・新規依存なし）

`benches/refs`（standalone workspace）の `Cargo.lock` で cookie 0.18.2 → 0.18.3 だけを
`cargo update -p cookie@0.18.2 --precise 0.18.3` で更新した（`Cargo.toml` の変更なし・
新規パッケージ 0・依存集合の変化なし。cookie 0.18.3 の依存宣言は 0.18.2 と同一）。

**RUSTSEC-2026-0594**（cookie `PrivateJar` の nonce が `fork()` 後に重複しうる、GHSA-8wcq-xq25-7fhm、
修正版 cookie ≥ 0.18.3）:

- cookie 0.18 系: Rocket 0.5.1 → rocket_http 経由。要求が `^0.18` のため 0.18.3 へ更新して解消
- cookie 0.16.2: actix-web 4.20.0（最新 4.22.0 でも `cookie ^0.16` 固定。0.18 は別名の optional
  依存 `cookies-0_18`）経由で上げられない。**本 workspace に限り受容**し `benches/refs/deny.toml`
  の `[advisories] ignore` に理由付きで登録した（root `deny.toml` の `ignore = []` は変更しない）

受容の根拠:

1. 影響は `private` feature の `PrivateJar` のみ。`cargo metadata --all-features` で cookie 0.16.2・
   0.18.3 とも有効 feature は `percent-encode` / `percent-encoding` だけで、`private` / `secure` は
   無効のため脆弱なコードはビルドされない
2. actix-ref・rocket-ref は cookie も `fork()` も使わない計測専用バイナリ。勧告自身も Rocket は
   影響なしと検証している

ID 単位の ignore のため、cookie 0.18 系が 0.18.3 未満へ後退しても同 ID では検出されない。
依存更新時は `benches/refs/Cargo.lock` の cookie 0.18 系が 0.18.3 以上であることを確認する。
再検討トリガ: actix-web が cookie 0.18 系を既定にした版の公開時（その時点で ignore を外す）。

検証コマンド:

```
$ cargo deny --manifest-path benches/refs/Cargo.toml check --config benches/refs/deny.toml advisories
advisories ok
$ cargo build --locked --manifest-path benches/refs/Cargo.toml
```

## 2026-10-27 — `crates/plugin-jwt` / `crates/plugin-hub-wiring` に `dpop` feature を追加（新規依存なし、イシュー #901・#904・#905・#907）

`crates/plugin-jwt/Cargo.toml` に `dpop = []`、`crates/plugin-hub-wiring/Cargo.toml` に
`dpop = ["fandhe-backend-plugin-jwt/dpop"]` を追加した。暗号は既存の `ring` を使い、`[dependencies]` への
追加はない（着手前 `1f15019` の直前から現在までの `Cargo.toml` 差分に追加された依存行はなく、feature・
example・fuzz の `[[bin]]` の宣言だけ）。設計 `docs/design/jwt-verify-plugin.md` 9.2 を確認した。

- 新規パッケージ: 0。`unsafe` の追加: なし（`#![forbid(unsafe_code)]` を維持）
- `cargo tree -p fandhe-backend-plugin-jwt -e normal` のパッケージ集合は、`--features dpop` の有無で同一
  （`scripts/accept/jwt-verify-accept.sh` の M で自動判定）。`Cargo.lock` は本リポジトリで追跡されないため、
  lock 差分ではなくこの比較で確認した
- feature 無効時は `dpop` モジュールが `#[cfg(feature = "dpop")]` でコンパイルされない
- 性能影響は `benches/reports/issue906-jwt-dpop-gate-performance.md`（#906）に記録

## 2026-10-27 — `crates/plugin-jwt` に `jwks-refresh` feature と optional な `tokio` を追加（イシュー #894）

`crates/plugin-jwt/Cargo.toml` に `[features]`（`default = []`、`jwks-refresh = ["dep:tokio"]`）と
optional な `tokio`（`default-features = false`、`time`・`sync` のみ）を追加した。本 issue のコードは
`tokio` をまだ使わない（trait・型・設定は std のみ。使うのは後続の取り直しタスク #895）。
設計 `docs/design/jwt-verify-plugin.md` 8.2 の (a)〜(c) で確認した。

- 新規パッケージ: 0（`cargo metadata` のパッケージ数は変更前後とも 317）。`unsafe` の追加: なし
  （`#![forbid(unsafe_code)]` を維持）
- (a) feature 無効: `cargo tree -p fandhe-backend-plugin-jwt -e normal --depth 1` に `tokio` の行なし。
  `--features jwks-refresh` では `tokio v1.54.1` が現れる
- (b) feature 有効: 新規パッケージなし。`tokio` の feature は `core` が既に有効にしている `time`・`sync` のみで増えない
- (c) feature 無効: `refresh` モジュールは `#[cfg(feature = "jwks-refresh")]` でコンパイルされず、
  3 構成（feature なし・`jwks-refresh`・全 feature）で build・clippy・test・doc が通る

計測条件: macOS arm64（darwin）、stable rustc。

追記（イシュー #895、取り直しタスク本体の実装）: タスク本体が `tokio`（`time`・`sync`）を使い始めた。
`[dependencies]` と `[features]` は不変。`[dev-dependencies]` の `tokio` に `test-util`・`time`・`sync` を
追加した（仮想時間テスト専用。`plugin-websocket` が既に dev で `test-util` を使っている）。新規パッケージ: 0、
`unsafe` の追加: なし。(a)〜(c) は上記から不変（`cargo tree -e normal --depth 1` で feature 無効時に `tokio` の行なし）。

## 2026-10-26 — `crates/plugin-webrtc` の webrtc 0.17.2 → 0.21.1 移行（イシュー #870、RUSTSEC-2026-0387 の解消）

`cargo audit / cargo deny (all feature configs)`（required check `dep-audit`）が RUSTSEC-2026-0387
（`crypto-bigint 0.5.5`、constant-time 演算のタイミング変動）で fail-closed になり、main の schedule CI と
スキル同期 PR が止まったため、`fandhe-backend-plugin-webrtc` の `webrtc` を `0.17`（lock は 0.17.2）から
`0.21`（0.21.1）へ移行した（オーナー判断。期限付き ignore は不採用。方針の改訂は
`docs/design/webrtc-rs-version-strategy.md` の 1.1・3.1 節）。経路は
`webrtc 0.17.2 → dtls 0.17.2 → p256 / p384 0.13 → elliptic-curve 0.13 → crypto-bigint 0.5.5` の 1 本で、
`dtls` が `crypto-bigint = "0.5"` を要求し 0.17 系に後継版は無い。0.20 系（`rtc-dtls 0.20.5`）は
`p256` / `p384` を引くため解消せず、0.21.1 は `crypto-bigint` を依存グラフに含まない。

`crates/plugin-webrtc/Cargo.toml` の変更: `webrtc = "0.21"`、`async-trait = "0.1"` と `bytes = "1"` を
追加（どちらも `webrtc` が既に引くクレートで、新規パッケージではない）、`tokio` の feature に `sync`
（`watch`）と `rt`（`spawn`）を追加（新規クレートなし）。`tests-e2e/Cargo.toml` も同系列へ揃えた。

計測条件: macOS arm64、rustc 1.98.1、cargo-geiger 0.13.0。比較対象は `origin/main`（`ebf0be1`）と本ブランチ。
`Cargo.lock` は `.gitignore` 対象のため、両者に同一のベースライン lock（0.17.2）を与え、本ブランチは
`webrtc` の変更に必要な分だけ cargo に更新させた（lock の差分は下記）。geiger は 3 回実行して全回同一値だった
（非決定的な場合に備えた再実行で、今回は揺れなし）。

### 依存クレート数

`bash scripts/dep-impact.sh`（`plugin-webrtc` が workspace メンバーのため 3 構成すべてに webrtc 系が計上される
既知の制約あり。TASK-8.1 エントリ参照）:

| feature 構成 | 変更前（`ebf0be1`） | 変更後 |
|---|---|---|
| --no-default-features | 278 | 241 |
| default | 278 | 241 |
| --all-features | 280 | 246 |

`webrtc` feature 単体の実インパクト（`cargo tree -e normal --prefix none -p fandhe-backend-core <feature>` の
クレート名重複除去、workspace メンバー除外。`dep-impact.sh` の `count_deps` と同じ数え方）:

| 構成 | 変更前 | 変更後 |
|---|---|---|
| `--no-default-features` | 8 | 8 |
| `--features webrtc` | 204 | 161 |
| `--features webrtc-proxy` | 8 | 8 |
| `--all-features` | 265 | 226 |

feature 無効時（`--no-default-features` / `webrtc-proxy` のみ）の増分は 0 のまま。webrtc / rtc 系クレートは
どちらも 0 件（`cargo tree ... | awk '{print $1}' | grep -cE '^(webrtc|rtc)(-|$)'`）。

指標の注意: TASK-8.4 エントリの「webrtc 系依存 23 件」は `cargo tree | grep -c webrtc`（名前に `webrtc` を含む
行数）で、0.21 系では依存の大半が `rtc` と `rtc-*`（`webrtc` を含まない名前）へ再編されたため、同じ式の値は
23 → 2（`webrtc` 本体と `fandhe-backend-plugin-webrtc` のみ）に「縮小」して見えるが、実体の縮小ではない。
`scripts/accept/webrtc-accept.sh` の計数は `webrtc|^rtc` を数える形に直した。クレート名が `webrtc` /
`webrtc-*` / `rtc` / `rtc-*` のものを数えると 8（`webrtc` + `webrtc-*` 7）→ 17（`webrtc` + `rtc` +
`rtc-*` 15）で、総数が減ったのは `p256` / `p384` / `crypto-bigint` / `curve25519-dalek` / `aes-gcm` /
`parking_lot` 系などの暗号・同期プリミティブ群が抜けたことによる。

`Cargo.lock` の差分（本ブランチのパッケージ集合）: 58 件減（`crypto-bigint` / `dtls` / `p256` / `p384` /
`elliptic-curve` / `interceptor` / `webrtc-ice` / `webrtc-sctp` / `webrtc-srtp` / `webrtc-util` / `stun` /
`turn` / `rtp` / `rtcp` / `sdp` / `parking_lot` など）、25 件増（`rtc` と `rtc-*` 15 件、`async-broadcast` /
`async-channel` / `event-listener` / `quinn-udp` / `sansio` など）。共有クレートで版が動いたのは
`rcgen`（0.13 → 0.14）・`x509-parser` / `asn1-rs` / `der-parser` / `oid-registry` / `pem` / `yasna` /
`base64`（複数版の併存）・`nix`・`memoffset`・`socket2`（0.5.10 が消えて 0.6.5 に一本化）で、`tokio` / `bytes` /
`hyper` 系は動いていない。`cargo tree -i crypto-bigint` は「did not match any packages」（グラフに無い）。

### リリースバイナリサイズ

`cargo build --release -p fandhe-backend-core --example minimal --no-default-features` と
`--example webrtc_nfr6 --features webrtc`（TASK-8.4 エントリと同じ組）:

| バイナリ | 構成 | 変更前 (bytes) | 変更後 (bytes) |
|---|---|---|---|
| `examples/minimal` | `--no-default-features`（webrtc 無効） | 981,040 | 981,040 |
| `examples/webrtc_nfr6` | `--features webrtc` | 8,462,608 | 5,775,888 |

比率は約 8.63 倍 → 約 5.89 倍（TASK-8.4 時点は約 11.08 倍。ベースライン側が育ったため比は下がっている。
同じ式での比較は今回の 2 値）。webrtc 無効の `minimal` は完全に同値で、pay-for-what-you-use は保たれている。
workspace の bin（`dep-impact.sh`）は `axum-ref` 1,289,920 → 1,272,992、`ws-load-client` 976,416 → 959,856 で、
webrtc に依存しない bin だが、workspace 内の feature 統合の差で小さくなった（変更前は `dtls`（webrtc 0.17.2）が
`tokio` の `parking_lot` feature を有効にしており、その分が `axum-ref` 等にも載っていた。0.21 系は有効にしない）。

### unsafe 件数

`cargo geiger --output-format Ascii --manifest-path "$(pwd)/crates/core/Cargo.toml" <feature>` の合計行
（列は Functions / Expressions / Impls / Traits / Methods の used/total）:

| 構成 | 変更前 | 変更後 |
|---|---|---|
| `--no-default-features` | 105/220 5537/9132 127/176 4/4 225/484 | 同左 |
| `--features webrtc` | 245/591 21029/34022 620/726 83/87 844/1307 | 194/460 16269/26159 481/601 38/42 633/1037 |

Functions（used）の増分は 140（105 → 245）から 89（105 → 194）に減った（同一ラン内の比較。2026-07 の
69/170 はリポジトリ側が育つ前の値なので直接比較しない）。自コード（`crates/plugin-webrtc`）の `unsafe` は
0 件のまま（`scripts/unsafe-triage.sh`、`scripts/accept/webrtc-accept.sh` 基準 B）。

### cargo audit / cargo deny

- 変更前（`ebf0be1`、lock = 0.17.2）: `bash scripts/dep-audit.sh` は終了コード 1。
  `RUSTSEC-2026-0387 | crypto-bigint | 0.5.5 | >=0.7.6`（自動更新提案 1 件）を検知（再現確認）
- 変更後（本ブランチ、コピーした lock）: 終了コード 0（`advisories ok, bans ok, licenses ok, sources ok`、
  自動更新提案 0・要エスカレーション 0・情報 0）
- 変更後（`Cargo.lock` を外して `cargo generate-lockfile` から解決する CI と同じ形）: 終了コード 0、
  解決結果は `webrtc 0.21.1`・`crypto-bigint` なし、判定は上と同じ

### 挙動の変化（性能・テスト時間への影響）

NFR-6（無関係パスへの RPS・レイテンシ）は本変更では再計測していない（専有計測環境が要る。
`benches/webrtc-nfr6-bench.sh`）。TASK-8.4 の「RPS 比 94〜95%」は 0.17 系・バイナリ約 11 倍の値で、
今回バイナリが約 5.9 倍に縮んだため再計測の余地がある（`docs/acceptance/req8-webrtc-attack-surface.md` の
2026-10-26 節に記録）。テスト時間（macOS 開発機の実測）:
`peer_connection_slot_is_released_after_close_allowing_reuse` は約 30 秒（nextest で 30.1 秒。
クライアントが接続確立を待たずに `close()` するため、サーバは相手消失を `Failed`（約 29.5 秒）で
検知して枠を解放する。`.config/nextest.toml` の 240 秒枠内）、
`drain_for_shutdown_rejects_subsequent_activation` は約 31 秒（`Failed` を待つ旧形で 3 回計測、
いずれも 30.9 秒前後。内部 deadline 30 秒に接近）→ 約 4 秒（nextest で 3.6 秒。拒否された接続は
`Connecting` → `Failed` まで約 30 秒（実測 30.3 秒）かかるため、その遷移を待たない形に変更）。

UDP バインド既定の変化（実測）: 0.17 系の既定は IPv4 / IPv6 の両方の候補を集めていた
（`webrtc-0.17.2/src/ice_transport/ice_gatherer.rs` → `webrtc-ice-0.17.2/src/network_type/mod.rs` の
`supported_network_types`）。0.21 の既定 `["0.0.0.0:0"]` は IPv4 のみで、IPv6 の ULA を持つ macOS 開発機で
候補は IPv4 の 2 件だけだった。`["0.0.0.0:0", "[::]:0"]` を明示すると IPv6 の候補が加わり、バインドできない
アドレス（`[2001:db8::1]:0`）が混じっても webrtc 側でスキップされ、1 つでもバインドできれば接続を生成できた
（`handler::tests::default_udp_bind_gathers_no_ipv6_candidates` /
`ipv6_wildcard_alongside_ipv4_builds_even_if_an_address_cannot_be_bound`）。IPv6 自体が無いホストでの実行は
未実測（上のスキップ挙動から、IPv4 側がバインドできれば生成できる見込み）。

## 2026-10-16 — `crates/plugin-csrf` の公開準備（イシュー #832、`publish = false` 解除と pay-for-what-you-use の確認）

`fandhe-backend-plugin-csrf` の暫定 `publish = false` を解除し、公開対象を 15 クレートとした
（初公開は 0.5.0）。依存の追加・変更はなく、`Cargo.lock` に差分はない。REQ-17 受け入れ基準 4
（登録しない構成で依存ツリー・バイナリへの増加が 0 件）の確認結果を記録する。

計測コマンド: `bash scripts/dep-impact.sh`（本ブランチ、cargo-geiger 未導入）

| feature 構成 | 依存クレート数（workspace メンバー除外） |
|---|---|
| --no-default-features | 281 |
| default | 281 |
| --all-features | 283 |

直前エントリ（#825）・plugin-jwt 公開準備時点と同値で、増分は 0。

`cargo tree -e normal --prefix none` の確認結果（`grep -c '^fandhe-backend-plugin-csrf '`）:

- `-p fandhe-backend-core` / `http` / `routes` / `plugin-jwt` / `plugin-hub-wiring`:
  `--no-default-features`・既定・`--all-features` のすべてで 0 件
- 他の各 plugin（websocket / graphql / openapi / webrtc / webrtc-proxy / tracing / cors /
  compression / static、`--all-features`）: 0 件
- `templates/app`（standalone workspace）: 0 件
- `-p fandhe-backend-plugin-csrf` の依存: `fandhe-backend-core` / `http`（および core 経由の
  `routes`）と、それらが既に引く `tokio` / `bytes` / `libc` / `memchr` / `mio` /
  `pin-project-lite` / `rustc-hash` / `socket2` だけ。新規パッケージ 0
- バイナリ: plugin-csrf に依存しない `cargo build --release -p fandhe-backend-core --example
  minimal --all-features`（10,015,592 bytes）に対し `strings` で `fandhe_backend_plugin_csrf` を
  検索して 0 件。本変更は production コードを変更しないため、既存バイナリのサイズは変わらない
- `unsafe` の追加: なし（`#![forbid(unsafe_code)]`。`scripts/unsafe-baseline.json` に
  `plugin-csrf` を 0 件で明示した。cargo-geiger は未導入のため `scripts/unsafe-triage.sh` の
  ベースライン照合で確認）

## 2026-10-16 — `crates/plugin-csrf` の新設（イシュー #825、CSRF 検査ゲート、REQ-17）

`fandhe-backend-plugin-csrf` を新設した。`RequestGate` 実装のため `fandhe-backend-core` /
`fandhe-backend-http` に依存する（workspace 内クレートのみ。plugin → core の一方向で、core から
本クレートへの辺は作らない）。暫定で `publish = false`（公開準備・文書追随は #832）。

計測コマンド: `bash scripts/dep-impact.sh`（本ブランチ、cargo-geiger 未導入）

| feature 構成 | 依存クレート数（workspace メンバー除外） |
|---|---|
| --no-default-features | 281 |
| default | 281 |
| --all-features | 283 |

直前エントリ（plugin-jwt 公開準備時点）と同値で、増分はない。

`cargo tree -e normal --prefix none` の確認結果（`grep -c '^fandhe-backend-plugin-csrf '`）:

- `-p fandhe-backend-core`: `--no-default-features`・既定・`--all-features` のすべてで 0 件
- `fandhe-backend-http` / `routes` / `plugin-jwt` / `plugin-hub-wiring`: 0 件
- `-p fandhe-backend-plugin-csrf` の推移依存は core / http / routes と、それらが既に持つ
  `bytes` / `libc` / `memchr` / `mio` / `pin-project-lite` / `rustc-hash` / `socket2` のみ
  （csrf 固有の外部依存なし）
- 新規パッケージ: 0（外部 crate・版の追加なし）
- `unsafe` の追加: なし（`#![forbid(unsafe_code)]`。`cargo-geiger` 未導入のため機械計測は未実施）
- リリースバイナリサイズ: 既存 bin（axum-ref 1405480 / ws-load-client 1044600 bytes）は
  csrf に依存しないため影響なし
- core 利用者への影響: なし（`crates/core` の feature に未配線）

dev-dependencies の追加（イシュー #826、受け入れテスト用）: `crates/plugin-csrf/Cargo.toml` の
`[dev-dependencies]` に `tokio`（`default-features = false`、feature は `macros` /
`rt-multi-thread` / `io-util`）と `fandhe-backend-routes`（workspace 内、`Handler` 実装に要る
`HandlerFuture` のため）を追加した。`tokio` は既に workspace の core / 各 plugin が同じ 1.x で
解決済みで、`Cargo.lock` に新規パッケージは増えない（依存クレート数の増分 0）。いずれも
`[dev-dependencies]` のため本クレートの通常依存（公開時の依存宣言）には増えず、リリース
バイナリにも影響しない（`tokio` / `routes` は core 経由の既存の推移依存として元々解決される）。

## 2026-10-15 — `crates/plugin-jwt` の公開準備（イシュー #822、`publish = false` 解除と pay-for-what-you-use の確認）

`fandhe-backend-plugin-jwt` の暫定 `publish = false` を解除し、公開対象を 14 クレートとした
（初公開は 0.5.0）。依存の追加・変更はなく、`Cargo.lock` に差分はない。REQ-16 受け入れ基準 4
（使わない構成に plugin-jwt とその依存が現れない）の確認結果を記録する。

計測コマンド: `bash scripts/dep-impact.sh`（本ブランチ、cargo-geiger 未導入）

| feature 構成 | 依存クレート数（workspace メンバー除外） |
|---|---|
| --no-default-features | 281 |
| default | 281 |
| --all-features | 283 |

`cargo tree -e normal --prefix none` の確認結果（`grep -c '^fandhe-backend-plugin-jwt '`）:

- `-p fandhe-backend-core`: `--no-default-features`・既定・`--all-features` のすべてで 0 件
- `-p fandhe-backend-core` の `ring` / `base64`: `--no-default-features`・既定で 0 件。
  `--all-features` では `ring` が現れるが、`cargo tree -i ring` の経路は
  `webrtc` → `fandhe-backend-plugin-webrtc` 経由であり plugin-jwt 経由ではない
- `fandhe-backend-http` / `routes` と、hub-wiring 以外の各 plugin（websocket / graphql /
  openapi / webrtc / webrtc-proxy / tracing / cors / compression / static、`--all-features`）: 0 件
- `templates/app`（standalone workspace）: 0 件
- `fandhe-backend-plugin-hub-wiring`: 1 件（hub-wiring を使う構成でのみ入る。設計どおり）
- 新規パッケージ: 0（`Cargo.lock` の差分なし）
- `unsafe` の追加: なし（`#![forbid(unsafe_code)]`。`scripts/unsafe-baseline.json` に
  `plugin-jwt` を 0 件で明示した）

## 2026-10-15 — `crates/plugin-hub-wiring` が `plugin-jwt` へ依存（イシュー #820、JWT 検証部の移管）

JWT/JWKS の検証を `fandhe-backend-plugin-jwt` へ一本化したため、
`crates/plugin-hub-wiring/Cargo.toml` の `[dependencies]` から `ring` / `base64` を外し
（`[dev-dependencies]` へ移動。テストのトークン署名と JWKS 組み立てにのみ使う）、
`fandhe-backend-plugin-jwt` を追加した。`serde` / `serde_json` は `{ workspace = true }` に
切り替えた（版は workspace 共有）。

計測コマンド: `bash scripts/dep-impact.sh`（本ブランチ、cargo-geiger 未導入）

| feature 構成 | 依存クレート数（workspace メンバー除外） |
|---|---|
| --no-default-features | 281 |
| default | 281 |
| --all-features | 283 |

- 新規パッケージ: 0（workspace 内クレートの追加のみで、`Cargo.lock` に新しい外部 crate・版はない。`ring` / `base64` は `plugin-jwt` が引き続き保有）
- plugin → plugin 依存の追加: `scripts/dep-direction-check.sh` に明示した唯一の例外
- `unsafe` の追加: なし（`cargo-geiger` 未導入のため未計測。本クレートは暗号処理を持たず、`unsafe` を追加していない）
- core 利用者への影響: なし（`hub-wiring` は `crates/core` の feature に未配線）

## 2026-10-15 — `crates/plugin-jwt` に core / http を追加（イシュー #816、RequestGate 実装）

`RequestGate` 実装 `JwtGate` のため `crates/plugin-jwt/Cargo.toml` の `[dependencies]` に
`fandhe-backend-core`・`fandhe-backend-http`（いずれも `{ workspace = true }`）を、
`[dev-dependencies]` に `tokio`（`macros`・`rt-multi-thread`・`io-util`）と
`fandhe-backend-routes` を追加した（統合テストが `handle_connection` を駆動するため。
hub-wiring と同一構成）。

- 新規パッケージ: 0（`Cargo.lock` に新しい crate・版はない。tokio も既存）
- `unsafe` の追加: なし（`#![forbid(unsafe_code)]` 維持）
- 依存の向き: plugin → core の一方向。`cargo tree -p fandhe-backend-core -e normal` に
  `plugin-jwt` は現れない（core 利用者への影響なし）

## 2026-10-15 — `crates/plugin-jwt` に `ring` を追加（イシュー #815、トークン検証）

RS256・ES256 の署名検証のため `crates/plugin-jwt/Cargo.toml` の `[dependencies]` に
`ring`（`{ workspace = true }`、版は workspace 共有の 0.17.14）を追加した。#814 の記録が
「ring は #815 で追加する」と後送りしていた分。

- 新規パッケージ: 0（`ring` とその推移依存は hub-wiring 経由で workspace の依存ツリーに既存）
- `unsafe` の追加: なし（本クレートは `#![forbid(unsafe_code)]`。ring 内部の unsafe は既存分）
- core 利用者への影響: なし（`plugin-jwt` は `crates/core` の feature に未配線で、
  `cargo tree -p fandhe-backend-core -e normal` に現れない）

## 2026-10-15 — `crates/plugin-jwt` の依存追加（イシュー #814、JWKS 鍵集合）

JWKS の解析のため `crates/plugin-jwt/Cargo.toml` の `[dependencies]` に `base64` /
`serde` / `serde_json` を追加した。版は `plugin-hub-wiring` と同一の
`[workspace.dependencies]` を共有する（`{ workspace = true }`）。

### pay-for-what-you-use への影響

新しい crate・版の増分はゼロ（3 つとも既存の解決済み依存）。`unsafe` の追加なし。
`plugin-jwt` は `crates/core` の feature に未配線のため、core 利用者の依存ツリー・
バイナリには影響しない。署名検証用の `ring` は #815 で追加する。

## 2026-09-25 — `crates/plugin-websocket` の `tokio` feature へ `sync` を追加（イシュー #670、`WsSender` 内部配線）

`crate::handler::WsSender`（サーバー起点で任意タイミングに WebSocket メッセージを push
するための送信ハンドル、親 #669）が `crate::session::run_session` の受信ループへ合流する
ための bounded mpsc（`tokio::sync::mpsc`）に用いるため、`crates/plugin-websocket/Cargo.toml`
の `[dependencies].tokio.features` へ `sync` を追加した（`io-util` / `time` / `sync` の
3 つ。従来は `[dev-dependencies]` にのみ `sync` を追加していた（`tests/cancellation.rs` が
キャンセルトリガに `tokio::sync::oneshot` を使うため）が、本体側で既に有効化されるため
`[dev-dependencies]` 側の重複指定は削除した）。

### pay-for-what-you-use への影響

`cargo tree -p fandhe-backend-plugin-websocket -e no-dev`（変更前後）は完全に一致し、
**新規クレートの増分はゼロ**（`tokio` は `sync` 有効化前から既にワークスペース依存として
解決済みで、`sync` は `tokio` 内蔵の feature フラグに過ぎないため）。`websocket` feature
無効時に本クレート自体がコア（`fandhe-backend-core`）の依存グラフから除外される既存契約
（`cargo build -p fandhe-backend-core --no-default-features` で確認）にも影響しない。

### unsafe 件数

追加コードに `unsafe` なし（`WsSender` / `WsSendError` / `run_session` の合流ロジックは
すべて安全な Rust のみで構成、`race2` は `crate::race_cancel` と同型の
`std::future::poll_fn` + `std::pin::pin!` ベース）。

## 2026-08-26 — `benches/refs`（standalone workspace）に actix-web / Rocket 参照実装を新規追加（他フレームワーク横並び比較、PR #651 codex-review 指摘 P1 対応）

`benches/refs`（`benches/microbench` と同パターンの standalone workspace、root `Cargo.toml`
の `[workspace] exclude` 登録済み）に、`benches/bench-compare.sh` の計測対象として
actix-web 4.15.0（`actix-ref`）・Rocket 0.5.1（`rocket-ref`）の参照実装を追加した。
直接依存は `actix-web = "4"`・`rocket = { version = "0.5", features = ["json"] }`・
`serde = { version = "1", features = ["derive"] }`（両クレート）。依存版は
`benches/refs/Cargo.lock`（コミット対象）で固定する。

### 採否根拠

- **actix-web / Rocket**: 記事・対外説明で求められる「axum 以外の主要 Rust Web
  フレームワークとの横並び実測」を、`crates/axum-ref` と同一の 4 エンドポイント・
  同一 body スキーマ・同一 `lto = true` で再現可能にするため。比較は「フレームワーク
  既定構成どうし」を原則とし、feature の削減（actix-web の `http2` / `compress-*` 等）は
  行わない（比較条件を変えないため。`benches/README.md`「bench-compare.sh」節）
- **serde**: レスポンス body（`UserResponse` / `EchoBody` / `ErrorBody`）の derive に使用。
  axum-ref と同一の直接依存
- 受け入れ判定（`bench-accept.sh`、REQ-1 / NFR-1 / NFR-2）の baseline は axum-ref のままで
  変更しない。本 workspace は情報提供目的の比較専用で、CI ゲートを持たない

### pay-for-what-you-use への影響

root workspace の `cargo metadata --no-deps`（16 パッケージ）・`cargo tree`
（`grep -c 'actix\|rocket'` = 0）・`cargo geiger`（root 起点）のいずれにも現れず、
公開 13 クレートの依存グラフ・バイナリサイズには**影響しない**。

### 依存クレート数（workspace メンバー除外・`cargo tree -e normal`・union）

| バイナリ | 依存クレート数 | 参考: axum-ref（root） |
|---|---|---|
| actix-ref（actix-web 4.15.0、既定 feature） | 134 | 49 |
| rocket-ref（Rocket 0.5.1 + `json`） | 110 | 49 |
| 両者 union（`benches/refs` 全体） | 187 | — |

`cargo deny` の `bans` は重複版 8 件（`http` 0.2/1.x、`cookie`、`rand`、`rand_core`、
`getrandom`、`socket2`、`syn`、`atomic`）を warn 検出。actix-web（hyper 非依存・
`http` 0.2 系）と Rocket（hyper 0.14・`http` 0.2 系）+ `serde` 側の `http` 1.x 混在に
よるもので、計測専用のため root と同じ `multiple-versions = "warn"` で許容する。

### リリースバイナリサイズ（`lto = true`、macOS arm64、2026-08-26）

| バイナリ | サイズ | 参考: axum-ref / core-bench |
|---|---|---|
| actix-ref | 4,118,848 B | 1,229,584 B / 957,088 B |
| rocket-ref | 3,728,464 B | 同上 |

（計測値の全体は `benches/reports/multi-framework-compare-2026-08.md`）

### unsafe 件数（`cargo geiger --output-format Ratio`、2026-08-26）

- `actix-ref` 自体: unsafe 0（Functions 6/6・Expressions 44/44 が safe）
- `rocket-ref` 自体: unsafe 0（Functions 6/6・Expressions 42/42 が safe）
- 推移依存には unsafe を含むクレートがある（例: `bytes` 1.12.1 Expressions 1694/2520 safe、
  `rocket` 0.5.1 8740/8758 safe）。フレームワーク本体の unsafe であり本リポジトリの
  制御外。公開クレートの `unsafe` 集計（`scripts/unsafe-triage.sh`）には影響しない

### ライセンス（`cargo deny check licenses`）

root `deny.toml` の許可リストに対し、`foldhash` 0.2.0（actix-http の推移依存、**Zlib**）
1 件が不許可となる。Zlib は OSI 承認・FSF Free/Libre 済みの寛容ライセンスで
コピーレフト条項を持たないため、**`benches/refs/deny.toml`（本 workspace 専用設定）で
許可**した。root の許可リストには追加しない（公開クレートの依存グラフに Zlib は
現れないため、許可範囲を広げない）。

### 既知脆弱性（`cargo audit` / `cargo deny check advisories`）

**RUSTSEC-2026-0258**（h2 0.3.27「unbounded empty DATA frames」、HTTP/2 の DoS、
修正版 h2 ≥ 0.4.16）を 1 件検出。推移経路は actix-web 4.15 → actix-http 3.13（`http2`
feature、既定 ON、`h2` は optional）→ h2 0.3、および Rocket 0.5.1 → rocket_http →
hyper 0.14.32 → h2 0.3。修正版は hyper 1.x / actix-http 4 系が前提で、現行安定版の
actix-web 4 / Rocket 0.5 では取り込めない。

**本 workspace に限り受容**（`benches/refs/deny.toml` の `[advisories] ignore` に理由付きで
登録。root `deny.toml` の `ignore = []` は変更しない）。根拠:

1. 両バイナリは既定でループバック（127.0.0.1）にのみバインドし外部公開しない
2. actix-web・Rocket とも HTTP/2 は TLS + ALPN 経由でのみ有効化され、平文 TCP（h2c）では
   h2 のコードパスに到達しない。本 workspace は TLS を構成せず、負荷生成（oha）も
   HTTP/1.1 のため、脆弱なフレーム処理は実行されない
3. actix-web の `http2` feature を外す構成変更は「既定構成どうし」の比較条件を変えるため
   行わない（Rocket 側は hyper の `http2` が非 optional で外せない）

再検討トリガ: actix-web 5 系 / Rocket 0.6 系（hyper 1.x）の安定版公開時に依存を更新して
ignore を外す。

### 検証コマンド

```
$ cargo build --release --locked --manifest-path benches/refs/Cargo.toml
$ cargo deny --manifest-path benches/refs/Cargo.toml check --config benches/refs/deny.toml
advisories ok, bans ok, licenses ok, sources ok
$ cargo tree --manifest-path Cargo.toml | grep -c 'actix\|rocket'
0
```

## 2026-08-12 — `benches/microbench`（standalone crate）に `serde_json` / `stats_alloc` を新規追加（決定的マイクロベンチ、イシュー #615、PR #619 codex-review 指摘 P1 対応）

`benches/microbench`（`crates/http/fuzz`・`plugin-webrtc/tests-e2e` と同パターンの
standalone crate、空 `[workspace]` テーブル + root `Cargo.toml` の `[workspace]
exclude` 登録）に、決定的マイクロベンチ本体（per-request alloc カウンタ）の実装に
必要な `serde_json`（ベースライン JSON の読み書き）・`stats_alloc`（カウンティング
`#[global_allocator]`）を新規外部依存として追加した。方式選定の経緯・不採用案
（iai-callgrind 見送り理由）は `docs/design/deterministic-microbench.md` 参照。

### 採否根拠

- **`stats_alloc`**: `crates/http/tests/alloc_count.rs`（PR #602 レビュー指摘 P0
  対応、上記エントリ参照）で採用済みの計測専用依存と同一。`GlobalAlloc` トレイト
  実装が `stats_alloc` 内に閉じるため、本クレートは `#![forbid(unsafe_code)]` を
  維持したまま alloc カウンタを持てる（自前の `unsafe impl GlobalAlloc` を書かない）。
- **`serde_json`**: ベースライン（`baseline.json`）の読み書き・stdout への JSON
  レポート出力に使用。フォーマットは決定的（`BTreeMap` によるキー順固定 + 手動
  シリアライズ）にし、`serde_json::Value` の走査のみに用途を限定する
  （`serde_json::from_str`/`to_string_pretty` 相当の薄い利用に留め、derive マクロ
  経由の構造体シリアライズは使わない）。

### pay-for-what-you-use への影響

`benches/microbench` は root workspace の `[workspace] exclude` 対象の standalone
crate であるため、`cargo metadata` / `cargo tree` / `cargo geiger`（root 起点）の
いずれにも一切現れない。公開 13 クレートの依存グラフ・バイナリサイズには**影響
しない**（CLAUDE.md の `benches/microbench/` 節・`.claude/rules/pay-for-what-you-use.md`
の対象外）。

```
$ cd benches/microbench && cargo tree -e normal
fandhe-backend-microbench v0.0.0 (.../benches/microbench)
├── fandhe-backend-http v0.3.0 (.../crates/http)
│   ├── memchr v2.8.3
│   └── tokio v1.53.1
│       ├── bytes v1.12.1
│       └── pin-project-lite v0.2.17
├── fandhe-backend-routes v0.3.0 (.../crates/routes)
│   ├── fandhe-backend-http v0.3.0 (.../crates/http) (*)
│   └── rustc-hash v2.1.3
├── serde_json v1.0.151
│   ├── itoa v1.0.18
│   ├── memchr v2.8.3
│   ├── serde_core v1.0.229
│   └── zmij v1.0.23
└── stats_alloc v0.1.10
```

`serde_json` / `stats_alloc` それぞれの推移依存は上記のとおり（`serde_json` は
`itoa` / `memchr`（既存の `fandhe-backend-http` 依存へ統一解決）/ `serde_core` /
`zmij` の 4 件、`stats_alloc` は推移依存 0 件）。いずれも standalone workspace の
`Cargo.lock`（本クレート限定）にのみ現れ、root workspace の依存解決には影響しない。

### unsafe 件数

`cargo geiger`（`benches/microbench` 起点、standalone workspace、2026-08-12 実測）:

```
Functions  Expressions  Impls  Traits  Methods  Dependency

0/0        0/0          0/0    0/0     0/0      :) fandhe-backend-microbench 0.0.0
0/0        0/0          0/0    0/0     0/0      ?  ├── fandhe-backend-http 0.3.0
34/48      1992/2440    2/2    0/0     110/148  !  │   ├── memchr 2.8.3
8/30       144/3011     14/119 1/3     8/139    !  │   └── tokio 1.53.1
40/40      780/826      12/14  1/1     16/20    !  │       ├── bytes 1.12.1
0/0        11/191       0/0    0/0     2/2      !  │       └── pin-project-lite 0.2.17
0/0        0/0          0/0    0/0     0/0      ?  ├── fandhe-backend-routes 0.3.0
0/0        0/0          0/0    0/0     0/0      ?  │   ├── fandhe-backend-http 0.3.0
0/0        0/0          0/0    0/0     0/0      ?  │   └── rustc-hash 2.1.3
0/0        75/80        0/0    0/0     0/1      !  ├── serde_json 1.0.151
1/1        145/145      0/0    0/0     0/0      !  │   ├── itoa 1.0.18
34/48      1992/2440    2/2    0/0     110/148  !  │   ├── memchr 2.8.3
0/0        5/5          0/0    0/0     0/0      !  │   ├── serde_core 1.0.229
3/3        620/620      0/0    0/0     6/6      !  │   └── zmij 1.0.23
0/0        56/56        2/2    0/0     8/8      !  └── stats_alloc 0.1.10

86/122     3828/7374    30/137 2/4     150/324
```

`fandhe-backend-microbench` 自体は `:) `（`#![forbid(unsafe_code)]` 宣言・unsafe
使用 0 件）。新規追加の `stats_alloc`（56/56 expressions、`crates/http` の既存
dev-dependency と同一根拠で許容）・`serde_json`（75/80 expressions、`itoa` /
`memchr` / `serde_core` / `zmij` の推移依存込み）の unsafe は、いずれも root
workspace の公開 13 クレート向け `unsafe` 集計（`cargo geiger`、`crates/core`
起点）には計上されない（standalone crate のため）。CI の `pay-for-what-you-use`
検証・`unsafe` 追加トリアージも root workspace 起点のため対象外のまま。

## 2026-08-11 — `crates/http` に `stats_alloc`（dev-dependency）を追加（`tests/alloc_count.rs` の unsafe 除去、PR #602 レビュー指摘 P0 対応、イシュー #591）

`crates/http/tests/alloc_count.rs`（`parse_request_head` の 1 リクエストあたり
alloc 回数が N 非依存の定数であることを固定する常設テスト）が自前で実装していた
`unsafe impl GlobalAlloc`（workspace lint `unsafe_code = "warn"` を `#![allow(unsafe_code)]`
で緩めていた、`scripts/unsafe-baseline.json` の `http` を 0→8/0→1 へ増やす原因だった）を、
`GlobalAlloc` を実装済みの計測専用 crate `stats_alloc`（外部依存ゼロ・`unsafe` 実装は
crate 内部に閉じる）へ置き換えた。本クレート自体には `unsafe` を一切導入せず、
`scripts/unsafe-triage.sh --update-baseline` で `http` のベースラインを 0/0 へ戻した。

### 依存情報（pay-for-what-you-use）

`[dev-dependencies]`（テスト専用、release バイナリ・`cargo tree -e normal` には
現れない）に `stats_alloc = "0.1.10"` を追加した。

```
$ cargo tree -p fandhe-backend-http -e dev
fandhe-backend-http v0.3.0
[dev-dependencies]
├── stats_alloc v0.1.10
└── tokio v1.53.1
    ...
```

`stats_alloc` 自体の推移依存は 0 件。`-e normal` フィルタでの依存グラフ
（`memchr` + `tokio` の 2 件、下記エントリ参照）に変化はなく、通常依存
（release ビルド対象）への影響はない。

## 2026-08-11 — `crates/http` に `memchr` を追加（`find_subslice` のヘッド終端探索を memmem ベースへ変更、イシュー #586）

リクエストヘッド終端（`\r\n\r\n`）・ヘッダ行区切り（`\r\n`）探索を担う `find_subslice`
（素朴な `windows().position()` の線形走査）を `memchr::memmem::find`（SIMD 最適化された
Two-Way 法）へ置き換えた。大ヘッダ・バッファ分割着弾時（`read_request` が Incomplete
のたびに先頭から再走査する）の探索コストを削減する狙い。シグネチャ
（`pub(crate) fn find_subslice(&[u8], &[u8]) -> Option<usize>`）・空 needle 時 `None`
を返す契約は不変。

### 依存情報（pay-for-what-you-use）

`crates/http` の外部 crates.io 依存に `memchr = { version = "2.8", default-features =
false }` を追加した（既存の `tokio` のみの構成に 1 件追加。「tokio が唯一の必須実行時
依存」というクレート不変条件は崩れ、Cargo.toml のコメントを「tokio + memchr の 2 件」へ
更新済み）。`memchr` は既に workspace 依存ツリーに存在する v2.8.3
（axum-ref / plugin-graphql / plugin-webrtc / plugin-websocket 経由）へ統一解決され、
バージョン解決上の新規エントリは増えない。

```
$ cargo tree -p fandhe-backend-http -e normal
fandhe-backend-http v0.3.0
├── memchr v2.8.3
└── tokio v1.53.1
    ├── bytes v1.12.1
    └── pin-project-lite v0.2.17
```

`memchr` 自体の推移依存は 0 件（`default-features = false` により no_std・alloc 不要な
`memmem::find` のみを使用。`tokio` は既存の `fandhe-backend-http` の必須依存であり本
変更による増分ではない）。

### unsafe 件数

`cargo geiger`（`crates/core` 起点、2026-08-11 実測）:

```
Functions  Expressions  Impls  Traits  Methods  Dependency

0/0        0/0          0/0    0/0     0/0      ?  fandhe-backend-core 0.3.0
0/0        0/0          0/0    0/0     0/0      ?  ├── fandhe-backend-http 0.3.0
34/48      1992/2440    2/2    0/0     110/148  !  │   ├── memchr 2.8.3
25/30      2154/3011    103/119 3/3     103/139  !  │   └── tokio 1.53.1
...(tokio 系、変更前から存在する既存依存)...
```

`fandhe-backend-http` 本体の unsafe は 0 件のまま（`scripts/unsafe-triage.sh` の
workspace ベースラインは不変、"baseline から変化なし" で確認済み）。`memchr` は内部に
SIMD intrinsics 由来の unsafe（34/48 関数・1992/2440 式）を持つが、これは既存
workspace 依存ツリーに既に存在していた依存側 unsafe であり、本変更が新規に持ち込む
ものではない。`cargo audit` / `cargo deny check`（`scripts/dep-audit.sh`）は全 feature
構成で PASS（advisories ok, bans ok, licenses ok, sources ok）。ライセンスは
`Unlicense OR MIT`（`memchr` の SPDX OR 式）で `deny.toml` の既存 allowlist（MIT 含む）
が充足するため `deny.toml` 変更は不要だった。

### トレードオフ

- `crates/http` の「tokio が唯一の必須実行時依存」という不変条件が崩れる
  （Cargo.toml のコメントで明記済み）
- 最小コア構成（`fandhe-backend-core` default）の依存クレート数が +0（既に workspace
  ツリーに存在していたバージョンへ統一解決されるため、`cargo tree` の union 件数
  （`scripts/dep-impact.sh` の「依存クレート数」表）には現れない）

### 検証コマンド

```
cargo tree -p fandhe-backend-http -e normal
cargo geiger -p fandhe-backend-core
bash scripts/dep-audit.sh
bash scripts/unsafe-triage.sh
```

## 2026-08-11 — `crates/routes` に `rustc-hash` を追加（静的ルート lookup 借用キー化 + FxHash 化、イシュー #583）

静的ルート照合の既定ハッシャ（SipHash 1-3）を FxHash（`rustc-hash` 2 系）へ差し替え、
`routes` フィールドを `HashMap<(String, String), _>` から `FxHashMap<Box<str>, FxHashMap<Box<str>, _>>`
（path → method のネスト map）へ変更した。これにより静的ルート照合が `&str` の借用キー
2 段照合となり、リクエストごとの `String` 確保（旧実装は `(method.clone(), path.to_string())`
で 2 個）が発生しなくなる。副次効果として 405 応答の `Allow` 集約が「全登録静的ルート
キーの線形走査」から「対象パスの inner map 参照」（`O(登録 method 数)`）へ縮小した。

### 依存情報（pay-for-what-you-use）

`crates/routes` の外部 crates.io 依存に `rustc-hash = "2"` を追加した（既存の
`fandhe-backend-http` のみの構成に 1 件追加）。`rustc-hash` は既定構成（`std` feature
のみ）で推移依存ゼロの純 Rust 実装。

```
$ cargo tree -p fandhe-backend-routes -e normal
fandhe-backend-routes v0.3.0
├── fandhe-backend-http v0.3.0
│   └── tokio v1.53.1
│       ├── bytes v1.12.1
│       └── pin-project-lite v0.2.17
└── rustc-hash v2.1.3
```

`rustc-hash` 自体の推移依存は 0 件（`tokio` は既存の `fandhe-backend-http` 経由の依存
であり本変更による増分ではない）。

### unsafe 件数

`cargo geiger -p fandhe-backend-routes`（2026-08-11 実測）:

```
Functions  Expressions  Impls  Traits  Methods  Dependency

0/0        0/0          0/0    0/0     0/0      ?  fandhe-backend-routes 0.3.0
0/0        0/0          0/0    0/0     0/0      ?  ├── fandhe-backend-http 0.3.0
...(tokio 系、変更前から存在する既存依存)...
0/0        0/0          0/0    0/0     0/0      ?  └── rustc-hash 2.1.3
```

`fandhe-backend-routes` 本体・`rustc-hash` ともに unsafe 0 件（本変更による unsafe 増分
ゼロ）。`cargo audit` / `cargo deny check`（`scripts/dep-audit.sh`）は全 feature 構成で
PASS（advisories ok, bans ok, licenses ok, sources ok）。

### 検証コマンド

```
cargo tree -p fandhe-backend-routes -e normal
cargo geiger -p fandhe-backend-routes
bash scripts/dep-audit.sh
```

## 2026-10-06 — 残置していた crates/docs-site を削除

切り戻し用に残置していた `crates/docs-site`（`fandhe-backend-docs-site` パッケージ）を削除した。
公開 docs サイトの生成は PR #757 で `tools/docs-site-gen/` へ移行完了し、公開確認も完了したため、
復元の必要がなくなった。git 履歴は保存されており、必要な場合は PR #757 より前の commit から
復元可能。

### pay-for-what-you-use への影響

- 公開対象 13 クレートの依存グラフに元から含まれていない（`publish = false` の非公開クレート）
- root workspace の `cargo tree` から registry 依存 `fandhe-frontend-core` / `fandhe-frontend-app` /
  `fandhe-frontend-server` 0.1.0 とその推移依存がなくなる（`cargo tree --workspace` で 0 件を確認）
- root workspace メンバーが 16 から 15 に変更（恒久非公開クレートは axum-ref / ws-load-client の 2 のみ）
- `tools/docs-site-gen/` は既に独立 workspace のため、root workspace の `cargo tree` / `cargo audit` /
  `cargo geiger` / バイナリサイズに影響なし
- `scripts/unsafe-baseline.json` から `docs-site` キーを削除した

### unsafe 件数

該当なし（非公開クレートの削除のため）

## 2026-10-05 — docs サイト生成を tools/docs-site-gen へ移行（PR #757）

公開 docs サイトの生成・デプロイ経路を `crates/docs-site` + `docs-site.yml` から
setup-github-pages スキルの構成（`tools/docs-site-gen/` + `pages.yml`）へ移行した。

- `tools/docs-site-gen` は独立 workspace（root の `members = ["crates/*"]` に含まれない）。
  root workspace の `cargo tree`・`cargo audit`・`cargo geiger`・バイナリサイズに影響しない
- 依存は `tools/docs-site-gen/FF_REV` の commit に固定した fandhe-frontend の path 依存のみで、
  crates.io の registry 依存は 0 件（`build-local.sh` が毎回検査する）
- `crates/docs-site` は切り戻し用に残置していたが、2026-10-06 に削除された。
  下の 2026-07-21 の記録（依存・unsafe 件数）は参考記録として残す

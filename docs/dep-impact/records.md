# 依存インパクト記録台帳

`docs/dep-impact/README.md` の運用手順に従い、`crates/plugin-*` 追加・変更時の依存
インパクト計測結果を追記する。エントリは新しい順に追加する。

> 注記: 2026-07 の crate・import 一括改名（#202、`fandhe-backend` 体系への改名）以前の
> エントリは旧クレート名（`backend-framework-core` / `bf-http` / `bf-routes` /
> `bf-plugin-*` 等）表記のまま保持している。実測値本文は改変せず、履歴記録として残す
> （`docs/design/framework-naming.md` 7 節の推奨方針）。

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

## 2026-07-21 — docs-site 基盤追加（GitHub Pages ドキュメントサイト生成ツール）

`crates/docs-site`（`fandhe-backend-docs-site`、publish=false）を新設し、GitHub Pages
ドキュメントサイト基盤を構築した。fandhe-frontend の docs-site を移植した SSG ツールで、
`site/` の nav.toml・docs/guide/ から静的サイトを生成する。

### 依存情報（pay-for-what-you-use）

`crates/docs-site` の外部 crates.io 依存は以下の 3 件のみ:

- `fandhe-frontend-core = "0.1.0"`
- `fandhe-frontend-app = "0.1.0"`
- `fandhe-frontend-server = "0.1.0"`

本クレートは `publish = false` で crates.io リリース対象外であり、`crates/core` の
`Cargo.toml` では依存しないため、本体サーババイナリ・本体 release ビルド依存ツリー、
および feature 有効/無効のいずれの構成にも一切含まれない（docs 生成ツール専用。
CI の `docs-site.yml` ワークフロー実行時のみビルド対象）。pay-for-what-you-use
原則に抵触しない。

```
$ cargo tree -p fandhe-backend-core | grep fandhe-frontend
（該当なし）
$ cargo tree -p fandhe-backend-docs-site | grep fandhe-frontend
├── fandhe-frontend-core v0.1.0
├── fandhe-frontend-app v0.1.0
└── fandhe-frontend-server v0.1.0
```

### 機能・特徴

- `site/nav.toml` + `docs/guide/**` から静的 HTML サイト生成
- base_path = `/fandhe-backend`（GitHub Pages 上の相対パス）
- 内蔵 linkcheck（fail-closed）：リンク切れ検出時は書き出さない

### unsafe 件数

`unsafe` は 0 件（crate 自体の unsafe ブロック・テキストベース走査ともに 0 件。
外部依存（fandhe-frontend-* 系）由来の unsafe は対象外）。

### CI ワークフロー

`.github/workflows/docs-site.yml` にて main への docs/guide・site・crates/docs-site
変更 push で自動ビルド → GitHub Pages デプロイを実行。Pages Source=Actions の事前有効化が必要
（ワークフロー・PR テンプレートのコメント記載参照）。

## 2026-07-21 — `crates/plugin-openapi` に利用者アプリ独自 OpenAPI スキーマ登録
API を追加（イシュー #320）

`Server::openapi_with(doc)` / `fandhe_backend_plugin_openapi::OpenApiDoc` を追加し、
`crates/plugin-openapi/Cargo.toml` の `serde_json` を `gen-cli` feature 限定の
optional 依存から通常依存へ変更した（`OpenApiDoc::from_json` の JSON 構文検証に
使う）。

### 依存の残留確認（pay-for-what-you-use）

`serde_json` は変更前から `utoipa`（本クレートの常時有効な依存）が推移的に
引き込んでいたため、通常依存化しても `cargo tree` 上の推移依存差はゼロ。

```
$ cargo tree -p fandhe-backend-plugin-openapi --no-default-features -e normal
fandhe-backend-plugin-openapi v0.1.0
├── serde v1.0.229 (...)
├── serde_json v1.0.151 (...)   # 変更前は utoipa の推移依存としてのみ出現していた版と同一
└── utoipa v5.5.0
    ├── ...
    └── serde_json v1.0.151 (*)  # 通常依存化前からここに存在（同一バージョン解決）
```

`crates/core` 側（`openapi` feature 有効時）の依存クレート数にも変化なし
（`cargo tree -p fandhe-backend-core --features openapi` の `serde_json` 出現数は
変更前後とも 2 箇所＝`utoipa` 経由と `fandhe-backend-plugin-openapi` 直接の union）。
`openapi` feature 無効時（既定構成）は `fandhe-backend-plugin-openapi` 自体が
`cargo tree` から消えるため、本変更は無効時の依存グラフに一切影響しない。

### 新規追加型・API

`OpenApiDoc` / `OpenApiDocError`（`crates/plugin-openapi/src/custom.rs`）は
`std` のみで実装（`serde_json::Value` の妥当性検証を除き外部依存なし）。
`Server::openapi_with` は `crates/core` 側に新規依存を追加しない（既存の
`fandhe-backend-plugin-openapi`（optional dep）が公開する型を受け取るのみ）。

### unsafe 件数

`unsafe` は 0 件（`custom.rs` 全体で `unsafe` ブロックなし。`unsafe-triage.sh` の
テキストベース走査でも 0 件を確認）。

## 2026-07-21 — `crates/plugin-static` 追加（イシュー #318）

静的ファイル配信プラグイン（`static` feature）を新設した。`graphql`・`openapi` と
同じパスインターセプト型（`try_intercept`、設定登録型）で配線し、外部 crates.io
依存はゼロ（`fandhe-backend-http` + `tokio`（`rt` feature、`spawn_blocking` 用）
のみ、`docs/design/plugin-boundary.md` 5.11 節）。

### 依存の残留確認（pay-for-what-you-use）

```
$ cargo tree -p fandhe-backend-core --no-default-features | grep -c plugin-static
0
$ cargo tree -p fandhe-backend-core --no-default-features --features static | grep plugin-static
├── fandhe-backend-plugin-static v0.1.0 (crates/plugin-static)
```

`static` feature 有効時に増える workspace 内依存は `fandhe-backend-plugin-static`
1 件のみ。`tokio` は `fandhe-backend-core` 自体が既に依存済み（`rt`/`net`/`io-util`/
`time`/`sync` feature）のため、本プラグインが要求する `rt` feature の追加による
新規外部依存の増分はゼロ。MIME 推定は crate 内蔵の静的テーブル
（`crates/plugin-static/src/mime.rs`）で行い、`mime_guess` 等の外部依存は追加しない。

### unsafe 件数

`unsafe` は 0 件（`crates/plugin-static/src/lib.rs`・`src/mime.rs` 全体で `unsafe`
ブロックなし。`cargo-geiger` 未導入のため厳密計測は未実施、`unsafe-triage.sh` の
テキストベース走査でも 0 件を確認）。

## 2026-07-20 — `crates/plugin-compression` 追加（イシュー #321）

レスポンス圧縮プラグイン（`compression` feature）を新設した。`crates/plugin-cors`
（#305）が確立した「レスポンス後処理型」シーム（`docs/design/plugin-boundary.md`
5.9 節）の第 2 インスタンスとして配線し、外部 crates.io 依存は `flate2`
（`default-features = false` + `rust_backend`、純 Rust の miniz_oxide 実装に固定
し C 実装＝zlib へのリンクを排除）のみ。

### 依存の残留確認（pay-for-what-you-use）

```
$ cargo tree -p fandhe-backend-core --no-default-features -e normal | grep -c -E "plugin-compression|flate2|miniz_oxide"
0
$ cargo tree -p fandhe-backend-core --no-default-features --features compression | grep -E "plugin-compression|flate2|miniz_oxide|crc32fast|adler2"
├── fandhe-backend-plugin-compression v0.1.0 (crates/plugin-compression)
│   └── flate2 v1.1.9
│       ├── crc32fast v1.5.0
│       └── miniz_oxide v0.8.9
│           ├── adler2 v2.0.1
├── flate2 v1.1.9 (*)
```

`compression` feature 有効時に増える workspace 内依存は
`fandhe-backend-plugin-compression` 1 件、外部 crates.io 依存は `flate2` と
その推移的依存（`crc32fast` / `miniz_oxide` / `adler2`）の計 4 件。無効時は
これらが `cargo tree -e normal`（release ビルドに含まれる通常依存のみ）に
一切現れないことを確認済み（`-e normal` を付けない素の `cargo tree` は
`fandhe-backend-http` の dev-dependencies 経由で `flate2` がテスト専用に解決
されるため一致率確認には `-e normal` が必要。テストコードは release
バイナリに含まれないため pay-for-what-you-use 違反ではない、
`scripts/pay-for-what-you-use-check.sh` の `cargo tree` 検証もこれと同じ
`-e normal` 相当のフィルタで実行し PASS を確認済み）。

### unsafe 件数

`crates/plugin-compression/src/lib.rs` 全体で `unsafe` ブロックは 0 件
（`cargo-geiger` 未導入のため厳密計測は未実施。無効構成の依存グラフに
プラグインクレート自体が現れないため geiger 計上対象にもならない、
`scripts/pay-for-what-you-use-check.sh` c 項の実行結果と整合）。

## 2026-07-20 — `crates/plugin-cors` 追加（イシュー #305）

CORS プラグイン（`cors` feature）を新設した。「レスポンス後処理型」という
新パターン（`docs/design/plugin-boundary.md` 5.9 節）で配線し、外部 crates.io
依存はゼロ（`fandhe-backend-http` のみに依存）。

### 依存の残留確認（pay-for-what-you-use）

```
$ cargo tree -p fandhe-backend-core --no-default-features | grep -c plugin-cors
0
$ cargo tree -p fandhe-backend-core --no-default-features --features cors | grep plugin-cors
├── fandhe-backend-plugin-cors v0.1.0 (crates/plugin-cors)
```

`cors` feature 有効時に増える workspace 内依存は `fandhe-backend-plugin-cors`
1 件のみ。外部 crates.io 依存の増分はゼロ（std のみで実装、
`crates/plugin-cors/Cargo.toml` の依存は `fandhe-backend-http` のみ）。

### unsafe 件数

`unsafe` は 0 件（`crates/plugin-cors/src/lib.rs` 全体で `unsafe` ブロックなし。
`cargo-geiger` 未導入のため厳密計測は未実施、`unsafe-triage.sh` のテキスト
ベース走査でも 0 件を確認）。

## 2026-07-20 — `GET /openapi.yaml` 配信・gen-openapi YAML 生成の追加（#279）

仕様（`docs/spec/04-requirements.md`）が明記する「GET /openapi.json（GET /openapi.yaml
も同等に提供）」との不一致を解消するため、`crates/plugin-openapi` の `gen-cli`
feature に `utoipa/yaml`（serde_norway 経由）を追加し、`openapi.yaml` の静的埋め込み
（`OPENAPI_YAML`）・`GET /openapi.yaml` 配信を実装した。

### 依存の残留確認（pay-for-what-you-use）

`utoipa/yaml`（serde_norway・unsafe-libyaml-norway）は `gen-cli` feature（開発用 CLI、
`required-features` によりサーバービルド対象外）に限定して有効化した。

```
$ cargo tree -p fandhe-backend-core --no-default-features | grep -i "yaml\|norway"
（該当なし）
$ cargo tree -p fandhe-backend-core --features openapi | grep -i "yaml\|norway"
（該当なし）
$ cargo tree -p fandhe-backend-plugin-openapi --features gen-cli | grep -i "yaml\|norway"
    ├── serde_norway v0.9.42
    │   └── unsafe-libyaml-norway v0.2.15
```

サーバー側（`openapi` feature 有効・`gen-cli` 無効の通常経路）の依存クレート数・
`fandhe-backend-core` の依存ツリーには変化なし。`gen-cli` feature（開発ツール専用、
CI の `openapi-two-stage` ジョブ・ローカル再生成時のみビルド対象）でのみ
serde_norway・unsafe-libyaml-norway が新規に加わる。

### unmaintained crate（serde_yaml）を避けた理由

仕様本文が挙げる「serde_yaml 等」は unmaintained（RUSTSEC 情報勧告あり）のため直接
依存に加えず、utoipa 公式の `yaml` feature が使う保守フォーク serde_norway を採用した
（`.claude/rules/security.md` A06 依存の脆弱性対策）。

### unsafe 件数

`gen-cli` feature（開発ツール限定）にのみ影響し、サーバー本体の実行時経路・
既存 unsafe 件数には影響しない（`cargo-geiger` 未導入のため厳密計測は未実施。
`unsafe-triage.sh` のテキストベース走査で本クレートの `.rs` ソース側 unsafe 件数は
変化なし（0 件）を確認）。

## 2026-07-19 — REQ-8 webrtc unsafe 増分の削減策評価とリスク受容判断確定（#242）

`docs/acceptance/req8-webrtc-attack-surface.md` の基準 B補足（依存側 unsafe 増分、WARN）に
ついて、悪化要因の特定記録の確定・削減策の評価・削減不能な残余リスクの受容判断の 3 点を
確定させた（親トラッキング #235 の Conditional Go 条件(2)「WebRTC 別プロセス切り出し・
攻撃表面評価」の「条件付き解消」を解消するための対応）。

**スコープの明確化**: 本エントリは基準 B補足（unsafe 増分、WARN）のみを対象とする。
同レポートに併存する基準 E（NFR-6 無関係パス性能影響、FAIL）は host contention（#178）に
起因する別課題であり、本エントリでは一切扱わない（再論しない）。

### 1. 悪化要因の特定記録の確定（既存記録の再掲・結論固定）

見かけの「約 2.2 倍→約 4.4 倍」の乖離要因は **#183 で既に特定済み**（本ファイル下記
「`webrtc` feature の unsafe 増分乖離（PoC-5 比 2.2 倍→実測 4.4 倍）の原因特定（#183）」
エントリ）であり、2026-07-19 の再実測（#220、`docs/acceptance/req8-webrtc-attack-surface.md`
「2026-07 再実行」節）でも Functions 69/170・304/592 が完全一致することを確認済みである。
本イシューはこの結論を **確定した最終結論として固定**する。

- **主因**: ベースライン圧縮効果。pay-for-what-you-use を徹底した `crates/core` は
  baseline（webrtc 無効時）が 69 と小さく、PoC-5 の PoC 用スケルトン（baseline
  110〜111）に比べて同程度の絶対増分でも比率が拡大する。
- **副次要因**: `cargo-geiger` の到達可能性（used）判定がバージョン・環境に依存し、
  同一ソース・同一 `Cargo.lock` でも再現性を完全には持たない（実測で 247→306 のずれを確認済み）。
- **バージョン差は要因から棄却済み**: `webrtc-rs` は PoC-5・#183・本エントリの全時点で
  一貫して 0.17.1（後述「2. 削減策の評価」でも最新版であることを確認）。
- **実害の有無**: 依存側 unsafe の絶対量（feature 有効時 total 592〜594）は両時点で
  ほぼ不変であり、新規の危険 unsafe パターン（`// SAFETY:` 欠落を伴う生ポインタ操作等）は
  確認されていない。**見かけの 4.4 倍は比率の誇張であり、実害の増加ではない**という
  結論を本エントリで最終確定する。

### 2. 削減策の評価（バージョン更新・feature 絞り込み）

#### 2.1 バージョン更新 — 不適用

`docs/design/webrtc-rs-version-strategy.md` の 2026-07-17 再確認結果（crates.io 上の
`webrtc` クレート最新版は引き続き v0.17.1、Sans-I/O 系は別クレート `rtc` へ分離され
`webrtc` 本体の v0.20 化は確認されず）を根拠とする。**本エントリ作成時点（2026-07-19）で
この記録から 2 日しか経過しておらず、かつ本セッションはネットワークアクセス権限を持たない
subagent 実行環境のため、crates.io への再照会は実施できなかった**（`curl` / `cargo search`
とも権限エラーで失敗、実行不能を確認済み。捏造しない・断定と推測の区別、
`.claude/rules/japanese-style.md`・`.claude/rules/security.md`）。したがって
「2026-07-17 時点で v0.17.1 が最新」という直近の確定記録を根拠として据え、バージョン更新は
以下の理由により**不適用**と判定する。

- 安定した後継版（`webrtc` v0.20 系）が存在せず、Sans-I/O 系の `rtc` クレートは
  webrtc-rs-version-strategy.md の移行トリガー（安定版リリース）が未成立のため採用対象外
- `webrtc-rs-version-strategy.md` は当面 v0.17.x（保守モード）継続を決定事項としており、
  unsafe 削減のみを目的とした先行バージョン更新はこの決定と整合しない
- 直近 2 日間で webrtc 系クレートに RUSTSEC advisory が新規発行された兆候はない
  （`bash scripts/dep-audit.sh` が CI schedule で監視を継続しており、基準 C は PASS 継続）

**フォローアップ**: crates.io の最新版確認は次回 `webrtc-rs-version-strategy.md` の
定期再確認（同ドキュメント記載の移行トリガー監視）またはネットワークアクセス権限を持つ
セッションでの再確認時に行う。本エントリはこの確認を「省略」したのではなく、「実行不能を
確認したうえで直近の確定記録に依拠した」ことを明記して残す。

#### 2.2 feature 絞り込み — 不適用（現状では安全な除去候補を特定できず）

`crates/plugin-webrtc` が実際に使う機能は SDP Offer/Answer・データチャネル確立
（`crates/plugin-webrtc/src/lib.rs` の `RTCPeerConnection` 経由 API）のみであり、
`webrtc` 0.17 系は crates.io 上で default feature を分割公開していない
（`webrtc` クレートは単一の default feature 構成で SDP/ICE/SCTP/DataChannel が
不可分に結合しており、部分的な機能除去による依存削減の余地が確認できなかった）。
除去候補の機械的な列挙（`cargo metadata` によるオプション feature 一覧確認）は
本エントリの調査範囲では実施しておらず、確度の高い安全な除去候補は特定できなかった
ため、**現時点では不適用**と判定する。

- 安全に除去できる default-on feature が具体的に特定できた場合は
  `crates/plugin-webrtc/Cargo.toml` の production 変更・テスト追加を伴うため、
  `.claude/rules/out-of-scope-tracking.md` に従い**別 Issue として切り出す**方針とし、
  本エントリ（ドキュメント確定タスク）では適用しない
- 現状の不適用判定は「調査不足による保留」であり「機能除去不可能と断定した」わけではない
  ことを明記する（断定と推測の区別）

#### 2.3 不適用の総合根拠（既存の攻撃表面最小化方針の再確認）

- in-process 版（`crates/plugin-webrtc`）は既に非推奨。MVP 推奨は別プロセス切り出し版
  （`crates/plugin-webrtc-proxy`）で、こちらは `webrtc-rs` に一切依存しない
  （`docs/acceptance/req8-webrtc-attack-surface.md` 基準 D補足）
- フレームワーク本体は `webrtc` feature が既定で無効であり、無効時は `cargo tree` に
  webrtc 系依存が 0 件（基準 A、pay-for-what-you-use を既に満たす）
- 依存側 unsafe の絶対量は #183 で確認済みのとおり不変・危険パターンなし

### 3. 削減不能な残余リスクの受容判断（提案・PR レビュー承認で確定）

上記のとおり、バージョン更新・feature 絞り込みのいずれも本時点では適用しないため、
`webrtc` feature を有効化した in-process WebRTC 利用時の依存側 unsafe（大きな絶対量、
feature 有効時 total 592〜594）は削減されずに残る。この残余リスクについて、以下を
**リスク受容案（提案）**として記録する。

- **リスクの所在**: 残余リスクは、`AGENTS.md`「WebRTC の攻撃表面と『使う/使わない』
  サービスの安全性方針」および `crates/plugin-webrtc/Cargo.toml` の「高攻撃表面の
  選択肢」コメントに既に明記されているとおり、**明示的に非推奨の in-process プラグイン
  （`webrtc` feature）を opt-in したサービスにのみ顕在化する**。既定構成・別プロセス
  切り出し版（`plugin-webrtc-proxy`）を利用するサービスは本リスクの影響を受けない
  （pay-for-what-you-use により依存グラフから完全除外）。
- **受容の根拠**（新しい正当化を創作せず、既存フレーミングに依拠）:
  1. `webrtc-rs` は攻撃表面の大きさを承知のうえで PoC-5・TASK-8.1〜8.3 を経て採用された
     既知のトレードオフであり、別プロセス切り出し設計（`crates/plugin-webrtc-proxy`）
     という緩和策が既に提供されている
  2. 依存側 unsafe の絶対量は変化しておらず、新規の危険パターンも確認されていない
     （#183・本エントリ 1 節）
  3. `cargo audit` / `cargo deny check`（基準 C）による既知脆弱性監視は CI schedule で
     継続しており、監視体制自体は本判断で弱めない
- **承認フローの扱い（自動運転モード）**: 本判断は自動運転モードでの実装のため
  ユーザー承認を待たずに記録するが、**最終承認は本タスクの PR レビュー（人間承認ゲート）
  で行う**。これは `webrtc-rs-version-strategy.md`（「最終承認は人間レビュー（本タスクの
  PR レビュー）で行う」）・`.claude/rules/feature-modification.md`（受け入れ基準充足は
  人間レビューゲート）の既存前例と同一原則に従う。

**基準 B補足の確定扱い**: 上記 1〜3 節を根拠に、`docs/acceptance/req8-webrtc-attack-surface.md`
の基準 B補足を「**受容 WARN（削減不能・残余リスク受容済み、PR レビュー承認をもって確定）**」
として記載を更新した。これにより親トラッキング #235 の Conditional Go 条件(2) の
「条件付き解消」を解消できる状態になる（最終確定は PR レビュー承認後）。

### 検証方法

- `bash scripts/tests/run-webrtc-accept-tests.sh`（cargo 非依存のオフラインセルフテスト、
  判定ロジック `scripts/accept/lib/nfr6-ratio.sh` には触れないため非退行）
- `docs/acceptance/req8-webrtc-attack-surface.md` の基準 B補足・判定サマリー表の更新箇所
- 次回バージョン再確認は `webrtc-rs-version-strategy.md` の移行トリガー監視、または
  ネットワークアクセス権限を持つセッションでの `cargo search` / crates.io 参照で実施

## 2026-07-18 — `webrtc` feature の unsafe 増分乖離（PoC-5 比 2.2 倍→実測 4.4 倍）の原因特定（#183）

TASK-8.4（#29、上記「`crates/plugin-webrtc` 攻撃表面評価・単独再評価」エントリ）が
「BLOCKED / フォローアップ」として残した、PoC-5（`docs/spec/03-poc/webrtc-plugin/README.md`、
2026-07-08 実測「約 2.2 倍」）と TASK-8.4 実測（Functions 69/170 → 304/592、約 **4.4 倍**）
の乖離原因を、本 worktree（`rustc`/`cargo` 1.96.0、`cargo-geiger` 0.13.0）での再実測で
特定した（`docs/acceptance/req8-webrtc-attack-surface.md` の該当項目もあわせて更新）。

### 受け入れ条件 1: バージョン・計測対象範囲の比較

**webrtc-rs バージョン**は PoC-5 実測時点・TASK-8.4 実測時点・本タスク実測時点のすべてで
`webrtc` および `webrtc-data` / `webrtc-ice` / `webrtc-mdns` / `webrtc-media` /
`webrtc-sctp` / `webrtc-srtp` / `webrtc-util` が**すべて 0.17.1 で一致**することを確認した
（ルート `Cargo.lock` と PoC-5 側 `Cargo.lock`（後述の方法で参照）の双方を `grep` で確認）。
バージョン変化は乖離要因から**棄却できる**。

**計測対象範囲**は当初から異なる: PoC-5 は PoC 用スケルトン `pluggable-core`
（`docs/spec/03-poc/webrtc-plugin/core/`、`plugin-webrtc` feature）、TASK-8.4 以降は
`backend-framework-core`（`crates/core/`、`webrtc` feature）。両者とも `webrtc-rs`
本体への依存は同一だが、常時依存する周辺クレート構成（後述）が異なる。

### 受け入れ条件 2: 乖離要因の分解・特定

`docs/spec` submodule はコミット対象外の read-only 参照のため、PoC-5 の
`docs/spec/03-poc/webrtc-plugin/core/` をスクラッチパッドへコピーし（submodule 自体は
変更しない、`git -C docs/spec status` で無変更を確認済み）、同一 `Cargo.lock` を保持した
まま `cargo-geiger 0.13.0`（TASK-8.4 と同一バージョン）で再計測した。

```
# (a) backend-framework-core（TASK-8.4 と同一計測、本タスクで再現）
$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --no-default-features 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
69/170     3812/6377    119/165 4/4     143/297
$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --features webrtc 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
304/592    24704/33613  610/713 83/87   902/1263

# (b) PoC-5 の pluggable-core を同一 Cargo.lock のまま現環境で再計測
#     （CARGO_NET_OFFLINE=true は cargo-geiger 内蔵 cargo が並列 worktree 実行下の
#     レジストリキャッシュ競合で `assertion failed: self.pending_ids.insert(id)` を
#     panic する事象を避けるため、`cargo fetch` 後にオフラインで実行）
$ cargo fetch --no-default-features && CARGO_NET_OFFLINE=true \
    cargo geiger --output-format Ascii --no-default-features 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
110/225    6293/9573    96/161 4/4     245/447
$ cargo fetch --features plugin-webrtc && CARGO_NET_OFFLINE=true \
    cargo geiger --output-format Ascii --features plugin-webrtc 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
306/594    24618/33077  610/668 83/87   898/1232
```

Functions 列（PoC-5・TASK-8.4 と同一指標）で比較すると:

| 計測対象 | baseline | webrtc 有効 | 比率 |
|---|---|---|---|
| PoC-5 原記録（2026-07-08、geiger バージョン未記録） | 111/225 | 247/594 | 約 2.2 倍 |
| PoC-5 を本タスクで同一 `Cargo.lock` のまま再実測（geiger 0.13.0） | 110/225 | 306/594 | 約 2.78 倍 |
| `backend-framework-core`（TASK-8.4、#29） | 69/170 | 304/592 | 約 4.4 倍 |

baseline（110 vs 111）・feature 有効時 total（594 vs 594、592 vs 594 はほぼ同値）は
高精度に再現し、**同一ソース・同一 `Cargo.lock` の計測手法自体は正しく再現できる**ことを
確認した。一方で feature 有効時の **used Functions**（247 → 306）は同一ソース・同一
`Cargo.lock` にもかかわらず 59 件（約 24%）増加した。乖離を 2 要因に分解する:

1. **baseline（分母）の計測対象差（主因）**: PoC-5 の `pluggable-core` は常時依存に
   `tokio`（`rt-multi-thread` 含む）・`serde`（derive）・`serde_json` を持ち baseline が
   110〜111 と大きい。`backend-framework-core` は pay-for-what-you-use 徹底により
   baseline が 69 と小さい。同程度の絶対増分（PoC: 306-110=196、core: 304-69=235）
   でも、**分母が小さいほど比率は拡大する**（110→306 は 2.78 倍、69→304 は 4.4 倍）。
   絶対増分自体も 196 vs 235 とやや core 側が大きく、これは `crates/plugin-webrtc`
   の実装コードが PoC スケルトンより `webrtc-rs` API を広く呼び出すことに起因すると
   考えられる（未確定、残余の不確実性として明記）。
2. **geiger バージョン差・到達可能性判定の非決定性（副次的要因）**: PoC-5 原記録は
   使用した `cargo-geiger` バージョンが記録されておらず、本タスクの `0.13.0` と異なる
   可能性が高い。同一ソース・同一ロックファイルで used が 247 → 306（+59）とずれた
   ことから、feature 有効時の到達可能性（used/reachable）判定は geiger の実装・
   バージョンに依存し、**ソース・依存が完全に同一でも数値が変動しうる**ことが実測で
   裏付けられた。これにより比率だけで「増分が悪化した」と単純評価するのは不適切
   （断定と推測の区別、`.claude/rules/japanese-style.md`）。

**結論**: 乖離の主因は **(1) 計測対象範囲差によるベースライン圧縮効果**（pay-for-what-
you-use が徹底された分だけ比率が誇張される）であり、副次的に **(2) cargo-geiger の
到達可能性判定がバージョン・環境に依存し完全な再現性を持たない**ことも実測で確認した。
**webrtc-rs バージョン変化は要因ではない**（受け入れ条件 1 で 0.17.1 同一と確認済み）。

### 受け入れ条件 3: 実害なしの確認

- 依存側 unsafe（`webrtc-rs` 由来）の**絶対量自体は両時点でほぼ不変**: feature 有効時
  total は 594（PoC-5）→ 592〜594（TASK-8.4・本タスク再実測）とほぼ同値であり、
  `webrtc-rs` 0.17.1 自体の unsafe コード量に変化はない
- `bash scripts/unsafe-triage.sh` で自コード（`crates/plugin-webrtc` 含む全クレート）の
  `unsafe` 0 件・baseline から変化なしを再確認した
- `bash scripts/dep-audit.sh`（全 feature 構成）で `cargo audit` 既知脆弱性 0 件・
  `cargo deny check` 違反 0 件を再確認した（詳細は
  `docs/acceptance/req8-webrtc-attack-surface.md` 参照）
- `webrtc` feature 有効時に新規で used となったクレート集合を baseline との差分で
  確認したところ、`icu_*` / `zerovec` / `idna` / `percent-encoding` 系（URL・IDNA
  正規化処理）など STUN/ICE の URL 解析で一般的に使われる既知の周辺クレートのみで
  あり、`// SAFETY:` 欠落を伴う生ポインタ操作等の新規の危険パターンは確認されなかった

### 実測環境・再現手順の注意

- `cargo-geiger` は内蔵する `cargo` ライブラリ（本環境では `cargo-0.86.0` 系）が、
  並列 worktree での同時ビルド実行下ではレジストリキャッシュへの同時アクセスで
  `panicked ... assertion failed: self.pending_ids.insert(id)` を発生させることがある
  （`cargo_clean::clean` 内の download 重複防止アサーション）。再現する場合は
  `cargo fetch` で依存取得を完了させたのち `CARGO_NET_OFFLINE=true` を付けて
  `cargo geiger` を実行すると回避できる（本件は cargo-geiger 側の並行実行時の
  既知でない不具合であり、本タスクのスコープでは回避策の記録に留める）
- PoC-5 側の再計測は `docs/spec`（submodule）をスクラッチパッドへコピーして実行した。
  submodule 自体への変更は一切行っていない（`git -C docs/spec status` で確認済み）

## 2026-07-18 — `crates/plugin-websocket` アイドルタイムアウト実装（#175）に伴う tokio feature 追加

WebSocket セッションのアイドルタイムアウト実装（Issue #175、`session::run_echo_session`
が `tokio::time::timeout` で受信待ちを監視）のため、`crates/plugin-websocket/Cargo.toml`
の lib 依存 `tokio` に `time` feature を追加した（従来は `io-util` のみ）。

### 新規クレート増加の有無

`tokio` の `time` feature は `tokio` crate 自体の内部モジュール切り替えであり、新規の
外部クレートを追加しない。加えてコア（`crates/core/Cargo.toml`）は `websocket`
feature 有無に関わらず既に `tokio` の `time` feature を有効化済み
（accept ループのタイムアウト等で使用）のため、`websocket` feature 有効時の
`backend-framework-core` の依存グラフに実質差分は生じない。

```
$ cargo tree -p backend-framework-core --features websocket -e normal --no-default-features \
    | grep -c 'bf-plugin-websocket\|tokio-tungstenite\|futures-util'
4
```

（本コマンドは websocket feature 経由で配線される依存の内訳確認のみで、本変更前後
での件数差分はない。`tokio` 自体は feature 追加のみで crate 数としては増減なし。）

### pay-for-what-you-use の継続確認

```
$ cargo tree -p backend-framework-core -e normal --no-default-features | grep -c 'tungstenite'
0
```

`websocket` feature 無効時は本クレート自体が依存グラフから除外される現状に変化なし。

計測コマンド: `cargo tree`（`scripts/dep-impact.sh` によるフル計測は本変更が軽微
（feature 追加のみ・新規クレート 0 件）のため今回は省略し、上記個別確認に留めた）。

## 2026-07-18 — `crates/plugin-tracing` 依存インパクト記録（#60、TASK-10.5）

TASK-10.1（#56）で `crates/plugin-tracing` を追加した際、依存インパクト実測記録は
本タスク（TASK-10.5）へ切り出されていた（#151 のコミットメッセージ「対象外: 依存
インパクト文書化(#60)」）。本エントリで PoC-10（`docs/spec/04-requirements.md` REQ-10。
サンプリングなし構成での実測: 依存 +26 クレート・バイナリサイズ +57.6%・RSS +301.4%）
との比較込みで実測記録する（本 worktree での実測、`rustc`/`cargo` 1.96.0、
`Cargo.lock` は本 PR ブランチのもの、計測日時 2026-07-18）。

### 依存クレート数（`tracing` feature 有効/無効の `cargo tree -p backend-framework-core` 差分）

```
$ cargo tree -p backend-framework-core -e normal --no-default-features \
    | grep -c -E 'bf-plugin-tracing|^tracing|tracing-subscriber|tracing-appender'
0
$ cargo tree -p backend-framework-core -e normal --no-default-features --features tracing \
    | grep -c -E 'bf-plugin-tracing|^tracing|tracing-subscriber|tracing-appender'
4
```

`tracing` feature 無効時（既定）は 0 件で完全除外を維持（pay-for-what-you-use、
`.claude/rules/pay-for-what-you-use.md`）。`grep -c` は行単位の出現数（`(*)` で
省略される再掲ノードは数えない）であり、実クレート数は各ノード配下の推移依存を
展開した実数で見る必要がある。そこで無効/有効それぞれの `cargo tree` 出力から
`name vX.Y.Z` 形式のユニークパッケージ集合を抽出し、union 差分（既存エントリと
同一手法、workspace メンバーは除外しない）を取ったところ、無効時 9 件・有効時
33 件で **+24 クレート**（`bf-plugin-tracing` 自身を含む。内訳: `tracing` /
`tracing-core` / `tracing-subscriber` / `tracing-appender` 本体 4 件 + 推移依存
`crossbeam-channel` / `crossbeam-utils` / `symlink` / `thiserror` / `thiserror-impl` /
`proc-macro2` / `quote` / `syn` / `unicode-ident` / `time` / `time-core` /
`deranged` / `num-conv` / `powerfmt` / `once_cell` / `sharded-slab` / `lazy_static` /
`thread_local` / `cfg-if` 19 件）。PoC-10 実測「+26 クレート」とはほぼ同オーダーで
整合する（差分 2 件は `Cargo.lock` のバージョン解決差によるノイズと考えられる）。

### feature 無効時の完全除外確認（pay-for-what-you-use）

上記の通り `cargo tree -p backend-framework-core -e normal --no-default-features` に
`bf-plugin-tracing` / `tracing` / `tracing-subscriber` / `tracing-appender` は
一切現れない（0 件）。`bash scripts/pay-for-what-you-use-check.sh` の既存チェック
（他プラグイン feature を対象）と同一方式であり、`tracing` feature 専用の機械検証は
`scripts/accept/tracing-accept.sh` の A チェック（既存、TASK-10.4）および本タスクで
追加した D/E チェック（後述）が担う。

### リリースバイナリサイズ（feature 有効/無効の実バイナリ比較）

TASK-10.4（#59）で追加済みの計測専用 example（`crates/core/examples/minimal.rs`＝
`tracing` 無効ベースライン、`crates/core/examples/tracing_nfr.rs`＝`tracing` 有効・
`Server::tracing` 登録済み）を用い、release バイナリサイズを直接比較した。

```
$ cargo build --release -p backend-framework-core --example minimal --no-default-features
$ cargo build --release -p backend-framework-core --example tracing_nfr --features tracing
$ stat -c '%s %n' target/release/examples/minimal target/release/examples/tracing_nfr
799144 target/release/examples/minimal
1059800 target/release/examples/tracing_nfr
```

| バイナリ | 構成 | サイズ (bytes) |
|---|---|---|
| `examples/minimal` | `--no-default-features`（tracing 無効） | 799,144 |
| `examples/tracing_nfr` | `--features tracing`（tracing 有効、`Server::tracing` 登録） | 1,059,800 |

増分: +260,656 bytes（約 **+32.6%**）。PoC-10 実測「+57.6%」より小さい。両 example は
同一の `GET /`・`GET /health` ハンドラのみを持つ最小構成であり、PoC-10 計測時の
実装（サンプリングなし・非同期 I/O 化前の初期実装）とはコード規模・最適化状態が
異なることがノイズ要因。`webrtc`（TASK-8.4 エントリ、約 11.08 倍で PoC-5 の
「約 10.4 倍」と整合）ほど厳密な再現ではないが、増分の桁（数十%オーダー）は
PoC-10 の劣化トレンドと矛盾しない。

### RSS（アイドル時・負荷時）

`benches/bench-rss.sh` の方式（負荷印加中に `ps -o rss=` を複数回サンプリングし
中央値を取る）に倣い、両バイナリを起動し `oha`（`oha 1.15.0`）で `GET /health` へ
5 秒間・同時接続 32 の負荷をかけて RSS を計測した（1 試行のみ。`benches/bench-rss.sh`
の複数試行中央値方式ほど厳密ではない点は既知の制約として明記する）。

```
$ ./target/release/examples/minimal &   # idle: 2,980 KB
$ ./target/release/examples/tracing_nfr &   # idle: 7,312 KB
$ oha -z 5s -c 32 --no-tui http://127.0.0.1:3000/health   # 負荷中 RSS サンプル: 3196/3240/3240/3244 KB（中央値 3,240 KB）
$ oha -z 5s -c 32 --no-tui http://127.0.0.1:3006/health   # 負荷中 RSS サンプル: 7496/7500/7540/7556 KB（中央値 7,520 KB）
```

| 状態 | `examples/minimal`（無効） | `examples/tracing_nfr`（有効） | 増分 |
|---|---|---|---|
| アイドル RSS | 2,980 KB | 7,312 KB | +145.4% |
| 負荷時 RSS（中央値） | 3,240 KB | 7,520 KB | +132.1% |

PoC-10 実測「RSS +301.4%」より小さい増分。`init_tracing` の non_blocking writer が
専用ワーカースレッド + バッファを常時保持するため tracing 有効時は絶対値として
数 MB 増える一方、TASK-10.1〜10.3 の緩和策（サンプリング・イベント統合・高頻度
パス除外）適用後は PoC-10 実測ほどの相対増分にはならないことが確認できた。

参考: 上記負荷計測中の RPS は `examples/minimal` 147,501 req/s・`examples/tracing_nfr`
143,116 req/s（比 97.0%、`scripts/accept/tracing-accept.sh` C チェックの正式計測
（`benches/tracing-nfr-bench.sh`、`GET /health` 除外適用シナリオ）とは別の簡易計測。
正式な RPS/p95 受け入れ判定は同スクリプト・`benches/reports/task-10.4-tracing-performance.md`
を参照）。

### unsafe 件数

`scripts/unsafe-triage.sh`（テキストベース走査、`scripts/unsafe-baseline.json` 参照）で
自コード（`crates/plugin-tracing`）の `unsafe` は 0 件（baseline から変化なし）。

依存側 `unsafe` は `cargo-geiger 0.13.0` により実測した（TASK-8.4 エントリと同じく
`crates/core/Cargo.toml` を絶対パスで `--manifest-path` に指定）:

```
$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --no-default-features 2>&1 | tail -1
69/170     3812/6377    119/165 4/4     143/297
$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --features tracing 2>&1 | tail -3
85/250     5968/15429   163/283 4/7     194/722
```

列は関数/式/終端子/型/クロージャの `unsafe 使用/全体` 件数（geiger 標準フォーマット）。
`tracing` feature 有効化により関数 69→85（+16）・式 3812→5968（+2156）・終端子
119→163（+44）・型 4→4（±0）・クロージャ 143→194（+51）と増加するが、いずれも
`bf-plugin-tracing` 自身の出力は全列 `0/0`（自コード unsafe 0 件、上記 unsafe-triage.sh
結果と一致）であり、増分は推移依存（`crossbeam-channel`・`time`・`tracing-subscriber`
系の `!` マーク付き crate）由来。

### workspace 全体の参考値（`scripts/dep-impact.sh`）

```
$ bash scripts/dep-impact.sh
```

| feature 構成 | 依存クレート数 |
|---|---|
| --no-default-features | 271 |
| default | 271 |
| --all-features | 271 |

TASK-8.1 エントリ以降と同じ既知の制約（`bf-plugin-tracing` が workspace メンバーの
ため `cargo metadata` ベースの本スクリプトは 3 構成で同値になり、`tracing` feature
単体の有効/無効差分を区別できない）が引き続き成立する。`tracing` feature 単体の
実インパクトは上記の `cargo tree -p backend-framework-core --features tracing` 差分
（0 → 33 件、union 展開後の実数）で判断すること。

### まとめ・受け入れ基準との対応

| TASK-10.5 成果物 | 対応箇所 |
|---|---|
| 依存インパクト実測記録 | 本エントリ（依存クレート数・バイナリサイズ・RSS） |
| feature 無効時の依存完全除外確認 | 本エントリ「feature 無効時の完全除外確認」節 + `scripts/accept/tracing-accept.sh` A/D/E チェック |
| 連携方式設計文書 | `docs/design/tracing-integration.md` |
| 受け入れテストスクリプト・実行結果 | `scripts/accept/tracing-accept.sh`（D/E 追加）+ `docs/reports/task-10-5-acceptance.md` |

## 2026-07-17 — `crates/plugin-webrtc` 攻撃表面評価・単独再評価（#29、TASK-8.4）

TASK-8.1（#26）エントリ（下記）が既に記録した「`scripts/dep-impact.sh` は `plugin-webrtc`
が workspace メンバーのため 3 構成で同値になる」既知の制約を踏まえ、TASK-8.4 では
`cargo tree -p backend-framework-core --features <feature>` の per-feature 差分で
`webrtc` feature 単体の実インパクトを再計測した（本 worktree での実測、`cargo` 環境:
`rustc`/`cargo` 1.9x 系、`Cargo.lock` は本 PR ブランチのもの）。

```
$ cargo tree -p backend-framework-core | grep -c webrtc
0
$ cargo tree -p backend-framework-core --features webrtc | grep -c webrtc
23
$ cargo tree -p backend-framework-core --features webrtc-proxy | grep -c webrtc
1
$ cargo tree -p backend-framework-core --all-features | grep -c webrtc
24
```

`webrtc` feature 無効時（既定）は 0 件で完全除外を維持。`webrtc` feature 単体で 23 件、
`webrtc-proxy`（`webrtc-rs` 非依存の軽量プロキシ）は 1 件（自クレート `bf-plugin-webrtc-proxy`
自身のみ）。TASK-8.1 エントリの実測（0 → 23）と一致する。

### リリースバイナリサイズ（feature 有効/無効の実バイナリ比較）

TASK-8.4 で追加した計測専用 example（`crates/core/examples/webrtc_nfr6.rs`、NFR-6
計測と兼用）を用い、`webrtc` feature 有効/無効の release バイナリサイズを直接比較した
（`crates/core` 自体はライブラリ crate のため、workspace 内で `Server::webrtc` を実際に
リンクする example バイナリで比較する）。

| バイナリ | 構成 | サイズ (bytes) |
|---|---|---|
| `examples/minimal` | `--no-default-features`（webrtc 無効） | 798,688 |
| `examples/webrtc_nfr6` | `--features webrtc`（webrtc 有効、`Server::webrtc` 登録） | 8,846,544 |

比率: 約 **11.08 倍**（PoC-5 実測「約 10.4 倍」・`crates/plugin-webrtc/src/lib.rs` の
doc 記載と同オーダーで整合。差はビルド環境・rustc バージョン・LTO 設定等によるノイズの
範囲内と考えられる）。

### unsafe 件数

`scripts/unsafe-triage.sh`（テキストベース走査、`scripts/unsafe-baseline.json` 参照）で
自コード（`crates/plugin-webrtc`）の `unsafe` は 0 件（baseline から変化なし）。

依存側 `unsafe`（`webrtc-rs` 由来）は本タスクで `cargo-geiger 0.13.0` により実測できた。
`cargo geiger -p <name>` は workspace の仮想 manifest 配下で誤ったエラー（virtual
manifest 扱い）を返すため、`crates/core/Cargo.toml` を**絶対パス**で `--manifest-path`
に直接指定する必要がある（TASK-8.1 エントリ・従来の `unsafe-triage.sh` 実行記録は
この呼び出し方の制約に気づかず「本環境で実行失敗」としていたが、正しい呼び出し方で
再計測できたため本エントリで訂正する）:

```
$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --no-default-features 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
69/170     3812/6367    119/165 4/4     143/297

$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --features webrtc 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
304/592    24694/33174  610/674 83/87   902/1236

$ cargo geiger --output-format Ascii \
    --manifest-path "$(pwd)/crates/core/Cargo.toml" --features webrtc-proxy 2>&1 \
    | grep -E '^[0-9]+/[0-9]+' | tail -1
69/170     3812/6367    119/165 4/4     143/297
```

列は `Functions used/total  Expressions used/total  Impls used/total  Traits
used/total  Methods used/total`（cargo-geiger の Ascii 出力形式、`docs/spec` 記載の
PoC-5 と同一指標）。`webrtc-proxy` feature は baseline と完全に同値（69/170）であり、
`webrtc-rs` 非依存の設計方針どおり unsafe 増分がゼロであることを裏付ける。`webrtc`
feature は Functions 列で 69 → 304（約 **4.4 倍**）、Expressions 列で 3812 → 24694
（約 6.5 倍）と、PoC-5（`docs/spec/03-poc/webrtc-plugin/`）が記録した「約 2.2 倍」より
大幅に大きい増分を示した。PoC-5 実測時点と本タスク実測時点で `webrtc-rs` の
バージョン・依存構成・計測対象範囲（クレート単体 vs `backend-framework-core` 全体の
推移的依存込み）が異なる可能性があり、両者の数値差の原因特定は本タスクのスコープ外
（out-of-scope-tracking 候補）。**本エントリの数値は本環境での実測値であり、PoC-5 の
数値を上書きするものではなく、両方を併記する**（捏造しない、
`.claude/rules/security.md` のフェイルクローズ原則）。

### cargo audit / cargo deny check

`bash scripts/dep-audit.sh`（全 feature 構成: `--no-default-features` / `default` /
`--all-features`）を実行し、既知脆弱性 0 件・`cargo deny check`（advisories/bans/
licenses/sources）違反 0 件を確認した（TASK-8.4、詳細ログは
`docs/acceptance/req8-webrtc-attack-surface.md` 参照）。

### NFR-6（無関係パスへの RPS・レイテンシ影響）

`benches/webrtc-nfr6-bench.sh` による empirical 計測結果は
`benches/reports/task-8.4-webrtc-nfr6.md` を参照。狭義の NFR-6 帯（100.3〜100.8%相当）
には収まらず（RPS 比おおむね 94〜95%）、バイナリサイズ増（約 11 倍）に起因すると考え
られる実測上の性能影響が確認された（詳細は AGENTS.md 「WebRTC の攻撃表面と『使う/
使わない』サービスの安全性方針」節）。

## 2026-07-17 — `crates/plugin-graphql` を実 GraphQL 実行へ実装（#38、TASK-5.1）

TASK-2.4（#21）のスタブ（`bf-http` のみ依存、外部依存 0 件）に `async-graphql = "7"`
（`default-features = false`）・`serde`（derive）・`serde_json` を追加し、実クエリ実行を
実装。事前見積もり（実装計画、PoC 実測）は「+95 クレート、バイナリ +1.51MB」だったが、
実測は以下のとおり（`default-features = false` により playground/graphiql 等の
開発 UI 系依存を含めていないため見積もりより少ない）。

`bf-plugin-graphql` 自身が引き込む新規クレート数（`bf-http`・自身を除く）:

```
$ cargo tree -p bf-plugin-graphql -e normal --prefix none | sed 's/ (\*)$//' | sort -u \
    | grep -v '^bf-http \|^bf-plugin-graphql ' | wc -l
76
```

pay-for-what-you-use の受け入れ条件（`backend-framework-core` が `graphql` feature
無効時に `async-graphql`/`bf-plugin-graphql` 系依存を一切解決しないこと）は
`bash scripts/pay-for-what-you-use-check.sh` の全項目（cargo tree 陰性/陽性・
cargo geiger・バイナリサイズ・全構成ビルド）で PASS を確認済み:

```
[PASS] b: cargo tree 検証（無効構成） — 全プラグインクレートが依存グラフから 0 件
[PASS] b: cargo tree 検証（有効構成 graphql） — bf-plugin-graphql のみが出現し他プラグインの混入なし
[PASS] c: cargo geiger 検証 — 無効構成の依存グラフにプラグインクレートは 0 件（unsafe 計上対象なし）
[PASS] d: バイナリサイズ計測 — 無効構成 798680 bytes <= 有効構成 9106696 bytes（差分 8308016 bytes、
    `--all-features` ビルドとの比較のため他プラグイン分を含む）
```

計測コマンド: `bash scripts/dep-impact.sh`（workspace 全体の参考値）

### 依存クレート数（workspace メンバー除外・重複バージョンは union で 1 件として計上）

| feature 構成 | 依存クレート数（直前エントリ差分） |
|---|---|
| --no-default-features | 265（+37） |
| default | 265（+37） |
| --all-features | 265（+37） |

`crates/plugin-*` を含む全 workspace メンバーをそれぞれ自身の既定 feature で計測する
方式であり、`crates/core` 単体の pay-for-what-you-use 遵守を測るものではない点は
既存エントリと同様（`bf-plugin-graphql` 自身の新規依存が上記 76 件、workspace 全体の
union 差分が +37 なのは `async-graphql`/`serde`/`serde_json`/`thiserror` 系の一部が
既に他プラグイン（`plugin-webrtc`・`plugin-openapi` 等）経由で workspace の依存
グラフに存在済みで union 上重複計上されないため）。

`crates/core` の dev-dependencies（テスト専用、`async-graphql`（`dynamic-schema`
feature））はリリースビルドに含まれないため pay-for-what-you-use の対象外
（`.claude/rules/pay-for-what-you-use.md`）。

### リリースバイナリサイズ

| bin | サイズ (bytes) |
|---|---|
| axum-ref | 1374024 |

`axum-ref` は `bf-plugin-graphql` に依存しないため、直前エントリとの差分は
ビルド環境ノイズ（既存エントリと同様の注記）。

### unsafe 件数

`cargo-geiger` は `dep-impact.sh` 標準実行（`cargo geiger --all-features`）では
webrtc 系の巨大依存グラフ解決に失敗したため未計測。pay-for-what-you-use-check.sh の
`c: cargo geiger 検証` で「`graphql` feature 無効構成に対象クレート 0 件（unsafe
計上対象なし）」は個別に確認済み（上記参照）。

## 2026-07-17 — `crates/plugin-webrtc` 追加（#26、TASK-8.1）

`bf-plugin-webrtc`（`webrtc = "0.17"`（0.17.1 系）・`serde_json`・`tokio`（`time`
のみ）依存、workspace 内クレートへの依存は `bf-http` のみ）を追加。PoC-5 の実測どおり
`webrtc` は依存 +189 クレート級のインパクトを持つ。

`scripts/dep-impact.sh` は `cargo metadata` がワークスペース全体の依存グラフを解決する
（`--features`/`--no-default-features` を渡してもワークスペースメンバー自体の
manifest 解決には影響しない）という既知の制約により、`bf-plugin-webrtc` を workspace
メンバーとして追加した時点で 3 構成すべてに `webrtc` 系依存が計上され、
「feature 無効時の依存数が変化しないこと」を本スクリプト単体では区別できない
（`bf-plugin-webrtc-proxy` 追加時も同様の制約を受けていた）。

pay-for-what-you-use の受け入れ条件（`backend-framework-core` が `webrtc` feature
無効時に `webrtc` 系依存を一切解決しないこと）は、より正確な
`cargo tree -p backend-framework-core` で機械検証した:

```
$ cargo tree -p backend-framework-core | grep -c webrtc
0
$ cargo tree -p backend-framework-core --features webrtc | grep -c webrtc
23
```

計測コマンド: `bash scripts/dep-impact.sh`（workspace 全体の参考値。上記 `cargo tree`
差分検証と併読すること）

### 依存クレート数（workspace メンバー除外・重複バージョンは union で 1 件として計上）

| feature 構成 | 依存クレート数（ベースライン差分） |
|---|---|
| --no-default-features | 228（+174） |
| default | 228（+174） |
| --all-features | 228（+174） |

上記の理由により 3 構成とも同一値（スクリプトの既知の制約。`webrtc` feature 単体の
実インパクトは `cargo tree -p backend-framework-core --features webrtc` の差分
（0 → 23 件、推移依存込みの重複除外前カウント）で判断すること）。

### リリースバイナリサイズ

| bin | サイズ (bytes) | ベースライン差分 |
|---|---|---|
| axum-ref | 1373104 | +14808（`bf-plugin-webrtc` に依存しないが、workspace 全体の
  `Cargo.lock` 更新に伴うビルド環境差によるノイズ） |

### unsafe 件数

`cargo geiger` の実行が本環境で失敗したため未計測（`scripts/unsafe-triage.sh` による
テキストベース走査では自コード（`crates/plugin-webrtc`）の `unsafe` は 0 件。
依存側 `unsafe` 増分（`webrtc-rs` 由来）は PoC-5 実測（約 2.2 倍）を参照し、恒久的な
計測は TASK-8.4（#29、攻撃表面評価）のスコープとする）。

## 2026-07-17 — `crates/plugin-websocket` 追加（#22、TASK-4.1）

`bf-plugin-websocket`（`tokio-tungstenite = "0.30"`（`default-features = false`,
`handshake` feature のみ）・`futures-util`（`sink`/`std` feature のみ）依存、
workspace 内クレートへの依存は `bf-http` のみ）を追加。`tokio-tungstenite` の
`handshake` feature は推移的に `tungstenite`（`sha1`/`data-encoding`/`http`/
`httparse`/`rand` 等）を引き込むため、workspace 全体の依存クレート数（本測定は
`crates/plugin-*` を含む全 workspace メンバーをそれぞれ自身の既定 feature で
計測する方式であり、`crates/core` 単体の pay-for-what-you-use 遵守を測るもの
ではない点に注意）が増加している。

`crates/core` 側の pay-for-what-you-use は個別に確認済み: `cargo tree -p
backend-framework-core`（既定構成）に `bf-plugin-websocket`・`tokio-tungstenite`
は一切現れず、`cargo tree -p backend-framework-core --features websocket` で
初めて出現する（`docs/design/plugin-boundary.md` 6 節）。TLS 系（`native-tls`・
`rustls`）・`connect`（クライアント接続関数群）feature は無効のままであり、
これらの重い依存は一切増えていない。

計測コマンド: `bash scripts/dep-impact.sh`

### 依存クレート数（workspace メンバー除外・重複バージョンは union で 1 件として計上）

| feature 構成 | 依存クレート数（直前エントリ差分） |
|---|---|
| --no-default-features | 73（+19） |
| default | 73（+19） |
| --all-features | 73（+19） |

feature を持つ workspace メンバーが `crates/core`（`webrtc-proxy`/`websocket`）
のみのため、`crates/plugin-websocket` 自身は常に自身の既定 feature（`handshake`
のみ、`default-features = false`）でツリーに現れ、3 構成とも同一値になる。
直前エントリ（54）比 +19 は `tokio-tungstenite`/`tungstenite` とその推移依存
（`sha1`・`digest`・`data-encoding`・`http`・`httparse`・`rand` 系等）。

### リリースバイナリサイズ

| bin | サイズ (bytes) | 直前エントリ差分 |
|---|---|---|
| axum-ref | 1356936 | 0（`axum-ref` は `bf-plugin-websocket` に依存しない） |

### unsafe 件数

`cargo-geiger` 実行が環境要因で失敗（`scripts/unsafe-triage.sh` の対象は
workspace 自身のコードのみで、`crates/plugin-websocket` は 0 件、
`scripts/unsafe-baseline.json` の既定値と一致。依存 crate 側の unsafe 増減は
本記録の対象外）。

## 2026-07-17 — `crates/plugin-openapi` 追加（#30、TASK-3.1）

`bf-plugin-openapi`（`utoipa = "5"`（default features）・`serde`（derive）依存、
workspace 内クレートへの依存なし）を追加。本クレートは他クレートから参照されない
独立プラグイン境界であり、`utoipa` 系依存は本クレート自身の構成にのみ現れる
（`.claude/rules/pay-for-what-you-use.md`）。`axum-ref` の bin サイズは workspace
全体のビルドグラフ変化の副作用でわずかに変動しているが、`bf-plugin-openapi` を
参照していないため実質的な影響はない。

計測コマンド: `bash scripts/dep-impact.sh`

### 依存クレート数（workspace メンバー除外・重複バージョンは union で 1 件として計上）

| feature 構成 | 依存クレート数（ベースライン差分） |
|---|---|
| --no-default-features | 54（+5） |
| default | 54（+5） |
| --all-features | 54（+5） |

feature を持つクレートが存在しないため 3 構成とも同一値。差分 5 件は
`utoipa` / `utoipa-gen` / `syn`（version 差分により union 上は別件計上され得る）等、
`bf-plugin-openapi` の直接・推移依存。

### リリースバイナリサイズ

| bin | サイズ (bytes) | ベースライン差分 |
|---|---|---|
| axum-ref | 1356936 | -1360（ビルド環境差によるノイズ。axum-ref は bf-plugin-openapi に依存しない） |

### unsafe 件数

`cargo-geiger` 未導入のため未計測（`scripts/unsafe-triage.sh` によるテキストベース
走査では `bf-plugin-openapi` の unsafe 件数は 0、`scripts/unsafe-baseline.json` の
既定値と一致）。

## 2026-07-16 — ベースライン（#17、TASK-15.2）

`crates/plugin-*` が未着手（TASK-2.1 以降）の現行 workspace（`crates/core` /
`crates/http` / `crates/axum-ref` のみ）で計測したベースライン。以降のプラグイン追加 PR は
このベースラインとの差分を確認する。

計測コマンド: `bash scripts/dep-impact.sh`

### 依存クレート数（workspace メンバー除外）

| feature 構成 | 依存クレート数 |
|---|---|
| --no-default-features | 49 |
| default | 49 |
| --all-features | 49 |

feature を持つクレートが存在しないため 3 構成とも同一値。

### リリースバイナリサイズ

| bin | サイズ (bytes) |
|---|---|
| axum-ref | 1358296 |

`crates/core` は現時点でライブラリのみ（実行可能 bin なし。TASK-1.4-2 / TASK-1.5 以降で
追加予定）。

### unsafe 件数

`cargo-geiger` 未導入のため未計測（導入後に追記する）。

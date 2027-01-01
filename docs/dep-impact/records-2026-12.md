# 依存インパクト記録（2026-12）

> 旧クレート名の表記は [records.md](records.md) 冒頭の注記を参照。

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

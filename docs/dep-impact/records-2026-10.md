# 依存インパクト記録（2026-10）

> 旧クレート名の表記は [records.md](records.md) 冒頭の注記を参照。
>
> 本ファイルの記録が指す「TASK-8.1 / TASK-8.4 エントリ」は
> [records-2026-07-16_17.md](records-2026-07-16_17.md) にある。2026-10-05 の記録の
> 「下の 2026-07-21 の記録」は [records-2026-07-19_21.md](records-2026-07-19_21.md) を指す。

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

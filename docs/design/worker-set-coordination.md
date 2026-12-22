# ワーカ集合の協調層の境界（L3 第 1 段の設計、#1122）

## 1. 状態と位置づけ

- 状態: 設計。本文書は境界（責務・trait・順序契約・公開しない範囲・同一性の確認方法）を決める。#1123 で `crates/core/src/workers.rs` に実装済み（`Coordinator`・`WorkerSet`・`SingleWorker` は 4 章の案を確定名とした。判断は変えていない）。
- 前提: ADR-3（[`per-core-runtime-v2.md`](./per-core-runtime-v2.md)）が腕 (b)（accept を 1 か所で行い、接続をワーカへ配る）と選択肢 (B)（`unstable-per-core` での実験実装）を採った。
  計画 v4 の L3 は Branch by Abstraction で入れる。第 1 段で協調処理を抽象化して現行経路を「ワーカ数 1」として載せ替え、第 2 段で N ワーカを足す（ADR-3 12 章）。
- 後続との対応:

| イシュー | 役割 |
|---|---|
| #1123 | 本文書の境界で現行経路を載せ替える（挙動不変） |
| #1124 | 接続レベルの差分 fuzz（分割どうし・独立した実装との比較） |
| #1125 | `unstable-per-core` と N ワーカの起動、入口 API 名、blocking プールの既定の上限 |
| #1126 | N ワーカへの伝播の実装と試験（`AC12`） |
| #1127 | 障害の契約とワーカ単位の上限 |

- 判断が食い違うときは、既存の個別設計（`graceful-shutdown.md`・`rebind.md` 等）の契約を正とし、本文書は協調層への置き方だけを決める。

## 2. 現行経路の協調処理の棚卸し

`BoundServer::run_until` は `run_on_worker_with_shutdown` の内側で `run_loop` を回す。`run_loop` の 1 周と終了処理を、担当ごとに分ける。

| # | 現行の処理（`run_loop`） | 担当 |
|---|---|---|
| 1 | accept の前に `try_join_next` で完了済みタスクを回収する | 協調層（ワーカへ問い合わせる） |
| 2 | `connection_limit` の permit を取り、listener で accept する（cancel-safe な Future） | acceptor |
| 3 | `race_shutdown_or_accept` で shutdown > rebind > accept の優先順位を保つ | acceptor |
| 4 | accept した接続を現行世代の `JoinSet` へ spawn（`handle_connection_with_permit`） | ワーカ |
| 5 | rebind: 旧フラグを立てる → `drain_listener_backlog` で有界に drain → listener を差し替える → 旧 `JoinSet`・旧 `GenerationCancel` を切り離して `spawn_generation_drain` へ渡す → 新世代のフラグ | 協調層（listener の差し替えのみ acceptor） |
| 6 | 最終 shutdown: `rebind_rx` を閉じる → `shutdown_flag` を true → `GenerationCancel::fire` → `SessionDrain::fire(true)` → （fail-fast 以外は）accept backlog を有界回収して現行世代へ渡す（期限は回収の前に 1 点で確定）→ listener を drop | 協調層 |
| 7 | grace を上限に `acquire_many_owned(permit_total)` で permit を全回収する | 協調層 |
| 8 | 超過したら `JoinSet::shutdown`（強制クローズ）→ `ShutdownGraceExceeded` を通知する | 協調層（強制クローズの実行はワーカ） |

## 3. 協調層の責務

協調層は次を持つ。ワーカ実装は持たない。

- **全体上限**: `connection_limit`（`Arc<Semaphore>`）と `permit_total` を 1 組だけ持ち、全ワーカ・全世代で共有する。`max_connections` は全体の上限で、ワーカ単位の内訳は設けない（ADR-3 7 章。内訳は設けない。13.6 節）。
- **世代**: `shutdown_flag`（`Arc<AtomicBool>`）と `GenerationCancel` の組を世代ごとに 1 つ持つ。全ワーカが同じ組を共有し、世代交代は協調層の 1 か所で行う。
- **`SessionDrain`**: `run_until` の寿命を通して 1 インスタンス。現行の設計を継承する。
- **grace 期限**: 期限の時刻を **1 回だけ** 計算して持つ。最終 shutdown では確定時刻 + `shutdown_grace_period`。全ワーカの待ちと abort はこの時刻を基準にし、ワーカごとの `timeout(grace)` は禁止する。
  rebind の世代 drain は世代ごとに 1 点の期限を持つ（ワーカ間で共通）。ワーカ数 1 では現行の `timeout(grace, …)` と同じ結果になる。
- **permit の回収**: `acquire_many_owned(permit_total)` は協調層の 1 か所だけで行う。WS 委譲タスクへ move された permit も同じセマフォへ戻るので待ちに反映される（`rebind.md` 5.2・5.4）。
- **強制クローズ**: 期限を超えたら全ワーカへ abort を指示し、**全ワーカで abort が確定してから** 診断を通知する（強制クローズを先に確定させる現行の順序を継承）。
  通知の確定経路（既定シンクは同期、カスタムシンクは OS スレッドへ切り離して `SHUTDOWN_NOTIFY_FLUSH_WAIT` だけ待つ）は `diagnostics-sink.md` 9 章のとおりで、協調層の 1 か所で行う。
- **rebind は all-or-nothing**: bind はハンドル側で行い（`rebind.md` 3.1、fail-closed）、bind の失敗は旧 listener と in-flight に影響しない。listener は acceptor が **1 本だけ** 持ち（ADR-3 の腕 (b)）、ワーカは listener を持たない。
  差し替えは acceptor の 1 か所で原子的に起きるので、「一部のワーカだけが新しいアドレス」という状態は構造上できない。
- **同期の部品**: `tokio::sync` と `std::sync::atomic` に限る。時刻（`tokio::time`）は協調層側のランタイムで評価する（N ワーカでは複数の `LocalRuntime` をまたぐため）。

## 4. trait の境界

- 協調層は `pub(crate)` の具象型（案: `Coordinator`）。各ワーカ実装が実装する trait（案: `WorkerSet`）も `pub(crate)` で、**ジェネリクスによる静的ディスパッチ** で使う。
  `dyn` や接続ごとの `Box` は足さない（alloc の microbench のベースラインを守るため）。名前は案で、#1123 で確定してよい。責務の分け方は本文書を正とする。
- `WorkerSet` が持つ操作:

| 操作 | 内容 |
|---|---|
| 受け渡し | accept 済みの `TcpStream` と `Conn`（`Server`・接続元アドレス・permit・世代のハンドル `shutdown_flag`・`UpgradeCancel`）を受け取り、現行世代の `JoinSet` へ `Conn::serve` を spawn する |
| 回収 | 完了済みタスクの非ブロッキング回収（`try_join_next` 相当） |
| 世代の切り離し | 現行世代の `JoinSet` を全ワーカぶん切り離し、drain の対象として返す（ワーカ数 1 では `CancelSafeJoinSet` 1 個） |
| 完了待ち | 期限内に全ワーカの `JoinSet` を最後まで回収する |
| 強制クローズ | 全ワーカの `JoinSet::shutdown` |
| 停止 | ワーカ数 1 では何もしない（呼び出し側のランタイムで動く）。N ワーカでは各スレッドの `LocalRuntime` を止めて join する |

- ワーカ数 1 の実装（案: `SingleWorker`）は、現行の `CancelSafeJoinSet` と呼び出し側のランタイムをそのまま包む。
  `run_on_worker_with_shutdown` による worker タスク化、外部キャンセル時の detach（`CancelSafeJoinSet` の Drop）、panic の再送出は変えない。
- この trait は利用者向けの拡張点ではない。4 種の拡張点（`Middleware`/`UpgradeHandler`/`RequestGate`/`Interceptor`）は増やさず、シグネチャも変えない。
- feature 境界: 抽象とワーカ数 1 の実装は既定ビルドに置く（feature ゲートなし。振る舞いが現行と同一で、依存・`unsafe`・サイズが増えないことを 8 章で確かめる）。
  N ワーカの実装だけを `#[cfg(feature = "unstable-per-core")]` の内側に置く（#1125。対応する OS の範囲は 11.1）。
  第 1 段では新しい依存も tokio の feature も足さない（core の tokio は `rt`/`net`/`io-util`/`time`/`sync` のまま）。

## 5. 順序契約

### 5.1 最終 shutdown

N ワーカでも次の順序を契約にする。

1. `rebind_rx` を閉じる
2. 現行世代の `shutdown_flag` を true にする
3. `GenerationCancel::fire`
4. `SessionDrain::fire(true)`
5. listener を drop する
6. 共通の期限まで permit の全回収を待つ
7. 超過したら全ワーカの強制クローズを確定させる
8. 診断を通知する
9. ワーカのランタイムを止める

### 5.2 「`SessionDrain` を先にしてからランタイムを止める」

- 定義: 手順 4（発火）は、ワーカのランタイム停止の指示（手順 9）より前に必ず行う。
  WebRTC の `PeerConnection` のドライバはワーカのランタイム上で動きうるため、先にランタイムを止めると close の手順を踏まずに切れてしまう（`ws-cancellation-propagation.md` 11.2）。
- ワーカ数 1: 現行どおり発火だけを行い、完了は待たない（`SessionDrain::fire` は切り離して `tokio::spawn` する）。「`shutdown_grace_period` + ε 以内に戻る」契約を変えない。
- N ワーカ: drain タスクは協調層側のランタイムで動かす。ワーカのランタイムは「drain の完了（`SESSION_DRAIN_CLOSE_TIMEOUT` で有界）」と「共通の grace 期限」の早い方まで止めない。
  これで grace + ε の上限を超えない。実装と試験は #1126。

### 5.3 rebind の世代 drain

旧フラグを立てる → backlog を有界に drain する（`BACKLOG_DRAIN_LIMIT`）→ listener を差し替える（acceptor の 1 か所）→ 全ワーカの旧世代 `JoinSet` を切り離す →
drain タスク（`GenerationCancel::fire` → `SessionDrain::fire(false)` → 世代の期限まで待つ → 超過したら強制クローズ → `RebindDrainGraceExceeded`）。
`run_until` をブロックしない性質を保つ（`rebind.md` 5.1）。

### 5.4 優先順位

shutdown > ワーカ停止 > rebind > accept（`race_shutdown_or_accept`）を協調層でも保つ。ワーカ停止の分岐は accept しないので新規受理を増やさない（13.1 節）。accept の一過性エラーは `ACCEPT_ERROR_BACKOFF` だけ待って継続する（per-core も同じ。13.5 節）。

## 6. 公開・非公開の境界

- **公開 API 面に出さないもの**: 協調層の型、ワーカ集合の trait とその実装、世代の組、`GenerationCancel`/`UpgradeCancel`/`SessionDrain`（現在も `pub(crate)`）、`CancelSafeJoinSet`、grace 期限の時刻、ワーカ ID、ワーカ数（第 1 段）。
  `#[doc(hidden)] pub` での露出も禁止する。
- **第 1 段で変えない公開面**: `Server`/`ServerLimits`（golden の `limits_golden` を含む）、`BoundServer::{run, run_until, rebind_handle}`、`RebindHandle::rebind`、`Server::shutdown_grace_period`、`DiagnosticEvent` の既存 variant、拡張点 4 種。
- **後続で公開面に出しうるもの（本文書では決めない）**:
  - 入口 API の名前と形、ワーカ数 N の上書き設定 → #1125 で確定した（11 章）。
  - `DiagnosticEvent` へのワーカ ID・ループ遅延の variant 追加（`#[non_exhaustive]` なので非破壊） → #1127 で実装した（13 章）。

## 7. 既存設計文書との整合

| 文書 | 継承する契約 | 協調層での置き場所 | 変更 |
|---|---|---|---|
| `graceful-shutdown.md` | 3 章のシーケンス、5 章の permit 全回収、6 章の `JoinSet` による強制クローズ、6.1 の外部キャンセル保護、7 章の keep-alive の早期クローズ（7.1 の Upgrade、7.2 の idle 契約 #518） | 3 章・5.1（手順 1〜8）、4 章（ワーカ数 1 が `CancelSafeJoinSet` を包む） | なし |
| `rebind.md` | 3.1 のハンドル側の bind、3.2 のチャネル容量、4 章の 3-way race、5 章の世代別 drain、5.2 の単一セマフォ、5.4 の WS は `JoinSet` の外、5.5 の shutdown 確定時にチャネルを閉じる、5.6 の idle、7 章の backlog の有界 drain | 3 章（rebind の all-or-nothing）、5.3、5.4 | なし |
| `ws-cancellation-propagation.md` | 3.1 の世代別 `watch`、5.1 の世代構造、5.2 の発火の意味論、5.3 の最終 shutdown で待ちを追加しない、10 章の Reply 中のキャンセル、11.2 の WebRTC への展開（`SessionDrain`） | 3 章（世代の組）、5.1・5.2 | なし（N ワーカで drain をランタイム停止より先にする条件を 5.2 で追加。ワーカ数 1 は不変） |
| `accept-loop-on-worker.md` | `run_on_worker_with_shutdown`、優先順位、外部キャンセル、5 章の既知の差（task_local 等） | 協調層はこのタスクの内側で動く（4 章） | なし |
| `diagnostics-sink.md` | 9 章の grace 超過通知の確定経路 | 3 章（強制クローズ） | なし |
| `per-core-runtime-v2.md`（ADR-3） | 4 章のランタイムの所有、6 章の障害の契約、7 章の全体上限、12 章の段階的な公開 | 3 章・6 章・9 章 | 4 章・12 章に本文書への参照を 1 行ずつ足すだけ（判断は変えない） |

- ADR-3 6 章の fail-fast（ワーカ停止を協調層が検知して shutdown を起動し、入口が `Err` を返す）は、協調層の責務に「ワーカ停止の検知」を足す形で #1127 が実装した（13.1 節）。第 1 段では持たない。
- 矛盾は見当たらない。見つけた場合は既存文書を書き換えず、次の「未解決」に列挙する。
- 未解決: なし。

## 8. ワーカ数 1 の同一性の確認方法（#1123 の受け入れ手順）

1. 既存テストを **無変更** で全件通す。少なくとも `crates/core/tests/` の `graceful_shutdown.rs`・`rebind.rs`・`ws_cancellation.rs`・`webrtc_cancellation.rs`・`accept_on_worker.rs`・`diagnostics.rs`・`websocket_respawn.rs`・`websocket_upgrade*.rs`・`limits_golden.rs`。
   feature 構成は既定・個別・全部（`make test` / `make test-all`）。
2. `git diff` で `crates/*/tests/**` と既存の `#[test]` に変更がないことを確かめる。
3. `AC5`: `cargo tree -p fandhe-backend-core` の差分がない、`unsafe` 件数 0（`scripts/unsafe-triage.sh`）、既定構成のバイナリサイズが増えない。
4. alloc の microbench（`deterministic-microbench.md` のベースライン）が悪化しない。静的ディスパッチと接続ごとの `Box` なしは、このための制約である。
5. 3 OS の matrix と既存の fuzz が通る。接続レベルの差分 fuzz（#1124）が通る。
6. 観測できる順序（診断イベントの順序と文言、`ShutdownGraceExceeded`/`RebindDrainGraceExceeded` の発火条件）は、上の既存テストで担保する。
7. 公開 API と拡張点 trait のシグネチャが変わっていないこと（公開面の `git diff` で確かめる）。

## 9. スコープ外と送り先

- 障害の契約（ワーカ停止の fail-fast・panic の隔離・ループ遅延・N ワーカの accept の backoff）→ #1127 で実装済み（13 章）。ワーカ単位の上限は設けない（13.6 節）
- blocking プールの既定の上限（ADR-3 の既知の制約）・入口 API・N の自動決定 → #1125
- N ワーカへの伝播の実装と試験（`AC12`） → #1126
- 受入テスト → #1128、doc・CHANGELOG → #1129

## 10. セキュリティ考慮事項（OWASP Top 10 の観点）

- A05（設定ミス・リソース枯渇）: `max_connections` を全体の上限に保ち、ワーカごとに上限を割ってワーカ数倍の総量を許さない。grace 期限は 1 点で、ずれによる上限時間の超過を作らない。`limits_golden` の既定値は変えない。
- A04（安全でない設計）: rebind は listener 1 本の差し替えで all-or-nothing、bind の失敗は旧 listener と in-flight に影響しない（fail-closed）。
  `SessionDrain` の発火をランタイム停止より先にし、close の手順を飛ばした切断を作らない。ワーカ停止を黙った容量低下にしない（契約は 13.1 節）。
- A01（アクセス制御）: 協調層の型と trait は `pub(crate)` で、利用者が実装・差し替えできる面と公開契約を増やさない。
- A09（ログと監視）: grace 超過・rebind drain 超過の通知を黙らせない。通知は強制クローズの確定後に送る。診断に peer の詳細・トークン・PII を載せない。
- A06（脆弱な依存）: 第 1 段では依存も tokio の feature も足さない。`LocalPoolHandle`（pre-1.0 の tokio-util）は採らない（ADR-3 12 章）。
- `unsafe`: 協調層に持ち込まない（件数 0 を保つ）。

## 11. N ワーカの起動（#1125）

腕 (b)（accept は 1 か所・listener は 1 本・接続をワーカへ配る）の実装。`SO_REUSEPORT` は腕 (a) の手段で、ADR-3 が腕 (b) を採ったため使わない
（同じ UID の別プロセスによる相乗りも生じない）。

### 11.1 入口と型（型検査と単体の試験は全 OS、実行は Linux だけ）

- OS の範囲: 実装は全 OS で同じものをコンパイルし、型検査と単体の試験（`workers/multi.rs`・`per_core/`）を全 OS で行う。動かせるのは Linux だけで、非 Linux は入口の `bind_per_core` が断る。
  - 実行を Linux に限る理由は変えない。計測と受け入れの試験が Linux だけで、N の決定も cpuset と cgroup を前提にしている（ADR-3 5 章）。
  - 全 OS でコンパイルするのは、ほかの OS 用の空の型を別に保守せず、Linux 以外の開発環境と CI でも型の誤りと試験の失敗を見つけるため。
  - 代償: 非 Linux で `websocket` と `unstable-per-core` を両方有効にすると、使わない keepalive の領域（11.2）の分だけ、接続ごとの future が 48 バイト増える。`unstable-per-core` が無効なら増えない。
- `Server::bind_per_core(addr, PerCoreConfig) -> io::Result<PerCoreServer>`（同期）。非 Linux は最初に `Unsupported` を返し、設定の検証・名前解決・bind・スレッドの起動のどれも行わない。tokio ランタイムの内側からは `Err`（`block_on` の panic を出さない）。
- `PerCoreServer::{local_addr, worker_count, run, run_until}`。`run_until` は呼び出しスレッドを塞ぎ、順序は「ワーカ起動 → 起動ログ → accept 開始」。
- `PerCoreConfig::{workers, max_blocking_threads_per_worker}`。N は `MAX_WORKERS`（1024）を超えたら拒否する（切り詰めない）。
- `PerCoreServer::rebind_handle` と `PerCoreRebindHandle::rebind`（同期）は 12 章。

### 11.2 `MultiWorker`（`crates/core/src/workers/multi.rs`、`pub(crate)`）

- ワーカは専用 OS スレッド上の `LocalRuntime`（`current_thread`）。ADR-3 4 章に従う。スパイクの計測（`benches/adr3-extra.sh`）は `--worker-rt` 指定なしの `current_thread` を使っていた。
- 受け渡しはワーカごとの有界 `mpsc`（容量は `permit_total` + 制御用の余裕）。キュー内の接続は permit を 1 つ持つので接続の `try_send` は `Full` にならない。
  最も active が少ないワーカへ送り（同数は巡回）、渡せなければ他のワーカを試し、全滅なら接続を drop する（permit と fd が戻る）。
- 起動は全ワーカの準備完了まで待つ。途中で 1 本でも失敗したら（準備の報告前の panic を含む）、起動済みのワーカを止めて join してから `Err` を返す（後始末は `MultiWorker::start` の 1 か所）。
- 完了待ち（`Drain`）・強制クローズ（`ForceClose`）・停止は、接続と同じチャネルに FIFO で流す。前の 2 つは対象の世代を引数に持ち、`None` は全世代を指す。応答待ちはワーカが消えていたら「完了」とみなす。時刻と期限は協調層だけで評価する（`drain_generation` は応答待ちを打ち切らない。12 章）。
- `WorkerSet::stop` は async。`MultiWorker` は `WORKER_STOP_WAIT`（200ms）だけスレッドの終了を待ち、超えたら切り離す（grace + ε の契約を保つ）。ワーカは `shutdown_timeout(0)` で止まる。
- `max_connections` は既存の共有セマフォ 1 本のままで全ワーカの全体上限になる。
- least-conn の `active` は `ActiveGuard` で数える。WebSocket へ委譲された後も、`UpgradeCancel` の keepalive 経由でガードをセッションタスクへ引き継ぎ、セッション終了まで計上する（keepalive の領域と処理は `unstable-per-core` が有効なときだけ持ち、無効時は増分を残さない）。
- #1127: ワーカ停止の fail-fast・panic の隔離（13 章）。

### 11.2.1 閉包検査の E ファイル（`docs/design/dependency-graph-contract.md` 4 節の記載）

1. **対象コミット/PR**: PR #1267（#1125）
2. **E ファイルパス**:
   - `crates/core/src/per_core.rs`
   - `crates/core/src/per_core/worker_count.rs`
   - `crates/core/src/per_core/stats.rs`（#1127。統計セルと snapshot。同じ理由で E）
3. **閉じない理由**: いずれも `crates/core` 内の新規モジュール（N ワーカ起動の入口と N の決定）で、既存の拡張点 4 種（`Middleware` / `UpgradeHandler` / `RequestGate` / `Interceptor`）のどれの実装でもなく、A〜D に収まらないため E に分類される。`workers.rs`・`workers/multi.rs`・`diagnostics.rs` と同じ扱い。
4. **正当性根拠**: 拡張点の契約と依存方向（plugin → core の一方向）は変えない。`unstable-per-core` feature 配下に閉じ、無効時はコード・依存を含めない。

### 11.3 N の決定と起動ログ

- 上書きがなければ `std::thread::available_parallelism()`。Linux の std は `sched_getaffinity` の CPU 数と cgroup の quota（v2 は `cpu.max` を祖先まで辿った最小、v1 は `cfs_quota_us`/`cfs_period_us`）の小さい方を切り捨てで返す。
  限界: 呼び出しスレッドが CPU に固定されていると少なめ、sandbox で cgroup fs が読めないと多めに出る。失敗したら 1。
- 根拠（`Cpus_allowed_list`・cgroup v2 の `cpu.max`）は報告用に別に読む。固定パス・サイズ上限つきで、読めなければ `None`（fail-open）。N の決定には使わない。
- 起動ログは `DiagnosticEvent::PerCoreWorkersResolved`（数値だけ。cgroup のパスは載せない）。

### 11.4 blocking プールの既定の上限

ワーカあたり 2（#1238 の「blocking 2 本」、W=2 の 1 点だけを計測。他の値は未計測で暫定）。代償は p50 の +35%（#1238）。`max_blocking_threads_per_worker` で上書きできる。
acceptor のランタイムは tokio の既定のまま。

### 11.5 tokio の下限

core の tokio を `1.51` 以上に上げた（`LocalRuntime` の安定化）。`Cargo.lock` は 1.54.1 のまま。

## 12. N ワーカへの伝播（#1126）

shutdown・世代キャンセル・`SessionDrain`・rebind は協調層が 1 か所で発火し、全ワーカへ届ける。ワーカは listener・世代フラグ・キャンセルを持たない。

- **期限は 1 点**: `Coordinator::shutdown` は `grace_deadline` を 1 回だけ計算し、permit の全回収と `SessionDrain` の完了待ちで共有する。ワーカごと・処理ごとの `timeout(grace)` は作らない。`run_until` は grace + ε で戻る。
- **`drain_generation` の修正**: `MultiWorker::drain_generation` は `WORKER_STOP_WAIT` で打ち切らない。期限は `spawn_generation_drain` の `within_grace`（世代ごとに 1 点）だけで評価する。打ち切ると未完了でも「完了」と見なされ、旧世代の強制クローズと `RebindDrainGraceExceeded` が走らない。
- **`SessionDrain` の順序**: `WorkerSet::AWAIT_SESSION_DRAIN_BEFORE_STOP` が真（`MultiWorker`）なら、`SessionDrain::fire_tracked` の完了を共通の期限まで待ってから `stop` する（5.2）。ワーカ数 1 は偽で、現行どおり待たない。
- **per-core の rebind**: `PerCoreRebindHandle::rebind` は名前解決だけを呼び出しスレッドで同期に済ませ、acceptor のランタイムの `Handle::block_on` で既定の経路の `RebindHandle::rebind` を呼ぶ。listener は acceptor の reactor に登録され、`SO_REUSEADDR` と backlog（`Server::listen_backlog` の設定値、既定 1024）の扱いは既定の経路と同じになる。`Handle::block_on` は `current_thread` のランタイムの IO とタイマを進めないため、この経路に IO やタイマの待ちを足さない（残る待ちはチャネルの送信と応答だけ）。bind・登録の失敗は送る前に `Err` を返すので、旧 listener と in-flight は変わらない。差し替えは acceptor の 1 か所で起き、旧世代は全ワーカぶんまとめて切り離す。「一部のワーカだけ新アドレス」は構造上できない。
- **`Server::webrtc` と併用は拒否のまま**: 順序は実装したが、WebRTC のドライバがワーカの `LocalRuntime` で動く構成と、ランタイムをまたぐ close の完遂は未検証。単体試験は `#[cfg(test)]` の差し込み口で順序と有界性を確かめる。実セッションの通しの検証と拒否の解除は別イシュー候補。
- **backlog の回収**: rebind（旧世代として）と最終 shutdown（現行世代として）は、どちらも `Coordinator::serve_backlog` で accept 待ちを有界に回収し、ワーカへ渡す。
- **試験**: 協調層の順序は `workers.rs` の単体試験、`drain_generation` の回帰と起動失敗の後始末は `workers/multi.rs`、全体上限・強制クローズ・WS 世代キャンセル・rebind の成功と失敗・grace 超過は `crates/core/tests/per_core_propagation.rs`。

## 13. 障害の契約と観測（#1127）

ADR-3 の 6 章（障害の契約）・16 章（A04・A09）・AC-L3-1 の実装。対象は `unstable-per-core` だけで（実行できるのは Linux だけ。11.1）、既定経路の増分は「常に `Pending` を返す `poll_failure` 1 回」と accept 失敗の処理の関数切り出し（挙動は同じ）に限る。

### 13.1 ワーカ停止は fail-fast

- 検知: `WorkerSet::poll_failure`。`MultiWorker` は `stop` より前にワーカスレッドの `done` が解決したら（正常終了か panic かを問わず）`WorkerFailure` を 1 度だけ返す。dispatch で受信側の閉鎖（`Closed`）を見たときも記録する。`SingleWorker` は常に `Pending`。
- 手順: 診断 `PerCoreWorkerStopped { worker }` → rebind チャネルを閉じてループを抜ける → **既存の `Coordinator::shutdown`**（listener を drop し、共通の grace まで in-flight を完走させ、超過分は強制クローズ）→ `Err`。独自の停止手順は持たない。
- 理由: listener を先に閉じるので容量の低下は外から見え、黙らない。生き残りの接続を RST で切らず、`SessionDrain` を先に・ランタイム停止を後にする順序も保つ。再起動と縮退は採らない（協調層の状態を増やさない）。
- shutdown の手順の途中で別のワーカが死んだ場合も、`stop` の前に `failed_worker` で確かめて `Err` にし、通知する。
- 停止したワーカの permit と fd は、巻き戻しで `LocalRuntime` と `JoinSet` が drop されて戻る。戻らなければ grace 超過の強制クローズが有界性を守る。
- `panic = "abort"` ではワーカの panic でプロセスごと落ちるため、黙った容量低下は起きない。

### 13.2 ハンドラ panic の隔離

接続ごとに `JoinSet` へ spawn し、panic は `JoinError` として回収時に捨てる（`unhandled_panic` には頼らない）。同じワーカの他の接続にも他のワーカにも影響しない。`tests/per_core_failure.rs` で確かめる。

### 13.3 ループ遅延の監視

ワーカ上のタスクは 50ms（`SAMPLE_INTERVAL`）ごとに heartbeat・tick の超過・busy 率を atomic へ書くだけで、**判定は acceptor 側**で行う（塞がっている間はワーカ側から報告できないため）。acceptor は `poll_failure` の中で同じ周期の `Interval` を進め、heartbeat の超過が閾値以上になった時点で `PerCoreWorkerLoopLag { worker, lag, threshold }` を 1 回だけ出す（エッジトリガ。下回ったら再通知できる）。診断の呼び出し文脈は従来どおり acceptor と drain タスクだけ。

閾値は `PerCoreConfig::loop_lag_threshold`（既定 100ms は**暫定・未計測**。範囲は 50ms 以上 60s 以下で、外は `InvalidInput`。無効化の設定は設けない）。間隔と閾値は #1128・#1130 の計測で見直す。

### 13.4 統計（AC-L3-1）

`PerCoreServer::stats_handle()`（run の前に取る）→ `PerCoreStatsHandle::snapshot()`（pull 型）。ワーカごとに接続数・busy 率（直近の完了した 1s 窓、`worker_total_busy_duration`。tokio 1.45 で安定化済みで `tokio_unstable` は不要。64 bit atomic が無い環境では `None`）・poll 遅延と最大値を持つ。`connection_imbalance()` / `busy_imbalance()` は最大 / 平均で、無負荷・ワーカ 0 本・未計測は `None`（1.0 を詐称しない）。`Display` で出力できる。ワーカ ID はスレッド名 `fandhe-per-core-w{id}` と同じ。

### 13.5 accept 失敗の backoff

accept は acceptor の 1 か所だけで、per-core も既定と同じ `run_loop_with` を通る。失敗時の「permit を戻す → `AcceptFailed` → 10ms 待つ」は `on_accept_error` の 1 か所で、単体試験（時刻停止下）で順序と値を固定した。

### 13.6 ワーカ単位の接続上限は設けない

ADR-3 の 7 章・13 章の決定どおり、`max_connections` は全体の上限 1 つのまま。ワーカ数倍の総量を許す内訳は入れず、設定項目も足さない。導入する条件は「AC-L3-2 の計測（#1128）で、偏りの比または p99 が文書化した上限を超えたとき」。

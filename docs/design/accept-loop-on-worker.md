# accept ループを tokio の worker で回す設計（イシュー #1203）

## 1. 背景

`#[tokio::main]` の本体で `bound.run().await` を直接 await すると、accept ループは worker ではなく
`block_on` を回すスレッド（main）で動く。接続を毎回張り直す負荷では main と worker の間の受け渡し
（起床・休止）で vCPU に空きが出て、RPS が約 3〜4% 下がる。出典は
`benches/reports/issue1107-s3-m5-reconnect-diag.md`（GCP c3-standard-8、サーバは 1 物理コア）。
この書き方は `docs/guide/getting-started.md` と `crates/core/examples/*` の典型なので、利用者に
書き換えを求めず、コア側で対処する。

## 2. 案の比較

| 観点 | A: `run_until` 内で accept を worker へ載せる | B: doc・examples で `tokio::spawn` を勧める |
|---|---|---|
| 効く範囲 | 全利用者 | doc を読んで書き換えた利用者のみ |
| 公開 API | シグネチャ不変 | 不変 |
| 利用者の手間 | なし | あり |
| 保守 | 内部に spawn 1 段 | doc の維持のみ |

`run_until<F: Future<Output = ()>>` には `Send + 'static` 制約がなく、全体を `tokio::spawn` すると
シグネチャを壊す。そのため **A の分割形** を採る。

## 3. 採用した構造

- `shutdown` Future は呼び出し側（外側の Future）で poll し続ける。
- accept・rebind・最終 drain の本体（`run_loop`、所有値のみ）を `tokio::spawn` する。
- shutdown の完了は `oneshot` でタスクへ中継する。中継用の送信側の drop は shutdown 扱いにしない。
- 実装は非公開の `run_on_worker_with_shutdown`（`crates/core/src/server.rs`）。

## 4. 契約への影響

- graceful shutdown・rebind 世代 drain・診断シンク: 同じコードがタスク内で動く。順序・文言は不変。
  emit 元が worker スレッドになるだけ。
- `current_thread` で最後の await として呼ぶ場合: 外側は shutdown 後もタスクの完了まで待つため、
  grace 待ち・強制クローズ・`ShutdownGraceExceeded` の通知は戻る前に終わる
  （`docs/design/diagnostics-sink.md` 9 節）。
- panic: `resume_unwind` で呼び出し側へ再送出する。cancel 由来の `JoinError` は `io::Error` で返す。
- 外部キャンセル（`select!` 等）: `AbortOnDrop` がタスクを abort する。in-flight 接続は
  `CancelSafeJoinSet` により従来どおり detach される。

## 5. 既知の差

- 外部キャンセル時に listener が閉じるのは、drop と同時ではなくランタイムが abort を処理した時点。
- shutdown 完了から中継がタスクへ届くまでの短い窓で accept が 1 件入りうる。その接続は
  既存の `shutdown_flag` 契約（1 リクエストで `Connection: close`、Upgrade は 503）に合流する。
- ループが別タスクになるため、呼び出し側の文脈は引き継がれない。`TASK_LOCAL.scope(v, bound.run())` の
  tokio `task_local` と `.instrument(span)` の tracing span は accept ループから見えず、そこから呼ばれる
  診断シンク（`Diagnostics`）は参照できない（未設定の `task_local` の `with` は panic する）。
  必要な値はシンクの構築時に捕捉すること。
- shutdown > rebind > accept の優先順位はタスク内で保たれる。

## 6. 他の設計との関係

`per-core-runtime-decision.md` の軸 A（`SO_REUSEPORT` の per-core accept）とは独立で、妨げない。
`benches/reject` の `run_on_worker` は M5 の測り方を変えないため残す。

## 7. 計測

結果は `benches/reports/issue1203-accept-on-worker.md`（正本 JSON は同名の `.json`）。
GCP の c3-standard-8（サーバは 1 物理コア、ループバック）で `core-bench` を A/B し、接続を毎回張り直す
負荷の RPS は変更後が +4.32%（10 ラウンドの対ごとの中央値、範囲 +3.88〜+5.19%、エラー 0）。
受け入れ条件「接続を毎回張り直す負荷で RPS が下がらない（改善幅を記録）」は**充足**。
keep-alive は −0.14%（範囲 −0.67〜+0.19%）で、ばらつきと分けられない大きさ。

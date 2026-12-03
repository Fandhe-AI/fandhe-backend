//! 非同期・バッファ済み I/O を既定とするグローバルサブスクライバの初期化
//! （TASK-10.1、AGENTS.md「規約: ミドルウェア非同期 I/O 必須化」）。

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::fmt::MakeWriter;

/// [`init_tracing`] が受け取る出力先設定。
///
/// `Stdout`（既定）は運用時のログ収集パイプライン（`stdout` を収集する
/// コンテナランタイム等）を想定する。ファイル出力は本タスクのスコープ外
/// （必要になった場合は別 Issue で `tracing_appender::rolling` を追加する。
/// `.claude/rules/out-of-scope-tracking.md`）。
#[derive(Debug, Clone, Copy, Default)]
pub enum TracingOutput {
    /// 標準出力へ非同期・バッファ済みで書き込む（既定）。
    #[default]
    Stdout,
}

/// `tracing-appender` の `non_blocking` writer を既定とするグローバルサブスクライバを初期化する。
///
/// # 契約（呼び出し元が守るべき不変条件）
///
/// - 戻り値の [`WorkerGuard`] は**プロセス終了までスコープを保持し続けること**。drop されると
///   non-blocking writer のフラッシュスレッドが停止し、以降の `tracing` 呼び出しがログを出力
///   しなくなる。典型的には `main` のローカル変数（`let _guard = init_tracing(config);`）で保持する
/// - 非同期・バッファ済み writer は**バックプレッシャ時にイベントを破棄する（lossy）**。有界チャネルが
///   満杯になると、呼び出し側をブロックせずイベントが黙って失われる。ドロップ件数は
///   `NonBlocking::error_counter().dropped_lines()` で観測でき、実測は
///   `crates/plugin-tracing/tests/backpressure.rs`、欠落率と許容基準は
///   `benches/reports/task-10.6-tracing-backpressure.md` を参照。セキュリティ監査イベント等、欠落を
///   許容できないログは本関数（lossy）の対象外とし、同レポート「許容基準」節の代替設計（ブロッキング
///   経路・同期書き込み）を検討すること
/// - グローバルサブスクライバの登録（`tracing::subscriber::set_global_default`）はプロセスにつき 1 回だけ
///   成功する。2 回目以降の失敗は panic にもエラー伝播にもせず、既存の登録をそのまま使わせる
///   （`.claude/rules/coding-rust.md` の「panic はライブラリ境界を越えさせない」方針）
///
/// # Examples
///
/// ```no_run
/// use fandhe_backend_plugin_tracing::{init_tracing, TracingOutput};
///
/// // 実際のプロセスでは戻り値をプロセス終了まで保持する
/// // （doc test はグローバルサブスクライバ登録の副作用があるため no_run）。
/// let _guard = init_tracing(TracingOutput::Stdout);
/// ```
#[must_use = "戻り値の WorkerGuard を drop すると非同期 writer のフラッシュスレッドが停止し、以降のログが失われる（本関数 doc の契約セクションを参照）"]
pub fn init_tracing(output: TracingOutput) -> WorkerGuard {
    let (writer, guard) = make_non_blocking_writer(output);
    let subscriber = tracing_subscriber::fmt().with_writer(writer).finish();

    // 2 回目以降の呼び出しでの失敗（既にグローバルサブスクライバが登録済み）は
    // 意図的に無視する。上記契約セクションを参照。
    let _ = tracing::subscriber::set_global_default(subscriber);

    guard
}

/// `output` に応じた `non_blocking` writer を組み立てる。
///
/// 現状 `Stdout` のみだが、将来の出力先追加（ファイル出力等）時にこの関数だけを
/// 拡張すれば済むよう分離しておく（ファイル出力対応自体は TASK-10.6・#90 の
/// スコープ外、`benches/reports/task-10.6-tracing-backpressure.md`「スコープ外」節）。
fn make_non_blocking_writer(
    output: TracingOutput,
) -> (
    impl for<'a> MakeWriter<'a> + Send + Sync + 'static,
    WorkerGuard,
) {
    match output {
        TracingOutput::Stdout => {
            let (non_blocking, guard): (NonBlocking, WorkerGuard) =
                tracing_appender::non_blocking(std::io::stdout());
            (non_blocking, guard)
        }
    }
}

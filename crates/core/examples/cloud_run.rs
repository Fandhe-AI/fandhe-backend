//! Cloud Run で動かす最小構成の example（イシュー #967）。
//!
//! `examples/graceful_shutdown.rs` との違いは Cloud Run の実行契約に合わせた
//! 次の 5 点のみ。
//!
//! - 待ち受けポートを環境変数 `PORT` から読む（未設定時は 8080。Cloud Run は常に設定する）。
//!   `1..=65535` の整数として解釈できない値（非 UTF-8・`0` を含む）は起動を失敗させる
//!   （fail-closed、別ポートへ黙って切り替えない。`0` は OS 任せの割り当てになるため拒否）
//! - 全インターフェース（`0.0.0.0`）で待ち受ける
//! - 停止の合図は SIGTERM（Unix。SIGINT も受ける。Windows は Ctrl-C のみ）
//! - 猶予は 8 秒。Cloud Run は SIGTERM の 10 秒後に SIGKILL を送るため、
//!   接続処理に使う猶予（`Server::shutdown_grace_period`）と、猶予超過後の診断通知待ち
//!   （最大 200 ms）・出力完了待ち（`FLUSH_WAIT`、最大 500 ms）の合計を 10 秒未満に
//!   収める（プロセス全体の停止予算。診断待機中に SIGKILL を受けないようにする）。
//!   合計 8.7 秒の残り約 1.3 秒は、合計に含まれないシグナル受信から drain 開始までと
//!   強制クローズの時間の余裕であり、猶予を調整するときも同様の余裕を残す
//!
//! - 診断シンクは既定の `StderrDiagnostics` を使わず非ブロッキングのシンクを登録する。
//!   既定シンクは猶予超過時の強制クローズ後に同期 `eprintln!` するため、stderr が
//!   詰まるとプロセス終了が止まり SIGKILL に至りうる。ここでは有界チャネルへ
//!   `try_send`（満杯なら破棄）し、別スレッドが出力する。終了前に出力完了を
//!   `FLUSH_WAIT`（500 ms）を上限に待ち、猶予超過の診断が失われにくいようにする
//!
//! 安全性の注意: `0.0.0.0` での待ち受けは Cloud Run の前段プロキシ（TLS 終端を担う）の
//! 背後で動かす前提である。手元で動かすと同じネットワークの他の機器から到達できるため、
//! ローカル確認は `127.0.0.1` 経由の curl に留め、信頼できないネットワークでは動かさない。
//!
//! 動作確認手順（起動・応答・SIGTERM での正常終了・不正な `PORT` の拒否を確認する）:
//! ```text
//! $ cargo build --example cloud_run -p fandhe-backend-core
//! $ PORT=8081 cargo run -q --example cloud_run -p fandhe-backend-core &
//! $ pid=$!
//! $ curl -i --retry 10 --retry-delay 1 --retry-connrefused --max-time 2 http://127.0.0.1:8081/
//! $ kill -TERM "$pid"
//! $ wait "$pid"; echo "終了コード=$?"
//! $ PORT=abc cargo run -q --example cloud_run -p fandhe-backend-core
//! ```
//!
//! curl は 200 と本文 `fandhe-backend: cloud_run example` を返し、`wait` はすぐに戻って
//! 終了コード 0 を表示する。最後の `PORT=abc` は起動に失敗する。バイナリの起動に
//! `cargo run` を使うのは、`CARGO_TARGET_DIR` 等で出力先が変わっても今回ビルドした
//! ものを実行するため。猶予超過時の強制クローズは `crates/core/tests` の graceful
//! shutdown のテストで検証しており、この手順の対象外とする。

use std::io::{self, Write};
use std::net::SocketAddr;
use std::sync::mpsc::TrySendError;
use std::time::{Duration, Instant};

use fandhe_backend_core::Server;
use fandhe_backend_core::diagnostics::{DiagnosticEvent, Diagnostics};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;

/// Cloud Run が SIGTERM から SIGKILL までに与える猶予は 10 秒。それを超えない
/// よう 8 秒とする（仕様変更への追随はこの定数と doc の 1 箇所で行う）。
const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);

/// `PORT` 未設定時にローカル実行で使う待ち受けポート。
const DEFAULT_PORT: u16 = 8080;

/// 診断キューの容量。猶予超過の診断は高々数件（accept 失敗等の連発に備えて
/// 余裕を持たせた 64）で、満杯時は破棄するため stderr 詰まり時もメモリは有界。
const DIAG_QUEUE_CAPACITY: usize = 64;

/// 終了前に診断の出力完了を待つ上限。SIGKILL（SIGTERM の 10 秒後）に対し
/// `SHUTDOWN_GRACE` + 診断通知待ち（最大 200 ms）+ この値が収まる長さにする。stderr が詰まっても超過しない。
const FLUSH_WAIT: Duration = Duration::from_millis(500);

/// 診断キューが満杯のときに flush の合図の送信を再試行する間隔。
const FLUSH_RETRY_INTERVAL: Duration = Duration::from_millis(5);

/// 診断スレッドへ送るメッセージ。
enum Msg {
    /// 出力する 1 行。
    Line(String),
    /// これより前の行の出力完了を通知してほしい合図。
    Flush(std::sync::mpsc::SyncSender<()>),
}

/// 診断を有界チャネルへ `try_send` し、別スレッドで stderr へ出す非ブロッキングシンク。
///
/// `report` は待たない（満杯・受信側不在なら破棄）ため、stderr が詰まっても
/// 強制クローズ後のプロセス終了を妨げない。出力スレッドは main 終了で破棄されるため、main が終了前に `flush_diagnostics` で有界に待つ。
struct NonBlockingDiagnostics {
    tx: std::sync::mpsc::SyncSender<Msg>,
}

impl NonBlockingDiagnostics {
    fn spawn() -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Msg>(DIAG_QUEUE_CAPACITY);
        std::thread::spawn(move || {
            for msg in rx {
                match msg {
                    Msg::Line(line) => {
                        // 書き込み失敗（stderr 閉鎖等）で panic させず、その行だけ破棄する
                        let _ = writeln!(std::io::stderr(), "{line}");
                    }
                    Msg::Flush(ack) => {
                        let _ = ack.try_send(());
                    }
                }
            }
        });
        Self { tx }
    }

    /// 送信側のハンドルを複製する（終了前の flush 用）。
    fn handle(&self) -> std::sync::mpsc::SyncSender<Msg> {
        self.tx.clone()
    }
}

/// 診断スレッドが先行する行を出し終えるのを `FLUSH_WAIT` を上限に待つ。
///
/// 受理済みの診断がキューの最後の枠を埋めていても失わないよう、満杯の間は合図の送信を
/// 再試行する。送信と完了待ちは同じ期限を共有するため、合計は `FLUSH_WAIT` を超えない。
/// スレッド不在なら即座に、stderr 詰まりなら期限で諦めて戻る。
fn flush_diagnostics(tx: &std::sync::mpsc::SyncSender<Msg>) {
    let deadline = Instant::now() + FLUSH_WAIT;
    let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let mut flush = Msg::Flush(ack_tx);
    loop {
        match tx.try_send(flush) {
            Ok(()) => break,
            Err(TrySendError::Disconnected(_)) => return,
            Err(TrySendError::Full(msg)) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return;
                }
                flush = msg;
                std::thread::sleep(FLUSH_RETRY_INTERVAL.min(remaining));
            }
        }
    }
    let _ = ack_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
}

impl Diagnostics for NonBlockingDiagnostics {
    fn report(&self, event: &DiagnosticEvent<'_>) {
        let _ = self.tx.try_send(Msg::Line(event.to_string()));
    }
}

/// `PORT` 環境変数の値から待ち受けアドレス（`0.0.0.0:<port>`）を作る。
///
/// 未設定（`NotPresent`）なら既定ポート。非 UTF-8・空文字・非数字・`0`・範囲外は
/// すべて `InvalidInput` で拒否する（`0` は OS が別の空きポートを割り当てるため不可）。
fn listen_addr(port_env: Result<String, std::env::VarError>) -> io::Result<SocketAddr> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "PORT は 1〜65535 の整数（UTF-8）で指定してください",
        )
    };
    let port = match port_env {
        Err(std::env::VarError::NotPresent) => DEFAULT_PORT,
        Err(std::env::VarError::NotUnicode(_)) => return Err(invalid()),
        Ok(raw) => match raw.parse::<u16>() {
            Ok(0) | Err(_) => return Err(invalid()),
            Ok(p) => p,
        },
    };
    Ok(SocketAddr::from(([0, 0, 0, 0], port)))
}

/// 停止シグナルを待つ Future を返す。登録失敗は `io::Error` で返す。
///
/// 登録は待ち受け開始（`bind`）より前に済ませる。起動済みと見なした相手からの
/// SIGTERM が既定動作でプロセスを即死させる競合を避けるため。
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        // ここで同期ログを出すと stdout 詰まりで drain 開始が遅れうるため、即完了する
        tokio::select! {
            _ = term.recv() => {},
            _ = int.recv() => {},
        }
    })
}

/// Windows には SIGTERM がないため Ctrl-C のみに縮退する。
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let addr = listen_addr(std::env::var("PORT"))?;
    let shutdown = shutdown_signal()?;

    let router = Router::new().route("GET", "/", |_head, _body| {
        Response::new(200, b"fandhe-backend: cloud_run example\n".to_vec())
    });
    let sink = NonBlockingDiagnostics::spawn();
    let flush_tx = sink.handle();
    let server = Server::new()
        .handler(router)
        .shutdown_grace_period(SHUTDOWN_GRACE)
        .diagnostics(sink);
    let bound = server.bind(addr).await?;

    // 標準出力が滞留すると同期 println! が停止処理とプロセス終了を塞ぎ、
    // Cloud Run の SIGKILL まで待たされうるため、ログは出さない。
    let result = bound.run_until(shutdown).await;
    // 猶予超過の診断は try_send までしか待たれないため、出力完了を有界で待つ
    flush_diagnostics(&flush_tx);
    result
}

//! Cloud Run で動かす最小構成の example（イシュー #967）。
//!
//! `examples/graceful_shutdown.rs` との違いは Cloud Run の実行契約に合わせた
//! 次の 4 点のみ。
//!
//! - 待ち受けポートを環境変数 `PORT` から読む（未設定時は 8080。Cloud Run は常に設定する）。
//!   数値（`u16`）として解釈できない値は起動を失敗させる（fail-closed、別ポートへ黙って
//!   切り替えない）
//! - 全インターフェース（`0.0.0.0`）で待ち受ける
//! - 停止の合図は SIGTERM（Unix。SIGINT も受ける。Windows は Ctrl-C のみ）
//! - 猶予は 8 秒。Cloud Run は SIGTERM の 10 秒後に SIGKILL を送るため、
//!   `Server::shutdown_grace_period` を 10 秒未満にして、処理中の要求や idle な
//!   keep-alive 接続の完了待ちが SIGKILL に先を越されないようにする
//!
//! 安全性の注意: `0.0.0.0` での待ち受けは Cloud Run の前段プロキシ（TLS 終端を担う）の
//! 背後で動かす前提である。手元で動かすと同じネットワークの他の機器から到達できるため、
//! ローカル確認は `127.0.0.1` 経由の curl に留め、信頼できないネットワークでは動かさない。
//!
//! 動作確認手順:
//! ```text
//! $ PORT=8081 cargo run --example cloud_run -p fandhe-backend-core
//! $ curl -v http://127.0.0.1:8081/   # 200 応答
//! $ kill -TERM <pid>                  # 猶予（8 秒）以内に終了する
//! $ PORT=abc cargo run --example cloud_run -p fandhe-backend-core   # 起動失敗
//! ```

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;

/// Cloud Run が SIGTERM から SIGKILL までに与える猶予は 10 秒。それを超えない
/// よう 8 秒とする（仕様変更への追随はこの定数と doc の 1 箇所で行う）。
const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);

/// `PORT` 未設定時にローカル実行で使う待ち受けポート。
const DEFAULT_PORT: u16 = 8080;

/// `PORT` 環境変数の値から待ち受けアドレス（`0.0.0.0:<port>`）を作る。
///
/// 未設定なら既定ポート。空文字・非数字・範囲外はすべて `InvalidInput` で拒否する。
fn listen_addr(port_env: Option<&str>) -> io::Result<SocketAddr> {
    let port = match port_env {
        None => DEFAULT_PORT,
        Some(raw) => raw.parse::<u16>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "PORT は 0〜65535 の整数で指定してください",
            )
        })?,
    };
    Ok(SocketAddr::from(([0, 0, 0, 0], port)))
}

/// 停止シグナルを待つ Future を返す。登録失敗は `io::Error` で返す。
///
/// 登録は待ち受け開始（ログ出力）より前に済ませる。起動済みと見なした相手からの
/// SIGTERM が既定動作でプロセスを即死させる競合を避けるため。
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        let name = tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = int.recv() => "SIGINT",
        };
        println!("received {name}, starting graceful shutdown");
    })
}

/// Windows には SIGTERM がないため Ctrl-C のみに縮退する。
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
        println!("received Ctrl-C, starting graceful shutdown");
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let port_env = std::env::var("PORT").ok();
    let addr = listen_addr(port_env.as_deref())?;
    let shutdown = shutdown_signal()?;

    let router = Router::new().route("GET", "/", |_head, _body| {
        Response::new(200, b"fandhe-backend: cloud_run example\n".to_vec())
    });
    let server = Server::new()
        .handler(router)
        .shutdown_grace_period(SHUTDOWN_GRACE);
    let bound = server.bind(addr).await?;
    println!("listening on http://{}", bound.local_addr()?);

    bound.run_until(shutdown).await
}

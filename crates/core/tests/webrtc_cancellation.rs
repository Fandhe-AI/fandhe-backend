//! 世代キャンセル機構の WebRTC 配線（コア側）の統合テスト（WS 側は `ws_cancellation.rs`）。
//!
//! `webrtc` feature（`crates/plugin-webrtc`、パスインターセプト型）で、最終 graceful shutdown と rebind 世代 drain が
//! `crate::plugin::SessionDrain::fire` を呼んでも、コアの accept ループ・シグナリング処理が壊れないことを検証する。
//!
//! 実セッションの検証は責務外。`SessionDrain::fire` が実 `PeerConnection` を close する振る舞い
//! （`WebRtcConfig::begin_terminal_drain`・`take_active_peers`・`activate_slot` のフェイルクローズ判定）は
//! `crates/plugin-webrtc/tests/session_drain.rs` が実 ICE/DTLS で検証し、core には `webrtc-rs` 由来の
//! dev-dependency を持ち込まない（`plugin_boundary_webrtc.rs` と同じ方針）。
//!
//! - `final_shutdown_completes_with_webrtc_registered`: `Server::webrtc` 登録済み・Active 接続 0 件で
//!   最終 shutdown しても `run_until` が grace 内に終了する（空レジストリへの `fire(true)` は安全な
//!   no-op、`docs/design/ws-cancellation-propagation.md` 10 節）
//! - `rebind_keeps_webrtc_signaling_available_on_new_generation`: rebind（`fire(false)` が同時発火）後も
//!   新世代アドレスへの `POST /rtc/offer` が処理される（フェイルクローズの誤爆で機能停止しない）

#![cfg(feature = "webrtc")]

use std::time::Duration;

use fandhe_backend_core::Server;
use fandhe_backend_plugin_webrtc::WebRtcConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

/// 不正な Offer（JSON パース不能）を `addr` の `POST /rtc/offer` へ送り、ステータス行を
/// 返す。実 ICE/DTLS ハンドシェイクを伴わないため `webrtc` クレートを要求しない
/// （`try_handle_rtc_offer` の入力検証経路のみを駆動する。
/// `crates/plugin-webrtc/src/handler.rs::tests::invalid_json_offer_is_rejected` と
/// 同型の入力）。この経路は `reserve_slot` → JSON パース失敗 → `release_slot` で
/// 完結し `activate_slot`（Active 化）までは到達しないが、「コアの配線がプラグインへ
/// 正しく到達し続けていること」の確認には十分である。
async fn post_invalid_offer(addr: std::net::SocketAddr) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let body = b"not json";
    let raw = format!(
        "POST /rtc/offer HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(raw.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .unwrap()
            .unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8(buf).unwrap();
    text.lines().next().unwrap_or("").to_string()
}

/// `Server::webrtc` 登録済み（Active な接続は 0 件）の状態で最終 graceful shutdown
/// を発火しても、`SessionDrain::fire(true)`（`crate::plugin::SessionDrain`、
/// イシュー #498）が空レジストリに対して安全に no-op で完了し、`run_until` が
/// grace 期間内に正常終了することを確認する（既存の grace・強制クローズ機構への
/// 非破壊性、受け入れ基準 4「pay-for-what-you-use・既存機構の非退行」）。
#[tokio::test(flavor = "multi_thread")]
async fn final_shutdown_completes_with_webrtc_registered() {
    let grace = Duration::from_secs(5);
    let server = Server::new()
        .webrtc(WebRtcConfig::new())
        .shutdown_grace_period(grace);
    let bound = server.bind("127.0.0.1:0").await.unwrap();

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let run_task = tokio::spawn(async move {
        bound
            .run_until(async {
                let _ = shutdown_rx.await;
            })
            .await
    });

    shutdown_tx.send(()).unwrap();

    timeout(grace, run_task)
        .await
        .expect("run_until は grace 期間内に終了するはず")
        .expect("run_until タスクが panic しないこと")
        .expect("run_until は Ok(()) を返すはず");
}

/// rebind（イシュー #485/#488、旧世代 drain で `SessionDrain::fire(false)` が
/// 同時に発火する、イシュー #498）後も、新世代アドレスへの WebRTC シグナリングが
/// 引き続き正常に処理されることを確認する（`WebRtcConfig` は世代を跨いで共有され、
/// `fire(false)` は終端 drain フラグを立てないため、新規シグナリングの受理には
/// 影響しないはずという設計契約の検証）。
#[tokio::test(flavor = "multi_thread")]
async fn rebind_keeps_webrtc_signaling_available_on_new_generation() {
    let grace = Duration::from_secs(5);
    let server = Server::new()
        .webrtc(WebRtcConfig::new())
        .shutdown_grace_period(grace);
    let mut bound = server.bind("127.0.0.1:0").await.unwrap();
    let rebind = bound.rebind_handle();

    let run_task = tokio::spawn(async move { bound.run().await });

    let new_addr = timeout(Duration::from_secs(5), rebind.rebind("127.0.0.1:0"))
        .await
        .expect("rebind はタイムアウトせず完了するはず")
        .expect("bind 可能な新アドレスへの rebind は成功するはず");

    // 新世代アドレスへのシグナリングが引き続き処理される（フォールスルーせず
    // try_intercept が到達する）ことを、入力検証経路の応答で確認する。
    let status_line = timeout(Duration::from_secs(5), post_invalid_offer(new_addr))
        .await
        .expect("新世代アドレスへのシグナリングは有界時間内に応答するはず");
    assert!(
        status_line.starts_with("HTTP/1.1 400"),
        "実際: {status_line}"
    );

    run_task.abort();
}

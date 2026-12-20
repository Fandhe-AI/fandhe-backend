//! 接続タスクの future の大きさに上限を設ける回帰テスト（イシュー #1375）。
//!
//! future は接続ごとにヒープへ確保されるため、太るとそのまま 1 接続あたりのメモリが増える。

use std::future::Future;
use std::pin::Pin;

use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
use fandhe_backend_plugin_websocket::{WebSocketConfig, handle_upgrade_with_peer_addr};

/// 上限（バイト）。実測は約 3 KB で、ツールチェーン差の余裕を含む。
///
/// 超えたときは上限を上げる前に、await をまたぐ配列や、`async fn` の入れ子による
/// 引数の二重保持がないかを `-Zprint-type-sizes`（nightly）で確かめる。
const MAX_FUTURE_BYTES: usize = 4096;

#[test]
fn connection_future_stays_small() {
    let request = b"GET /ws HTTP/1.1\r\nHost: example.com\r\n\r\n";
    let head = match parse_request_head(request).expect("request should parse") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => unreachable!("the request head is complete"),
    };
    let config = WebSocketConfig::default();
    let (stream, _peer) = tokio::io::duplex(64);
    // コア（`crates/core/src/plugin.rs`）が渡すキャンセルと同じ型にそろえる。
    let cancel: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(std::future::pending());

    let future = handle_upgrade_with_peer_addr(stream, &head, Vec::new(), &config, cancel, None);
    let size = std::mem::size_of_val(&future);

    assert!(
        size <= MAX_FUTURE_BYTES,
        "connection future is {size} bytes (limit {MAX_FUTURE_BYTES})"
    );
    println!("connection future: {size} bytes");
}

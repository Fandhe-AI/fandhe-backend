//! `tracing` feature（TASK-10.1 / #56）配線の統合テスト（feature 有効側）。
//!
//! `Server::tracing` で登録した `TracingMiddleware`（`crates/core/src/server.rs`）
//! が実際に `handle_connection` の `Middleware::on_response_with_status` フックから呼ばれ、
//! `fandhe_backend_plugin_tracing::TracingLayer` のサンプリング判定に従って応答時 1 イベント
//! （TASK-10.2 / #57 で span+2 イベントから統合）が記録されることを、
//! `tokio::io::duplex` で駆動する `handle_connection` + テスト専用
//! `tracing_subscriber::Layer`（イベント件数カウンタ）で検証する。
//!
//! feature 無効時の陰性対照は `plugin_tracing_boundary_disabled.rs` を参照。

#![cfg(feature = "tracing")]

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fandhe_backend_core::{Handler, Interceptor, Server, StreamingResponse, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_tracing::TracingConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::subscriber::Subscriber;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// 固定 200 応答を返すだけのトイハンドラ。
struct FixedOkHandler;
impl Handler for FixedOkHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(std::future::ready(Response::new(200, b"ok".to_vec())))
    }
}

/// イベント発生回数だけを数えるテスト用レイヤー
/// （`crates/plugin-tracing/src/layer.rs` のテストと同型のパターン）。
struct CountingLayer(Arc<AtomicUsize>);

impl<S: Subscriber> Layer<S> for CountingLayer {
    fn on_event(&self, _event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

/// `count` 件の `GET /` リクエストを 1 本の keep-alive 接続にパイプライン化した
/// リクエストバイト列を組み立てる（最後の 1 件だけ `Connection: close` を付け、
/// `handle_connection` のループを終端させる）。
fn pipelined_get_requests(count: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    for i in 0..count {
        let connection_header = if i + 1 == count {
            "Connection: close\r\n"
        } else {
            ""
        };
        buf.extend_from_slice(
            format!("GET / HTTP/1.1\r\nHost: example.com\r\n{connection_header}\r\n").as_bytes(),
        );
    }
    buf
}

#[tokio::test]
async fn sampled_requests_emit_exactly_interval_ratio_of_events() {
    // interval = 3、9 リクエスト送信 → 3 リクエストが採択され、1 採択あたり
    // 応答時 1 イベント（TASK-10.2 / #57 で統合、`crates/plugin-tracing/src/
    // layer.rs` の doc を参照）記録されるので合計 3 イベントを期待する。
    let config = TracingConfig::new(NonZeroU64::new(3).unwrap());
    let server = Server::new().handler(FixedOkHandler).tracing(config);

    let count = Arc::new(AtomicUsize::new(0));
    let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

    let (mut client, server_stream) = tokio::io::duplex(65536);
    let request = pipelined_get_requests(9);
    client.write_all(&request).await.unwrap();
    client.shutdown().await.unwrap();

    // `tracing::subscriber::with_default` は同期クロージャの実行中のみ
    // サブスクライバを差し替える一方、`handle_connection` は async fn（await を
    // 挟む）である。そのため `set_default` が返すガードを await をまたいで保持し、
    // スレッドローカルのデフォルトを `handle_connection` 完了まで維持する
    // （`#[tokio::test]` 既定の `current_thread` フレーバでは実行スレッドが
    // 変わらないため、ガード保持中の await でも有効に伝播する）。
    let _guard = tracing::subscriber::set_default(subscriber);
    handle_connection(&server, server_stream).await;
    drop(_guard);

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let response = String::from_utf8(out).unwrap();
    // 9 リクエストすべてに 200 応答が返っていること（記録の有無に関わらず
    // リクエスト処理自体は全件成功する契約）。
    assert_eq!(response.matches("HTTP/1.1 200 OK\r\n").count(), 9);

    assert_eq!(count.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn interval_one_samples_every_request() {
    let config = TracingConfig::new(NonZeroU64::new(1).unwrap());
    let server = Server::new().handler(FixedOkHandler).tracing(config);

    let count = Arc::new(AtomicUsize::new(0));
    let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

    let (mut client, server_stream) = tokio::io::duplex(65536);
    let request = pipelined_get_requests(4);
    client.write_all(&request).await.unwrap();
    client.shutdown().await.unwrap();

    let _guard = tracing::subscriber::set_default(subscriber);
    handle_connection(&server, server_stream).await;
    drop(_guard);

    // 4 リクエスト全件採択 × 応答時 1 イベント = 4（TASK-10.2 / #57 で統合）。
    assert_eq!(count.load(Ordering::Relaxed), 4);
}

/// `/health` と `/` を交互にパイプライン化したリクエストバイト列を組み立てる。
/// 最後の 1 件だけ `Connection: close` を付け、`handle_connection` のループを
/// 終端させる（`pipelined_get_requests` の変種、TASK-10.3 / #58 統合テスト用）。
fn pipelined_health_and_root_requests(pairs: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let total = pairs * 2;
    let mut i = 0;
    for _ in 0..pairs {
        for target in ["/health", "/"] {
            i += 1;
            let connection_header = if i == total {
                "Connection: close\r\n"
            } else {
                ""
            };
            buf.extend_from_slice(
                format!("GET {target} HTTP/1.1\r\nHost: example.com\r\n{connection_header}\r\n")
                    .as_bytes(),
            );
        }
    }
    buf
}

/// TASK-10.3（#58）: `Server::tracing` に `exclude_path("/health")` を渡すと、
/// `handle_connection` 経由の実接続でも `/health` 分の記録が一切発生せず、
/// `/` 分のみが記録されることを検証する（`crates/plugin-tracing/src/layer.rs`
/// の unit test と同型の判定を、コアの `Middleware` 配線を通して確認する）。
#[tokio::test]
async fn excluded_path_emits_no_events_through_middleware_pipeline() {
    // interval = 1（全件採択）でも `/health` は除外により記録 0、`/` のみ記録される。
    let config = TracingConfig::new(NonZeroU64::new(1).unwrap()).exclude_path("/health");
    let server = Server::new().handler(FixedOkHandler).tracing(config);

    let count = Arc::new(AtomicUsize::new(0));
    let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

    let (mut client, server_stream) = tokio::io::duplex(65536);
    // "/health" × 3、"/" × 3 を交互送信。
    let request = pipelined_health_and_root_requests(3);
    client.write_all(&request).await.unwrap();
    client.shutdown().await.unwrap();

    let _guard = tracing::subscriber::set_default(subscriber);
    handle_connection(&server, server_stream).await;
    drop(_guard);

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let response = String::from_utf8(out).unwrap();
    // 除外対象であってもリクエスト処理自体は成功する（6 リクエスト全件 200）。
    assert_eq!(response.matches("HTTP/1.1 200 OK\r\n").count(), 6);

    // "/" の 3 件のみ採択（1 採択あたり応答時 1 イベント、TASK-10.2 / #57 で
    // span+2 イベントから統合）= 3。"/health" は 0 件。
    assert_eq!(count.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn config_built_via_core_reexport_samples_and_records() {
    // イシュー #435: `fandhe_backend_core::plugin_tracing::TracingConfig`
    // （プラグインクレートへの直接依存を追加しない再エクスポート経路）
    // 経由で構築した設定でも、直接依存経路（上のテスト）と同一の配線・
    // 応答になることを確認する（`plugin_static_boundary.rs` の
    // `config_built_via_core_reexport_serves_file` と同型パターン、
    // イシュー #421）。
    let config =
        fandhe_backend_core::plugin_tracing::TracingConfig::new(NonZeroU64::new(1).unwrap());
    let server = Server::new().handler(FixedOkHandler).tracing(config);

    let count = Arc::new(AtomicUsize::new(0));
    let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

    let (mut client, server_stream) = tokio::io::duplex(65536);
    let request = pipelined_get_requests(2);
    client.write_all(&request).await.unwrap();
    client.shutdown().await.unwrap();

    let _guard = tracing::subscriber::set_default(subscriber);
    handle_connection(&server, server_stream).await;
    drop(_guard);

    // interval = 1（全件採択）× 2 リクエスト = 2 イベント。
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

/// 記録された 1 イベントの `(path, status)`。`status` は数値フィールドとして
/// 記録された場合だけ `Some` になる。
type RecordedStatus = (String, Option<u64>);

/// 記録されたイベントの [`RecordedStatus`] を集めるテスト用レイヤー。
struct StatusCapturingLayer(Arc<Mutex<Vec<RecordedStatus>>>);

#[derive(Default)]
struct StatusVisitor {
    path: String,
    status: Option<u64>,
}

impl tracing::field::Visit for StatusVisitor {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        if field.name() == "status" {
            self.status = Some(value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "path" {
            self.path = format!("{value:?}");
        }
    }
}

impl<S: Subscriber> Layer<S> for StatusCapturingLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = StatusVisitor::default();
        event.record(&mut visitor);
        self.0.lock().unwrap().push((visitor.path, visitor.status));
    }
}

/// パスごとに決まったステータスを返すハンドラ。`/stream` 始まりのパスは
/// ストリーミング応答にする。
struct StatusHandler;
impl Handler for StatusHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        let status = match head.path() {
            "/missing" | "/rewrite" => 404,
            "/error" => 500,
            _ => 200,
        };
        Box::pin(std::future::ready(Response::new(status, b"body".to_vec())))
    }

    fn handle_streaming(&self, head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        if !head.path().starts_with("/stream") {
            return None;
        }
        let (response, writer) = StreamingResponse::channel(202, Some("text/plain"), 4);
        tokio::spawn(async move {
            writer.send(b"chunk".to_vec()).await.ok();
            writer.finish().await.ok();
        });
        Some(response)
    }
}

/// `rewrite` を含むパスの応答だけ、ハンドラが返した値と異なる 503 へ書き換える。
struct RewriteTo503;
impl Interceptor for RewriteTo503 {
    fn name(&self) -> &'static str {
        "rewrite-to-503"
    }

    fn map_response(&self, head: &RequestHead, response: Response) -> Response {
        if head.path().contains("rewrite") {
            Response::new(503, b"rewritten".to_vec())
        } else {
            response
        }
    }
}

/// `target` へ 1 リクエストを送り、ワイヤ上の応答と記録された `(path, status)` を返す。
async fn request_and_capture(target: &str) -> (String, Vec<RecordedStatus>) {
    let server = Server::new()
        .handler(StatusHandler)
        .interceptor(RewriteTo503)
        .tracing(TracingConfig::new(NonZeroU64::new(1).unwrap()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let subscriber = Registry::default().with(StatusCapturingLayer(Arc::clone(&events)));

    let (mut client, server_stream) = tokio::io::duplex(65536);
    let request =
        format!("GET {target} HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n");
    client.write_all(request.as_bytes()).await.unwrap();

    let guard = tracing::subscriber::set_default(subscriber);
    handle_connection(&server, server_stream).await;
    drop(guard);

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    let recorded = events.lock().unwrap().clone();
    (String::from_utf8(out).unwrap(), recorded)
}

/// 応答 1 件につき 1 イベントが記録され、その `status` がワイヤ上のステータス行と
/// 一致することを確かめ、応答全体を返す。
async fn assert_recorded_status(target: &str, expected: u16) -> String {
    let (wire, recorded) = request_and_capture(target).await;
    assert!(
        wire.starts_with(&format!("HTTP/1.1 {expected} ")),
        "{target}: {wire}"
    );
    assert_eq!(
        recorded,
        vec![(target.to_owned(), Some(u64::from(expected)))]
    );
    wire
}

/// ワイヤ上の応答からヘッダ `name` の値を取り出す（無ければ `None`）。
fn header<'a>(wire: &'a str, name: &str) -> Option<&'a str> {
    let (head, _body) = wire.split_once("\r\n\r\n").expect("ヘッド終端があるはず");
    head.split("\r\n").skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// 長さ指定の応答のヘッダとボディを検証する。`Content-Type` は、ハンドラも
/// `RewriteTo503` も設定しないため付かないことを期待する。
fn assert_fixed_response(wire: &str, body: &str) {
    let length = body.len().to_string();
    assert_eq!(
        header(wire, "Content-Length"),
        Some(length.as_str()),
        "{wire}"
    );
    assert_eq!(header(wire, "Transfer-Encoding"), None, "{wire}");
    assert_eq!(header(wire, "Content-Type"), None, "{wire}");
    assert!(wire.ends_with(&format!("\r\n\r\n{body}")), "{wire}");
}

/// `StatusHandler` の chunked 応答のヘッダとボディを検証する。
fn assert_chunked_response(wire: &str, content_type: Option<&str>) {
    assert_eq!(header(wire, "Transfer-Encoding"), Some("chunked"), "{wire}");
    assert_eq!(header(wire, "Content-Length"), None, "{wire}");
    assert_eq!(header(wire, "Content-Type"), content_type, "{wire}");
    assert!(wire.ends_with("\r\n\r\n5\r\nchunk\r\n0\r\n\r\n"), "{wire}");
}

#[tokio::test]
async fn recorded_status_matches_normal_response() {
    for (target, status) in [("/ok", 200), ("/missing", 404), ("/error", 500)] {
        let wire = assert_recorded_status(target, status).await;
        assert_fixed_response(&wire, "body");
    }
}

#[tokio::test]
async fn recorded_status_matches_streaming_response() {
    let wire = assert_recorded_status("/stream", 202).await;
    assert_chunked_response(&wire, Some("text/plain"));
}

/// `Interceptor::map_response` がステータスを変えた場合、ハンドラの返した値ではなく
/// 送出した最終値が記録されること（通常応答・ストリーミング応答の両経路）。
#[tokio::test]
async fn recorded_status_is_final_value_after_map_response() {
    let wire = assert_recorded_status("/rewrite", 503).await;
    assert_fixed_response(&wire, "rewritten");

    // `RewriteTo503` は応答を作り直すため、元の `text/plain` は引き継がれない。
    let wire = assert_recorded_status("/stream-rewrite", 503).await;
    assert_chunked_response(&wire, None);
}

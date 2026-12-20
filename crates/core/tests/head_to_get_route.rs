//! `GET` だけを登録した `Router` への `HEAD` を、実ソケットの keep-alive 接続で確かめる（RFC 9110 9.3.2）。

use fandhe_backend_core::Server;
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 要求を 1 接続でまとめて送り、`Date` 行を除いた受信バイト列全体を返す。
async fn exchange(server: Server, requests: &[&str]) -> String {
    let bound = server.bind("127.0.0.1:0").await.unwrap();
    let addr = bound.local_addr().unwrap();
    let running = tokio::spawn(bound.run());
    let mut client = TcpStream::connect(addr).await.unwrap();
    let last = requests.len() - 1;
    for (i, line) in requests.iter().enumerate() {
        let close = if i == last {
            "Connection: close\r\n"
        } else {
            ""
        };
        let raw = format!("{line} HTTP/1.1\r\nHost: x\r\n{close}\r\n");
        client.write_all(raw.as_bytes()).await.unwrap();
    }
    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    running.abort();
    String::from_utf8(out)
        .unwrap()
        .split_inclusive("\r\n")
        .filter(|l| !l.starts_with("Date: "))
        .collect()
}

#[tokio::test]
async fn head_sends_the_get_headers_without_a_body() {
    let router = Router::new()
        .route("GET", "/json", |_h, _b| {
            Response::new(200, br#"{"a":1}"#.to_vec())
                .with_content_type("application/json")
                .with_header("ETag", "\"v1\"")
                .unwrap()
        })
        .route_param("GET", "/hello/{name}", |_h, params, _b| {
            let name = params.get("name").unwrap();
            Response::new(200, format!("hello {name}").into_bytes())
        })
        .unwrap()
        .route("POST", "/post", |_h, _b| Response::empty(201));
    let out = exchange(
        Server::new().handler(router),
        &[
            "HEAD /json",
            "GET /json",
            "HEAD /hello/bob",
            "GET /hello/bob",
            "HEAD /post",
            "PUT /json",
            "HEAD /missing",
        ],
    )
    .await;
    let json = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: 7\r\n\r\n";
    let hello = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n";
    let want = [
        json,
        json,
        "{\"a\":1}",
        hello,
        hello,
        "hello bob",
        "HTTP/1.1 405 Method Not Allowed\r\nAllow: POST\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 405 Method Not Allowed\r\nAllow: GET, HEAD\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ]
    .concat();
    assert_eq!(out, want);
}

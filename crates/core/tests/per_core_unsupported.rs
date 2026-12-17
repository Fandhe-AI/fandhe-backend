//! 非 Linux では `bind_per_core` が `Unsupported` で失敗し、bind もしない（イシュー #1125）。

#![cfg(all(feature = "unstable-per-core", not(target_os = "linux")))]

use fandhe_backend_core::Server;
use fandhe_backend_core::per_core::PerCoreConfig;

#[test]
fn bind_per_core_is_unsupported_and_does_not_bind() {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    // 他者が使えるよう一度手放し、bind_per_core がそのポートを取らないことを確かめる。
    drop(probe);
    let err = Server::new()
        .bind_per_core(addr, PerCoreConfig::new())
        .err()
        .expect("非 Linux では Err");
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    assert!(std::net::TcpListener::bind(addr).is_ok());
}

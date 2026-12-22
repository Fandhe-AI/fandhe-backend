//! 非 Linux では `bind_per_core` が `Unsupported` で失敗し、bind もしない（イシュー #1125）。

#![cfg(all(feature = "unstable-per-core", not(target_os = "linux")))]

use std::num::NonZeroUsize;

use fandhe_backend_core::Server;
use fandhe_backend_core::per_core::{MAX_WORKERS, PerCoreConfig};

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

/// 呼び出しの文脈・設定・アドレスの検証より先に断る。どれが不正でもエラーの種類と文言は同じになる。
#[test]
fn unsupported_is_decided_before_any_other_check() {
    fn assert_unsupported(what: &str, addr: &str, config: PerCoreConfig) {
        let err = Server::new()
            .bind_per_core(addr, config)
            .err()
            .expect("非 Linux では Err");
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported, "{what}");
        assert_eq!(
            err.to_string(),
            "unstable-per-core は Linux でのみ使えます",
            "{what}"
        );
    }
    let too_many = PerCoreConfig::new().workers(NonZeroUsize::new(MAX_WORKERS + 1).unwrap());
    assert_unsupported("範囲外の設定", "127.0.0.1:0", too_many);
    assert_unsupported("ポートの無いアドレス", "127.0.0.1", PerCoreConfig::new());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            assert_unsupported("ランタイムの内側", "127.0.0.1:0", PerCoreConfig::new());
        });
}

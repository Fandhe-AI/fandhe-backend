//! `unstable-per-core` は `Server::webrtc` との併用を拒否する（イシュー #1128 の AC12、Linux）。
//!
//! WebRTC のドライバがワーカ上で動く構成の close 完遂は未検証のため、既定経路へ黙って縮退せず
//! `Unsupported` で失敗する（`docs/design/worker-set-coordination.md` 13 章）。`SessionDrain` の
//! 全ワーカ伝播は、webrtc 登録なしでも使う shutdown・rebind の経路が `per_core_propagation.rs`、
//! drain → stop の順序は `crates/core/src/workers.rs` の単体テストが担う。

#![cfg(all(feature = "unstable-per-core", feature = "webrtc", target_os = "linux"))]

use std::io::ErrorKind;

use fandhe_backend_core::Server;
use fandhe_backend_core::per_core::PerCoreConfig;
use fandhe_backend_plugin_webrtc::WebRtcConfig;

#[test]
fn per_core_rejects_webrtc_instead_of_falling_back() {
    let err = Server::new()
        .webrtc(WebRtcConfig::new())
        .bind_per_core("127.0.0.1:0", PerCoreConfig::new())
        .err()
        .expect("webrtc 登録済みの per-core 起動は拒否される");
    assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
}

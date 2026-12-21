//! `fandhe-backend-plugin-webrtc-proxy`: WebRTC シグナリングプロキシプラグイン。
//!
//! 拡張点対応: パスインターセプト型（try_intercept）
//! （3 拡張点 trait には非該当。閉包根拠は `docs/design/extension-closure-verification.md` 3.4 節）
//!
//! `POST /rtc/offer` を [`handler::try_handle_rtc_offer`] がパスインターセプトで受け、
//! [`client::forward_offer`] が静的設定の上流 WebRTC サービスへ HTTP/1.1 で中継する
//! （WebRTC を別プロセスへ切り出す設計、REQ-8）。上流は [`config::ProxyConfig`] の静的設定だけで決め、
//! リクエスト内容から導出しない（SSRF 防止）。`webrtc-rs` は依存と `unsafe` が重い（PoC-5）ため、
//! `crates/plugin-webrtc` とクレート境界で分離して依存しない（pay-for-what-you-use）。
//!
//! # コアループへの配線について
//!
//! 本クレート単体はリスンループを持たない。コアは `webrtc-proxy` feature の有効時で、`Server::webrtc_proxy` で `ProxyConfig` が登録されているときだけ、
//! 既定 `Handler` より先に非公開の `plugin::try_intercept` シームから [`handler::try_handle_rtc_offer`] を呼ぶ（`docs/design/plugin-boundary.md`）。
//! 無効時（既定）は本クレートごと依存グラフから外れる。依存方向は一方向で維持し（依存方向: server → routes → http::*）、
//! path 依存は `fandhe-backend-http` のみ（`scripts/dep-direction-check.sh` が検証）。
//!
//! # Examples
//!
//! ```
//! use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
//! use fandhe_backend_plugin_webrtc_proxy::{ProxyConfig, try_handle_rtc_offer};
//!
//! let buf = b"GET /health HTTP/1.1\r\nHost: h\r\n\r\n";
//! let head = match parse_request_head(buf).unwrap() {
//!     ParseOutcome::Complete { head, .. } => head,
//!     ParseOutcome::Incomplete => unreachable!(),
//! };
//! let config = ProxyConfig::new("127.0.0.1:9000");
//!
//! let runtime = tokio::runtime::Runtime::new().unwrap();
//! let result = runtime.block_on(try_handle_rtc_offer(&head, b"", &config));
//! assert!(result.is_none());
//! ```

pub mod client;
pub mod config;
pub mod error;
pub mod handler;

pub use config::ProxyConfig;
pub use error::ProxyError;
pub use handler::{Response, try_handle_rtc_offer};

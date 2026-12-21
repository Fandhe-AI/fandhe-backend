//! `fandhe-backend-plugin-webrtc`: in-process WebRTC プラグイン（データチャネルのエコー）。
//!
//! 拡張点対応: パスインターセプト型（try_intercept）
//! （3 拡張点 trait には非該当。固定シグネチャシームへの閉包根拠は
//! `docs/design/extension-closure-verification.md` 3.4 節、機械可読宣言の規約は
//! `docs/design/dependency-graph-contract.md` 3 節）
//!
//! `POST /rtc/offer` をパスインターセプトで受け、SDP Offer から `PeerConnection` を生成して非トリクル ICE の
//! SDP Answer を返す（[`handler::try_handle_rtc_offer`]。各種上限は [`WebRtcConfig`]）。REQ-8 の MVP 推奨は
//! 別プロセス切り出し（`crates/plugin-webrtc-proxy`）で、本クレートはその対照となるプロセス内実装であり、
//! 両者は相互に依存しない。
//!
//! `webrtc` feature 有効時、コアは既定 `Handler` より先に非公開の `plugin::try_intercept` から呼ぶ
//! （`docs/design/plugin-boundary.md`）。無効時（既定）は依存グラフから除外される。`webrtc-proxy` と併用した
//! 場合は `webrtc-proxy` を先に評価し、`webrtc` 側の設定は評価されない。コア・routes からの逆依存は無い
//! （依存方向: server → routes → http::*）。drain は [`close_active_peers`] / [`drain_for_shutdown`]。
//!
//! **セキュリティ**: in-process 有効化は `webrtc-rs` の依存グラフ・パーサ群をコアへ直接組み込み、攻撃表面を
//! 大きく広げる。ICE 接続性チェックはクライアント SDP 由来のアドレスへ UDP 送信を発生させ得る（構造上不可避。
//! STUN/TURN は設定しない）。このため REQ-8 に従い別プロセス切り出しを推奨する。
//!
//! # Examples
//!
//! ```
//! use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
//! use fandhe_backend_plugin_webrtc::{WebRtcConfig, try_handle_rtc_offer};
//!
//! let buf = b"GET /health HTTP/1.1\r\nHost: h\r\n\r\n";
//! let head = match parse_request_head(buf).unwrap() {
//!     ParseOutcome::Complete { head, .. } => head,
//!     ParseOutcome::Incomplete => unreachable!(),
//! };
//! let config = WebRtcConfig::new();
//!
//! let runtime = tokio::runtime::Runtime::new().unwrap();
//! let result = runtime.block_on(try_handle_rtc_offer(&head, b"", &config));
//! assert!(result.is_none());
//! ```

pub mod config;
pub mod drain;
pub mod handler;

pub use config::WebRtcConfig;
pub use drain::{close_active_peers, drain_for_shutdown};
pub use handler::{OFFER_PATH, try_handle_rtc_offer};

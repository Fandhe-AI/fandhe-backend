//! `fandhe-backend-plugin-csrf`: CSRF 検査ゲートプラグイン（REQ-17）。
//!
//! 拡張点対応: RequestGate
//!
//! Cookie 認証の画面を守るため、状態を変える要求の送信元をハンドラ到達前に検査する [`CsrfGate`]（NFR-7）。
//! 依存はプラグイン → コアの一方向（依存方向: server → routes → http::*）。設計は `docs/design/plugin-boundary.md` 5.6.6 節。
//! # 判定規則（上から順）
//! 1. `GET`・`HEAD`・`OPTIONS`（大文字小文字区別の完全一致）と除外パス（[`CsrfGateBuilder::exempt_path`]）の完全一致は許可。
//! 2. `Sec-Fetch-Site` が 1 件で `same-origin` / `none`（大文字小文字区別）のときのみ許可。重複・他の値は拒否し `Origin` は見ない。
//! 3. 無ければ `Origin` が 1 件でバイト完全一致で許可リストにあるときのみ許可（`null`・重複・不一致は拒否）。どちらも無ければ拒否（フェイルクローズ）。
//!
//! 拒否は常に同一の `403`・本文なし・ヘッダ値を反映せず理由も返さない。`Sec-Fetch-*` はブラウザ上のスクリプトから偽造できず、
//! 非ブラウザは Cookie が無く脅威モデル外。`same-site` はサブドメイン乗っ取りで崩れるため拒否する。除外は `RequestHead::path()`
//! （`?` 前・正規化なし）との完全一致のみ（接頭辞一致は範囲拡大を招く。`/token/`・`/tok%65n` は検査を受ける）。
//! ```
//! use fandhe_backend_plugin_csrf::CsrfGate;
//!
//! let gate = CsrfGate::builder()
//!     .allow_origin("https://app.example.com")
//!     .exempt_path("/token")
//!     .build()
//!     .unwrap();
//! // `Server::new(...).gate(gate)` のように登録する。
//! # let _ = gate;
//! ```
//!
//! 登録順: CSRF ゲートを先、認証ゲート（`JwtGate` 等）を後にする。結論は順序に依らない（AND 結合）が、最初の拒否で短絡するため
//! 偽造要求は資格情報を評価するゲート（副作用を持ちうる）へ届かず、署名検証のコストも払わず、認証状態に依らず同じ 403 を返せる。
//! ```
//! use fandhe_backend_core::Server;
//! use fandhe_backend_core::extension::{GateContext, GateOutcome, RequestGate};
//! use fandhe_backend_http::request::RequestHead;
//! use fandhe_backend_plugin_csrf::CsrfGate;
//!
//! // 認証ゲートの代役（実際は `JwtGate` や利用者独自のゲート）。
//! struct Auth;
//! impl RequestGate for Auth {
//!     fn name(&self) -> &'static str {
//!         "auth"
//!     }
//!     fn check(&self, _head: &RequestHead, _ctx: &GateContext, _extensions: &mut fandhe_backend_core::extension::RequestExtensions) -> GateOutcome {
//!         GateOutcome::Allow
//!     }
//! }
//!
//! let csrf = CsrfGate::builder().allow_origin("https://app.example.com").build().unwrap();
//! let _server = Server::new()
//!     .gate(csrf) // 1. 送信元の検査（安価・副作用なし）
//!     .gate(Auth); // 2. 資格情報の検査
//! ```
//!
//! 注意: ゲートはサーバ全体に効く。Bearer 等の非ブラウザは両ヘッダを送らず 403 になるため `exempt_path` で除外する（除外は CSRF の検査だけで、
//! 後ろの認証ゲートは評価される）。`JwtGate` は Cookie を見ないため、Cookie の画面と Bearer の API の混在サーバへ全体登録すると画面の要求も 401 になる。

#![forbid(unsafe_code)]

mod config;
mod gate;

pub use config::{
    CsrfConfigError, CsrfGateBuilder, MAX_ALLOWED_ORIGINS, MAX_ENTRY_LEN, MAX_EXEMPT_PATHS,
};
pub use gate::CsrfGate;

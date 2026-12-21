//! `fandhe-backend-plugin-jwt`: 汎用 JWT 検証プラグイン（REQ-16）。
//!
//! 拡張点対応: RequestGate
//!
//! 検証ポリシー [`JwtPolicy`]・鍵集合 [`KeySet`]・検証関数 [`verify()`]・認証器 [`JwtAuthenticator`]・
//! ゲート [`JwtGate`] を提供する。設計は `docs/design/jwt-verify-plugin.md`。`iss`・`aud`・`typ`・
//! 許可 `alg` の欠けた構成は型の段階で作れず、`none`・HS 系は [`Algorithm`] に変種がない。
//!
//! workspace 全体の依存方向は次の一方向を維持する（依存方向: server → routes → http::*）。
//! 本クレートは Gate 型パターン（`docs/design/plugin-boundary.md`）に従い**プラグイン → コアの
//! 一方向依存**を取り、コア側に feature や再エクスポートを追加しない。
//!
//! # Cargo feature
//!
//! - `dpop`: DPoP proof（RFC 9449）の検査・`jti` の保持器・認証器への配線を有効にする（設定例は
//!   `docs/guide/dpop.md`）。**`dpop` を無効にした、または設定しない下流は、DPoP 結合のトークン
//!   （`cnf.jkt` 付き）も bearer として受理する。DPoP を強制したい下流は必ず設定すること。**
//!   `jti` の保持はゲートごと・プロセスごとで、複数インスタンス間では共有しない（写した proof の
//!   別インスタンスへの使い回しは防げないため、`iat` の窓を短くして余地を限る）。
//! - `jwks-refresh`: optional の `tokio` のみを足す。取り直しタスクと取得関数はアプリが用意する（`docs/guide/jwks-refresh.md`）。

// workspace lint の `unsafe_code = "warn"` と併記してよい。ソース側の forbid が
// lint レベルを引き上げ、unsafe を構造的に排除する。
#![forbid(unsafe_code)]

pub mod auth;
#[cfg(feature = "dpop")]
pub mod dpop;
pub mod gate;
pub mod jwks;
pub mod notify;
pub mod policy;
#[cfg(feature = "jwks-refresh")]
pub mod refresh;
pub mod verify;

pub use auth::{
    CACHE_CAPACITY, CacheCapacityError, JwtAuthenticator, JwtAuthenticatorBuilder,
    MAX_CACHE_CAPACITY, bearer_token,
};
pub use gate::{GateVerified, JwtGate, NotAdmitted};
pub use notify::{DEFAULT_UNKNOWN_KEY_MIN_INTERVAL, UnknownKeyEvent, UnknownKeyNotifier};

pub use jwks::{
    Jwk, JwksError, KeySet, MAX_JWKS_DOC_LEN, MAX_KEYS, MAX_KEYS_PER_KID, MAX_KID_LEN, SharedKeySet,
};

#[cfg(feature = "jwks-refresh")]
pub use refresh::{
    DEFAULT_FETCH_TIMEOUT, DEFAULT_REFRESH_MIN_INTERVAL, FetchError, FetchFuture, JwksFetcher,
    JwksRefresher, JwksResponse, MAX_FETCH_TIMEOUT, MAX_REFRESH_MIN_INTERVAL, MAX_REFRESH_PERIOD,
    MAX_STALE_LIMIT, RefreshConfig, RefreshConfigBuilder, RefreshConfigError, RefreshEvent,
    RefreshFailure, RefreshHandle, RefreshObserver, RefreshStatus, RefreshTask, RefreshTrigger,
};

pub use policy::{
    Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtPolicy, MAX_AUDIENCES, MAX_CLAIM_VALUE_LEN,
    MAX_CLOCK_SKEW, PolicyError, TokenType,
};

pub use verify::{Claims, MAX_TOKEN_AUDIENCES, MAX_TOKEN_LEN, NoExtraClaims, VerifyError, verify};

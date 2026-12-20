//! `fandhe-backend-plugin-hub-wiring`: hub 共通配線プラグイン。
//!
//! 拡張点対応: RequestGate
//!
//! 実装は [`gate::TenantGate`]。利用側は検証ポリシーを添えて
//! `Server::gate(TenantGate::new(TenantGateConfig::from_jwks_json(jwks_json, policy)?))` で登録する。
//!
//! # 依存方向（依存逆転型プラグイン）
//!
//! workspace 全体の依存方向は一方向を維持する（依存方向: server → routes → http::*）。本クレートは
//! 既存プラグインと異なり**プラグイン → コアの一方向依存**を取る。`RequestGate` は同期 API で判定は
//! ヘッダ検査 + 署名検証のみのため、`crates/core` は変更しない（`docs/design/plugin-boundary.md` 「Gate 型パターン」節）。
//! plugin → plugin の依存は `scripts/dep-direction-check.sh` に明示した唯一の例外で、本クレートを
//! 依存に加えないサービスには依存・コード・バイナリ増が発生しない（`.claude/rules/pay-for-what-you-use.md`）。
//!
//! # JWT 検証は `fandhe-backend-plugin-jwt` へ委譲
//!
//! 署名・`iss`・`aud`・`typ`・`exp`・`nbf` の検証、JWKS 鍵集合、検証結果のキャッシュは汎用 JWT 検証
//! クレートが担い、[`jwt`] として再エクスポートする。検証ポリシーは [`gate::TenantGateConfig`] の構築に
//! **必須**で、ポリシーなしの構成は型として作れない。本クレート固有なのは `org_id` の取り出しとテナント境界
//! （欠落・空は 403）と、[`outbox`]・[`consent`]・[`audit`] だけ。JWKS の**取得**は責務外（`RequestGate::check` は
//! 同期・I/O なし）で、利用側が JWKS JSON を注入する。鍵ローテーションは [`jwt::SharedKeySet::set`] が担う。
//!
//! # 検証結果のキャッシュ
//!
//! `GateOutcome` は許可/拒否しか運べないため、`org_id` はハンドラ側で取り直す。`Server::gate` が `config` を
//! 消費する**前**に [`gate::TenantGateConfig::authenticator`] の [`auth::Authenticator`] を clone して
//! ハンドラへ持ち回ると、署名検証は再実行されない。鍵ローテーション後は自動で無効化され、`exp` は毎回再判定し、
//! 検証失敗はキャッシュしない。DPoP を設定した認証器は `jti` を登録するため 1 要求につきゲートで 1 回だけ
//! 検証され、ハンドラは [`gate::TenantGate::verified`] で結果を読む（再度呼ぶと `Replayed`）。
//!
//! # Cargo feature
//!
//! `dpop`（既定は無効）は `fandhe-backend-plugin-jwt/dpop` を転送するだけで新規依存はない。DPoP を設定した
//! `JwtAuthenticator` を [`gate::TenantGateConfig::from_authenticator`] に渡したときだけ DPoP 検証と
//! `WWW-Authenticate: DPoP` チャレンジが働く。`jti` はプロセス内でのみ保持し複数インスタンス間では共有しない。
//! DPoP を強制したい場合は必ず設定すること（未設定の下流は結合トークンも Bearer として受理する）。
//! 設定例は `docs/guide/dpop.md`、根拠は `docs/design/jwt-verify-plugin.md` 9.6・9.13 節。
//!
//! # 越境アクセス監査と Outbox・同意ゲート
//!
//! [`audit`] は「正当な 404」と「越境 404」を**監査ログのみで**区別する（外部応答は同一のまま存在秘匿を維持）。
//! [`outbox`]・[`consent`] は `docs/design/outbox-consent-integration.md` §4.1 の trait 境界で、ゲート通過**後**に
//! ハンドラ層から呼ぶ。インメモリ実装のみを含み、PostgreSQL 実装は利用側が提供する。
//! これらはゲートから自動では呼ばれない。[`AuditSink`]・[`OutboxStore`]・[`ConsentStore`] は利用者がハンドラから呼ぶ。
//! 未同意のフィールドを応答から除くには [`filter_fields`] を使う。
//! 監査フィールドの PoC-13 標準との厳密な整合は未確認。実 micro-service-hub との E2E は未実施
//! （`docs/acceptance/req9-hub-e2e.md` の「現状」節）。

pub mod audit;
pub mod auth;
pub mod consent;
pub mod gate;
pub mod outbox;

/// 汎用 JWT 検証クレート `fandhe-backend-plugin-jwt` 全体の再エクスポート。
pub use fandhe_backend_plugin_jwt as jwt;

pub use audit::{
    AuditCategory, AuditContext, AuditEvent, AuditSink, MemoryAuditSink, TenantLookupOutcome,
};
pub use auth::{AuthError, Authenticator, HubClaims, TenantClaims};
pub use consent::{ConsentError, ConsentStore, InMemoryConsentStore, filter_fields};
pub use gate::{NotAdmitted, TenantGate, TenantGateConfig, TenantVerified};
pub use outbox::{InMemoryOutboxStore, OutboxError, OutboxEvent, OutboxStore};

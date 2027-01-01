//! 文書中の Rust の例の登録表。
//!
//! `docs/guide`・`docs/api` の Rust の fence は、ここに 1 つずつ（文書内の出現順で）
//! 載せる。載っていない例・先頭行が違う例・理由のない除外は `build.rs` がビルドエラーにする。
//! 例の本文は markdown が唯一の正で、ここには本文を複製せず、検査のために補う前置きと
//! 除外の理由だけを書く。

/// 例の包み方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrap {
    /// 例の前に置く補い（`use`・プレースホルダ）。
    pub prelude: &'static str,
    /// 関数の戻り値型（`items` が偽のとき）。
    pub ret: &'static str,
    /// 例の後に置く文（末尾が式の例では空にする）。
    pub epilogue: &'static str,
    /// `async fn` として包む。
    pub is_async: bool,
    /// モジュール直下に置く（関数・trait 実装だけの例）。偽なら関数本体に置く。
    pub items: bool,
}

impl Wrap {
    /// 関数本体に包む既定。`?` と `Ok(())` が使える。
    pub const FN: Wrap = Wrap {
        prelude: "",
        ret: "Result<(), Box<dyn std::error::Error>>",
        epilogue: "Ok(())",
        is_async: false,
        items: false,
    };
    /// モジュール直下に置く。
    pub const ITEMS: Wrap = Wrap {
        items: true,
        ..Wrap::FN
    };
}

/// 例の扱い。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// 検査する。fence が `rust` なら実行し、`rust,no_run` ならコンパイルだけする。
    Check(Wrap),
    /// 直前の例と 1 つの単位に連結して検査する（直前が `Skip` ではないこと）。
    Join,
    /// 検査から外す。fence は `rust,ignore`。理由は必須。
    Skip { reason: &'static str },
}

/// 登録表の 1 行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// リポジトリルートからの md のパス。
    pub file: &'static str,
    /// 例の最初の非空行（ずれの検出用）。
    pub first_line: &'static str,
    pub plan: Plan,
}

const fn e(file: &'static str, first_line: &'static str, plan: Plan) -> Entry {
    Entry {
        file,
        first_line,
        plan,
    }
}

const fn skip(reason: &'static str) -> Plan {
    Plan::Skip { reason }
}

const ROUTER: &str = "use fandhe_backend_core::Server;\nuse fandhe_backend_routes::Router;\nlet router = Router::new();\n";

/// 登録表。同じファイルの行は文書中の出現順に並べる。
pub const ENTRIES: &[Entry] = &[
    e(
        "docs/api/http-api.md",
        "use fandhe_backend_http::error::HttpError;",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/api/router-api.md",
        "use fandhe_backend_routes::{Router, RouterMergeError};",
        Plan::Check(Wrap::FN),
    ),
    e(
        "docs/guide/build-optimization.md",
        "#[global_allocator]",
        skip(
            "外部のアロケータ crate（mimalloc）が要り、#[global_allocator] は 1 バイナリに 1 つしか置けない",
        ),
    ),
    e(
        "docs/guide/build-optimization.md",
        "#[global_allocator]",
        skip(
            "外部のアロケータ crate（tikv-jemallocator）が要り、#[global_allocator] は 1 バイナリに 1 つしか置けない",
        ),
    ),
    e(
        "docs/guide/dpop.md",
        "use fandhe_backend_plugin_jwt::dpop::{DpopConfig, DpopMode, IatWindow, PublicOrigin};",
        Plan::Check(Wrap {
            prelude: "use std::time::Duration;\nuse fandhe_backend_plugin_jwt::{JwtPolicy, SharedKeySet};\nlet keys: SharedKeySet = todo!();\nlet policy: JwtPolicy = todo!();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/dpop.md",
        "let auth = JwtAuthenticator::<HubClaims>::builder(keys, policy).dpop(cfg).build();",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_plugin_hub_wiring::{Authenticator, HubClaims, TenantGateConfig};\nuse fandhe_backend_plugin_jwt::dpop::DpopConfig;\nuse fandhe_backend_plugin_jwt::{JwtAuthenticator, JwtPolicy, SharedKeySet};\nlet keys: SharedKeySet = todo!();\nlet policy: JwtPolicy = todo!();\nlet cfg: DpopConfig = todo!();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/extension-points.md",
        "use fandhe_backend_core::{GateContext, GateOutcome, RequestExtensions, RequestGate};",
        Plan::Check(Wrap {
            prelude: ROUTER,
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/extension-points.md",
        "use fandhe_backend_core::{GateContext, GateOutcome, RequestExtensions, RequestGate};",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/extension-points.md",
        "struct Principal(String);",
        skip("impl の外のメソッド断片とハンドラ登録を並べた説明で、1 つの文脈に包めない"),
    ),
    e(
        "docs/guide/extension-points.md",
        "use fandhe_backend_core::{",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/extension-points.md",
        "use fandhe_backend_core::UpgradeHandler;",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/extension-points.md",
        "use fandhe_backend_core::interceptor::Interceptor;",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use fandhe_backend_core::plugin_graphql::GraphQlConfig;",
        skip("resolver の外と中を並べた断片で、async-graphql への直接依存（版の追従）が要る"),
    ),
    e(
        "docs/guide/feature-samples.md",
        "// プリフライトに応答するための登録。POST は先に GraphQL プラグインが処理する",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_http::response::Response;\nuse fandhe_backend_routes::Router;\nlet router = Router::new();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/feature-samples.md",
        "let server = Server::new()",
        Plan::Check(Wrap {
            prelude: ROUTER,
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_core::plugin_cors::CorsConfig;\nuse fandhe_backend_plugin_jwt::{GateVerified, JwtGate, NoExtraClaims};\nuse fandhe_backend_routes::Router;\nlet router = Router::new();\nlet cors: CorsConfig = todo!();\nlet jwt_gate: JwtGate<NoExtraClaims> = todo!();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use fandhe_backend_plugin_static::StaticFilesConfig;",
        Plan::Check(Wrap::FN),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use std::time::Duration;",
        Plan::Check(Wrap {
            prelude: "let jwks_json = \"{\\\"keys\\\":[]}\";\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_routes::Router;\nlet router = Router::new();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/feature-samples.md",
        "use fandhe_backend_core::plugin_websocket::{WebSocketConfig, WsHandshakeContext};",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_core::Server;\nuse fandhe_backend_plugin_csrf::CsrfGate;\nuse fandhe_backend_routes::Router;\nlet router = Router::new();\nlet csrf: CsrfGate = todo!();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/getting-started.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/graceful-shutdown.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_routes::Router;\nlet router = Router::new();\n",
            ret: "std::io::Result<()>",
            epilogue: "",
            is_async: true,
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/graceful-shutdown.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_routes::Router;\nlet router = Router::new();\n",
            is_async: true,
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/jwks-refresh.md",
        "use std::time::Duration;",
        skip("利用者が選ぶ HTTP クライアント（reqwest）が要り、本クレートは依存を増やさない"),
    ),
    e(
        "docs/guide/jwks-refresh.md",
        "use std::time::Duration;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_plugin_jwt::{FetchFuture, JwksFetcher, JwtPolicy};\nstruct HttpJwksFetcher;\nimpl HttpJwksFetcher {\n    fn new(_url: &str) -> Result<Self, String> {\n        Ok(Self)\n    }\n}\nimpl JwksFetcher for HttpJwksFetcher {\n    fn fetch(&self) -> FetchFuture<'_> {\n        todo!()\n    }\n}\nlet policy: JwtPolicy = todo!();\n",
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/streaming.md",
        "use fandhe_backend_core::{RouterStreamingExt, StreamingResponse};",
        Plan::Check(Wrap::FN),
    ),
    e(
        "docs/guide/streaming.md",
        "use fandhe_backend_core::server::Handler;",
        Plan::Check(Wrap::ITEMS),
    ),
    e(
        "docs/guide/streaming.md",
        "let (response, writer) = StreamingResponse::channel(200, Some(\"text/event-stream\"), 4);",
        skip(
            "events（受信側）と tokio::select! を含む断片。crates/core/tests/streaming_heartbeat.rs が同じ流れを検査する",
        ),
    ),
    e(
        "docs/guide/tutorial.md",
        "use fandhe_backend_core::Middleware;",
        Plan::Check(Wrap {
            prelude: ROUTER,
            ..Wrap::FN
        }),
    ),
    e(
        "docs/guide/tutorial.md",
        "let server = Server::new()",
        Plan::Join,
    ),
    e(
        "docs/guide/ws-gate-extensions.md",
        "use fandhe_backend_core::Server;",
        Plan::Check(Wrap {
            prelude: "use fandhe_backend_plugin_hub_wiring::TenantGate;\nlet tenant_gate: TenantGate = todo!();\n",
            ..Wrap::FN
        }),
    ),
];

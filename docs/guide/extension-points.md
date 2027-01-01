# 拡張点自作ガイド

fandhe-backend のコアは、拡張点を 4 種の trait（`Middleware` / `UpgradeHandler` /
`RequestGate` / `Interceptor`）に集約する。前 3 者は定義が
`crates/core/src/extension.rs` にある同期 trait、`Interceptor` は
`crates/core/src/interceptor.rs` に定義されるレスポンダ系シームである。新機能を
追加するときは、まずこの 4 種か、次に述べる検査点 `AsyncRequestCheck` に載るかを検討する
（[`.claude/rules/coding-rust.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/.claude/rules/coding-rust.md)
の設計原則）。要求を通すかを DB などへの問い合わせを待って決めたいときは、この 4 種とは別の検査点
[`AsyncRequestCheck`](#asyncrequestcheck-で問い合わせてから決める) を使う。[`tutorial.md`](./tutorial.md) は `Middleware` の一例のみを扱うため、
本ページでは 4 種と `AsyncRequestCheck` の契約を比較した上で、それぞれの自作方法と守るべき規約を示す。

各 trait の完全な実装例（doc test として `cargo test --doc -p fandhe-backend-core`
で検証される）は `crates/core/src/extension.rs` の doc comment を正とする。
本ページのコード断片は要点の抜粋であり、二重管理をしない（[`README.md`](./README.md)
の原則）。

## 4 拡張点と `AsyncRequestCheck` の契約比較

| trait | 呼ばれるタイミング | できること | できないこと |
|-------|-------------------|-----------|-------------|
| `RequestGate` | ルーティング・アップグレード判定より**前** | `GateOutcome::Allow` / `Reject` による早期拒否（認証・認可・同意ゲート等、拒否応答は `Retry-After` 等ヘッダ付きも可） | `GateOutcome` に判定根拠データ（JWT クレーム等）を載せること（ハンドラへ渡す値は `RequestExtensions` 経由） |
| `AsyncRequestCheck` | 全ての `RequestGate` の許可後、`UpgradeHandler` より前（4 種とは別の非同期の検査点） | I/O を `await` してからの許可・拒否、ハンドラへ渡す値の追加 | 要求の本文を見ること、確立した接続の再検査 |
| `UpgradeHandler` | `RequestGate`・`AsyncRequestCheck` 通過後、既定 `Handler` より前 | 長時間接続（WebSocket 等）への**委譲判定**（`matches` が `bool` を返す） | フレーミング・接続奪取後の読み書き（プラグイン側の責務） |
| `Middleware` | `on_request`: ヘッド受理後・ルーティング前 / `on_response` / `on_response_with_status`: レスポンス送出後（後者は送出ステータス付き） | ロギング・メトリクス等の**観測** | リクエスト・レスポンスの変更（`head` は不変参照のみ） |
| `Interceptor` | `intercept`: `UpgradeHandler` 通過後・パスインターセプト型プラグインより前 / `map_response`: 応答の確定後（`intercept`・プラグイン・`Handler` のどれが決めたかを問わない）・レスポンス後処理型プラグインより前 | `Some(response)` によるリダイレクト等の応答確定、確定済み `Response` の書き換え | `RequestGate`・`AsyncRequestCheck` の拒否応答・パースエラー応答・Upgrade の 501・503 への適用（fail-closed 除外） |

登録は `Server` の builder メソッドで行い、いずれも複数登録できる。

| trait | 登録メソッド | 複数登録時の評価 | 実例プラグイン |
|-------|-------------|-----------------|---------------|
| `RequestGate` | `Server::gate` | 登録順に評価し、最初の `Reject` を優先 | `plugin-hub-wiring`（`TenantGate`） |
| `AsyncRequestCheck` | `Server::async_check` | 登録順に 1 つずつ走らせ、最初の `Reject` で止まる | なし（利用者のコード向け） |
| `UpgradeHandler` | `Server::upgrade_handler` | 登録順に `matches` を評価 | `plugin-websocket` |
| `Middleware` | `Server::middleware` | 登録順に `on_request` / `on_response_with_status`（既定実装が `on_response` へ委譲）を呼ぶ | `plugin-tracing` |
| `Interceptor` | `Server::interceptor` | `intercept` は登録順に評価し最初の `Some` を優先、`map_response` は登録順に逐次適用 | [`examples/with-interceptor`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/examples/with-interceptor) |

### 同期契約（4 trait 共通）

4 trait はいずれも**同期 API** である。`async fn` を trait に持ち込むと
`Box<dyn Middleware>` 等の trait object としてコアループが拡張点を保持する構成
（dyn 互換性）が壊れるためである。利用者の処理で async 契約なのは、既定ハンドラ（`Handler::handle`）と
検査点（`AsyncRequestCheck::check`）だけで、どちらも boxed future を返す。この非対称は意図的な設計である（`crates/core/src/server.rs` の
`Handler` doc・[`docs/design/async-handler.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/async-handler.md) を参照）。

## `RequestGate` を自作する

`check` はリクエストヘッドを検査し、`GateOutcome::Allow`（続行）または
`GateOutcome::Reject { response }`（早期拒否、`response` は検証済み
[`Response`]）を返す。`Retry-After` 等ヘッダ付き拒否応答を返せるよう、
検証済み `Response` を直接運ぶ設計になっている。

```rust,no_run
use fandhe_backend_core::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_http::request::RequestHead;

/// `X-Api-Key` ヘッダの有無だけを見る例（フェイルクローズ）。
struct ApiKeyGate;

impl RequestGate for ApiKeyGate {
    fn name(&self) -> &'static str {
        "api-key-gate"
    }

    fn check(&self, head: &RequestHead, _ctx: &GateContext, _extensions: &mut RequestExtensions) -> GateOutcome {
        match head.header("x-api-key") {
            Some(_) => GateOutcome::Allow,
            // 判定不能・情報欠落時は必ず Reject（フェイルクローズ）。
            // ヘッダ不要な最小構成は `GateOutcome::reject` ヘルパで足りる。
            None => GateOutcome::reject(401, Vec::new()),
        }
    }
}

let server = Server::new().handler(router).gate(ApiKeyGate);
```

`Retry-After` 等のヘッダを付与したい場合は、`Response` の検証済み構築 API
（`with_header` / `with_content_type`）で組み立ててから `Reject` へ渡す。

```rust,no_run
use fandhe_backend_core::{GateContext, GateOutcome, RequestExtensions, RequestGate};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

struct RateLimitGate;

impl RequestGate for RateLimitGate {
    fn name(&self) -> &'static str {
        "rate-limit-gate"
    }

    fn check(&self, _head: &RequestHead, _ctx: &GateContext, _extensions: &mut RequestExtensions) -> GateOutcome {
        let response = Response::new(429, b"{\"error\":\"rate limited\"}".to_vec())
            .with_content_type("application/json")
            .with_header("Retry-After", "30")
            .expect("リテラル値は構築時検証を通る");
        GateOutcome::Reject { response }
    }
}
```

ゲートが得た検証結果（認証済みの主体など）を同じリクエストのハンドラへ渡すには、
第 3 引数 `extensions: &mut RequestExtensions` へ型付きで入れる。全ゲートが `Allow` を
返したときだけ、コアが `RequestHead` へ移し、ハンドラは `head.extensions().get::<T>()` で読む
（`GateOutcome` は判定だけを運ぶ）。

```rust,ignore
struct Principal(String);

// ゲート側: 同じ型が既にあれば（`Err`）、検証結果の差し替えを避けて拒否する。
fn check(&self, head: &RequestHead, _ctx: &GateContext, extensions: &mut RequestExtensions) -> GateOutcome {
    let Some(user) = head.header("x-user") else {
        return GateOutcome::reject(401, Vec::new());
    };
    match extensions.insert(Principal(user.to_string())) {
        Ok(()) => GateOutcome::Allow,
        Err(_) => GateOutcome::reject(500, Vec::new()),
    }
}

// ハンドラ側: そのリクエストのゲートが入れた値だけが見える。
router.route("GET", "/me", |head, _body| match head.extensions().get::<Principal>() {
    Some(p) => Response::new(200, p.0.clone().into_bytes()),
    None => Response::empty(401),
});
```

値はリクエストと同じ寿命で、keep-alive の次のリクエスト・別接続・`Reject` 後には届かない
（`docs/design/gate-request-extensions.md`）。他のゲートや利用者コードによるなりすましを避けるため、
プラグインは外部から構築できない型を入れることを推奨する。

守るべき契約は次のとおり。

- **フェイルクローズ**: 判定に必要な情報が欠落・不正な場合、あるいは判定不能な
  場合は必ず `Reject` を返し、疑わしきは通過させない（[`.claude/rules/security.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/.claude/rules/security.md)
  の認可既定拒否の方針）
- **method で判定するゲートは `HEAD` も `GET` と同じに扱う**: `Router` は `GET` のルートで `HEAD` にも
  応答する（0.7.0 以降）。`GET` だけを検査すると、`HEAD` で検査を受けずにハンドラが動き、
  ステータスとヘッダが見える。`matches!(head.method(), "GET" | "HEAD")` のように判定する
- `Reject` が運ぶ `response` は `Response` の構築時検証（CR/LF/NUL 拒否・
  `Content-Length`/`Connection`/`Transfer-Encoding` の予約名拒否）を経た値の
  みで、任意文字列を無検証でヘッダ・ステータス行へ書き出す経路は存在しない
  （レスポンス分割・ヘッダインジェクション対策）
- 拒否応答のステータスは 200〜999 にする。それ以外は最終応答に使えないため、コアが空の 500 に
  変えて送る（`Handler`・`Interceptor`・プラグインの応答も同じ）
- 拒否レスポンス送出後も、登録済み `Middleware` の `on_response`（`on_response_with_status`）は呼ばれる
  （観測の一貫性）
- `check` の第 2 引数 `ctx: &GateContext` は accept したソケットの
  実 peer address を `ctx.peer_addr() -> Option<SocketAddr>` で提供する
  （IP ベース認可・レート制限のキー等に利用可能）。`tokio::io::duplex` 等の
  非ソケット経路では `None` になるフェイルクローズ契約であり、**peer address
  に基づく判定を行う実装は `None` の場合も必ず `Reject` を返すこと**
  （疑わしきは通過させない）
- リバースプロキシ・ロードバランサ配下では `peer_addr` はプロキシ自身の
  アドレスになる（`X-Forwarded-For` / `Forwarded` ヘッダはクライアント申告値
  であり偽装可能なため別物）。実 peer address を注入したい呼び出し元向けに
  `handle_connection_with_peer_addr` が公開 API として用意されている
  （詳細は `GateContext` の doc・
  [`docs/design/gate-peer-addr.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/gate-peer-addr.md)
  参照）

プロダクション水準の実例は `crates/plugin-hub-wiring` の `TenantGate`
（JWT 検証・テナント境界強制を `RequestGate` だけで実現）を参照する。

## `AsyncRequestCheck` で問い合わせてから決める

取り消し済みのトークンを共有の DB で確かめるなど、I/O を待たないと決められない認可に使う。全ての `RequestGate` が
許可した後に走り、HTTP の要求と WebSocket のアップグレードの両方に同じ検査が掛かる。ヘッダだけで決まる判定は、
安い `RequestGate` に置いて先に落とす。

```rust,no_run
use fandhe_backend_core::{
    AsyncRequestCheck, GateOutcome, RequestCheckContext, RequestCheckFuture,
};
use std::time::Duration;

/// 同期のゲートが検証して入れた値。
struct TokenId(String);
/// 検査がハンドラへ渡す値。
struct AllowedActions(Vec<String>);

/// 共有の保管先への問い合わせ（実際は DB のクライアント）。取り消し済みなら `None`。
async fn lookup(_token: &str) -> std::io::Result<Option<Vec<String>>> {
    Ok(Some(vec!["read".to_string()]))
}

struct RevocationCheck;

impl AsyncRequestCheck for RevocationCheck {
    fn name(&self) -> &'static str {
        "revocation"
    }

    fn check<'a>(&'a self, mut ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a> {
        Box::pin(async move {
            // 免除されたプリフライトは検証済みの値を持たない。
            if ctx.is_exempt_preflight() {
                return GateOutcome::Allow;
            }
            let Some(token) = ctx.head().extensions().get::<TokenId>() else {
                return GateOutcome::reject(401, Vec::new());
            };
            let found = tokio::time::timeout(Duration::from_secs(2), lookup(&token.0)).await;
            match found {
                Ok(Ok(Some(actions))) => match ctx.insert(AllowedActions(actions)) {
                    Ok(()) => GateOutcome::Allow,
                    Err(_) => GateOutcome::reject(500, Vec::new()),
                },
                Ok(Ok(None)) => GateOutcome::reject(401, Vec::new()),
                // 問い合わせの失敗・時間切れ: 判定できないので通さない。
                Ok(Err(_)) | Err(_) => GateOutcome::reject(503, Vec::new()),
            }
        })
    }
}
```

登録は `Server::async_check(RevocationCheck)`（複数可）。ゲートが入れた値は `ctx.head().extensions()` から読み、
`JwtGate::verified(ctx.head())` のような補助関数も使える。`ctx.insert` で足した値は、後の検査・ハンドラ・
アップグレード後の処理から読める。拒否した要求の値は捨てられる。

守るべき契約と、コアの扱いは次のとおり。

- **フェイルクローズ**: 問い合わせの失敗・時間切れ・必要な値の欠落では必ず拒否を返す
- **時間切れは実装側で付ける**: コアにも上限があり、達すると検査を捨てて 503 で接続を閉じる。ただし長さは接続の残り
  生存期間（既定 300 秒。少なくとも `min(30 秒, max_connection_lifetime)`）で、枠の占有を防ぐためのもの。待つ間は
  `max_connections` の枠を 1 つ使う。コアの上限に達すると、`Server::diagnostics` のシンクへ検査の `name` を付けて
  `DiagnosticEvent::RequestCheckTimedOut` が 1 件届く（検査自身が返した 503 では届かない）
- **途中で捨てられても壊れないように書く**: 相手が切断しても検査は最後まで走るが、コアの上限や停止の猶予の超過では、
  `await` の途中で future が drop される
- **ブロッキング I/O を行わない**: 同じワーカーのほかの接続が止まり、コアの上限も効かない
- **graceful shutdown**: 待つ間に停止が始まった要求は、猶予の中で最後まで処理して `Connection: close` で閉じる。
  アップグレードは、許可しても 503 になる。猶予を超えたら応答なしで閉じる。`rebind` で listener を差し替えたときに
  待っていた要求も同じ扱いになる
- **プリフライト**: 認証のゲートが免除した要求にも走る。検証済みの値がないため、`ctx.is_exempt_preflight()` で見分ける。
  見分けずに値を必須とすると、プリフライトも拒否される。許可しても、届く先は `Handler::handle_exempt_preflight` だけ。
  プリフライトの形の要求は誰でも送れる。未認証の要求で DB への問い合わせが起きないよう、見分けるのは問い合わせより前にする
- **panic**: 要求は通らず、応答なしで接続が閉じる。ほかの接続は動き続ける。シンクへ検査の `name` を付けて
  `DiagnosticEvent::RequestCheckPanicked` が 1 件届く（`panic = "abort"` のビルドでは届かない）
- 拒否の応答の扱い（ヘッダ・ステータスの制約、`Middleware` の呼び出し）は `RequestGate` と同じ

決めた理由とほかの案は
[`docs/design/async-request-check.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/async-request-check.md) を参照。

## `UpgradeHandler` の役割

`UpgradeHandler` がコアに公開するのは**委譲判定のみ**である。`matches` が
`true` を返すと、コアは当該接続の以降の処理を Upgrade 型プラグイン
（`plugin-websocket` 等）へ委譲する。ハンドシェイク検証・フレーミング・
アップグレード後の読み書きは trait の責務外であり、プラグイン側に閉じる。

```rust,no_run
use fandhe_backend_core::UpgradeHandler;
use fandhe_backend_http::request::RequestHead;

struct WebSocketUpgrade;

impl UpgradeHandler for WebSocketUpgrade {
    fn name(&self) -> &'static str {
        "websocket-upgrade"
    }

    fn matches(&self, head: &RequestHead) -> bool {
        head.header("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
    }
}
```

自作時の注意は次のとおり。

- 実例である `websocket` feature では、利用者は `UpgradeHandler` を直接書かず
  `Server::websocket(config)` を呼ぶ。コアが内部でアダプタを登録し、委譲成立後の
  処理は `fandhe-backend-plugin-websocket` が担う
- `matches` が `true` を返したのに委譲先の Upgrade 型プラグインが存在しない場合
  （feature 無効・未登録）、コアは黙って落とさず **501 を返して接続を閉じる**。
  自作の `UpgradeHandler` を単独で登録しても長時間接続処理は成立しない点に注意する
- 委譲が成立した接続では `Middleware::on_response`（`on_response_with_status`）は呼ばれない（委譲時は
  呼ばない契約）。`Middleware` 実装側は「`on_request` が必ず `on_response` を
  伴う」と仮定してはならない

## `Middleware` の非同期 I/O 規約

`Middleware` は同期 API だが、実装内で**同期ブロッキング I/O を行ってはならない**。
`on_request` / `on_response_with_status`（`on_response`）はコアのリクエストループから直接呼ばれるため、
ここでのブロッキングはスループットに直結する（実測で最大 25% の劣化を確認済み。
`AGENTS.md` の「規約: ミドルウェア非同期 I/O 必須化」を参照）。

ロギング等で I/O が必要な場合は、次のパターンに従う。

- **チャネル送信パターン**: `on_request` / `on_response_with_status` では非同期チャネル
  （`tokio::sync::mpsc` 等）への送信・アトミック操作等の非ブロッキング操作に
  留め、実際のファイル・ネットワーク I/O は別タスクで行う
- カウンタ等の軽量な状態は `AtomicUsize` 等の内部可変性で持ち、`&self` の
  不変参照のみで完結させる（ロック保持も避ける）
- `name()` が返す識別名・ログ出力にリクエスト内容（トークン・PII）を含めない
  （[`.claude/rules/security.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/.claude/rules/security.md)）

プロダクション実装は `crates/plugin-tracing` を参照する。`tracing-appender` の
non-blocking writer（非同期・バッファ済み I/O）へ記録を委ね、`on_response_with_status`
の 1 点に記録を集約している（`Middleware` trait には request/response を跨いで
per-request 状態を運ぶ経路がないため）。

## `Interceptor`（ユーザー向けインターセプト・レスポンス改変）

先行 3 拡張点（`RequestGate` / `UpgradeHandler` / `Middleware`）はいずれも
「リクエストを弾く」「観測する」「長時間接続へ委譲する」だけで、**リダイレクトを返す**・
**確定済みレスポンスの body を差し替える**ことができない。この 2 用途向けに
`Interceptor` trait（`crates/core/src/interceptor.rs`）を追加した。先行 3 拡張点
いずれでも表現できない場合に限り新規 trait を追加するという原則の下で 4 種目として
採用されたが、`Handler` と同じ「レスポンダ系シーム」として feature ゲートなしで
常時利用できる（詳細な設計判断は
[`docs/design/interceptor-extension-point.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/interceptor-extension-point.md)）。

```rust,no_run
use fandhe_backend_core::interceptor::Interceptor;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

/// `/old` を `/new` へ 301 で正規化する例。
struct RedirectOld;

impl Interceptor for RedirectOld {
    fn name(&self) -> &'static str {
        "redirect-old"
    }

    fn intercept(&self, head: &RequestHead, _body: &[u8]) -> Option<Response> {
        if head.path() == "/old" {
            Response::redirect(301, "/new").ok()
        } else {
            None
        }
    }
}
```

登録は `Server::interceptor(...)`（複数登録可、`RequestGate`/`Middleware` と同じ
builder パターン）。

| フック | 呼ばれるタイミング | できること |
|-------|-------------------|-----------|
| `intercept` | `UpgradeHandler` 通過後・`plugin::try_intercept`（static 等）より前 | `Some(response)` で応答を確定させ、以降のプラグイン評価・`Handler` をスキップ |
| `map_response` | 最終応答（`intercept`/プラグイン/`Handler` いずれか）確定後・CORS/圧縮より前 | 確定済み `Response` を任意に書き換えて返す |

- 複数 `Interceptor` を登録した場合、`intercept` は登録順に評価し最初の `Some`
  が勝つ（以降は呼ばれない）。`map_response` は登録順に**逐次適用**する
  （各実装が前段の戻り値を受け取る）
- `intercept` が `plugin::try_intercept`（`static`/`graphql` 等の設定登録型プラグイン）
  より**前**に評価されるため、利用者は登録済みプラグインの応答をインターセプトで
  先取りできる（末尾スラッシュ 301 正規化のユースケース）
- `map_response` は CORS ヘッダ付与・gzip 圧縮より**前**に適用されるため、書き換え後の
  body に対して圧縮・ヘッダ付与が効く。ストリーミング応答（`Handler::handle_streaming`）
  でも評価順序は同じ（`map_response` → CORS ヘッダ付与 → 明示 opt-in 時のみチャンク単位の
  gzip 圧縮（HTTP/1.1 chunked 経路限定））だが、適用対象はヘッドのみである（後述）
- `RequestGate`・`AsyncRequestCheck` の拒否応答・パースエラー応答・Upgrade の 501・503 には適用されない
  （fail-closed。既存の `finalize_response` と同一の除外方針）
- ストリーミング応答（`Handler::handle_streaming`）には、ヘッド確定時に 1 回だけ
  登録順で適用される。反映されるのはステータス・`Content-Type`・追加ヘッダのみで、
  chunked framing はコアが直接組み立てるため `map_response` が返した `Response` の
  body は反映されず破棄される契約（詳細は
  [`Interceptor` 契約リファレンス](../api/interceptor-api.md)の「ストリーミング応答への適用」節を参照）
- `intercept`/`map_response` とも `Middleware` と同じ同期契約（同期ブロッキング I/O
  禁止）。カスタム 404 ページ等の静的コンテンツは起動時にメモリへプリロードしておく
- リダイレクト（`intercept`）とレスポンスヘッダ付与（`map_response`）の最小配線例は
  [`examples/with-interceptor/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/examples/with-interceptor)
  （独立して `cargo run` できるサンプル、[サイト版](/fandhe-backend/examples/with-interceptor/)）を参照

## セキュリティ・制約

- 4 trait と `AsyncRequestCheck` は `Send + Sync` 境界が必須である。拡張点の実装は複数ワーカー
  スレッドから共有参照される（この境界を欠くとビルドが通らない）
- `Middleware` は `head` を変更してはならない契約だが、コアはこれを型では
  強制しない。実装者が守る規約として doc に明記されている
- `GateOutcome` は許可/拒否の判定結果のみを運び、JWT クレーム等のプラグイン
  固有データをコアへ持ち込まない（依存方向は常に「プラグイン → コア」の一方向）
- 拡張点の評価順序（`RequestGate` → `AsyncRequestCheck` → `UpgradeHandler` → `Interceptor::intercept` →
  パスインターセプト型プラグイン → 既定 `Handler` → `Interceptor::map_response` →
  レスポンス後処理型プラグイン）は固定であり、利用者側で変更できない

## 関連ドキュメント

- `AsyncRequestCheck` の設計判断（時間切れ・切断・停止・プリフライト・panic）:
  [`docs/design/async-request-check.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/async-request-check.md)
- 段階的なチュートリアル（`Middleware` の実装から feature 有効化まで）:
  [`tutorial.md`](./tutorial.md)
- feature 構成別の実行可能サンプル: [`feature-samples.md`](./feature-samples.md)
- プラグイン境界パターンの設計判断:
  [`docs/design/plugin-boundary.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/plugin-boundary.md)
- `Interceptor`（3 拡張点で表現できないリダイレクト・レスポンス改変）の設計判断:
  [`docs/design/interceptor-extension-point.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/interceptor-extension-point.md)
- `Interceptor` の契約リファレンス（公開 API 一覧・評価順序・セキュリティ観点）:
  [`../api/interceptor-api.md`](../api/interceptor-api.md)
- 既定 `Handler` の async 化（3 拡張点を同期に据え置く判断）:
  [`docs/design/async-handler.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/async-handler.md)

//! プラグインのパスインターセプト型・Upgrade 型シームヘルパー。
//!
//! [`crate::server`] の `handle_connection` が呼ぶ固定シグネチャの委譲窓口を集約する。
//! `#[cfg(feature = "...")]` を本モジュールの外へ漏らさないことで、コアループ本体を feature で
//! 分岐させない設計規約（`crates/core/src/server.rs` 冒頭の doc、PoC-3）を守る:
//! - [`try_intercept`][]: リクエスト/レスポンス完結型プラグイン（WebRTC シグナリングプロキシ等）への
//!   パスインターセプト
//! - [`try_handle_upgrade`][]: 長時間接続（WebSocket 等）への完全委譲（`UpgradeHandler::matches`
//!   成立後、コア側の読み取りバッファ解放を経て呼ばれる）
//!
//! feature が 1 つも有効でない場合、両関数とも即座に `None` を返すだけで、実行時コスト・依存・
//! コード・`unsafe` を一切追加しない（pay-for-what-you-use）。新しいプラグインは本モジュールへ
//! cfg-gated な分岐を追加して配線する（`docs/design/plugin-boundary.md`）。
//!
//! レスポンス後処理型のシームは 3 つ:
//! - [`finalize_response`]: CORS → 圧縮の順に逐次適用する（`Middleware::on_response` は応答への参照を
//!   持たず CORS ヘッダ付与に使えないため。`crates/plugin-cors/src/lib.rs` の crate doc）。`async fn` で、
//!   body 長がしきい値以上の圧縮は `tokio::task::spawn_blocking` へ切り離す（巨大応答の gzip が
//!   tokio ワーカスレッドを占有しテールレイテンシへ波及するのを防ぐ。`docs/design/plugin-boundary.md`
//!   5.10.7 節）
//! - [`finalize_streaming_head`]: ストリーミング応答のヘッドへ CORS を適用する（同 5.9.7 節）
//! - [`prepare_streaming_compression`]: 専用エンコーダ [`StreamingBodyEncoder`] で body 全体を
//!   バッファリングせずチャンク単位に gzip 圧縮する

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::OwnedSemaphorePermit;

use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

use crate::server::Server;

/// 世代（`shutdown_flag` + `CancelSafeJoinSet` のペア、`crates/core/src/workers.rs` の
/// `Coordinator` を参照）ごとに 1 個保持するキャンセル発火源
/// （`docs/design/ws-cancellation-propagation.md` 5.1 節）。
///
/// 最終 graceful shutdown・rebind 世代 drain の両経路が同一の世代構造体（同一 `watch::Sender`）を
/// 発火源として共有する。`websocket` feature 無効時はフィールドを持たない ZST で、`fire`・`subscribe`
/// は no-op（pay-for-what-you-use、設計 6.1 節）。
pub(crate) struct GenerationCancel {
    #[cfg(feature = "websocket")]
    tx: tokio::sync::watch::Sender<bool>,
}

impl GenerationCancel {
    /// 新しい世代のキャンセル発火源を構築する。`run_until` が世代交代の
    /// たび（rebind 時・`BoundServer::bind` 時）に呼ぶ。`websocket` feature
    /// 無効時は `watch::channel` を生成せずゼロコストで戻る。
    pub(crate) fn new() -> Self {
        #[cfg(feature = "websocket")]
        {
            let (tx, _rx) = tokio::sync::watch::channel(false);
            Self { tx }
        }
        #[cfg(not(feature = "websocket"))]
        {
            Self {}
        }
    }

    /// この世代のキャンセルを発火する。最終 shutdown は
    /// `Coordinator::shutdown` 内で `shutdown_flag` を立てた直後、rebind は
    /// `spawn_generation_drain` が生成する drain タスクの冒頭で 1 回だけ
    /// 呼ぶ（設計 5.2 節「drain 開始時に 1 回だけ発火する」）。複数回
    /// 呼んでも冪等（`true` を送り続けるだけ）。
    pub(crate) fn fire(&self) {
        #[cfg(feature = "websocket")]
        {
            // `watch::Sender::send` は受信側が 0 件だと値を更新せず `Err` を返す（`bind` 直後や
            // 全 WS セッション終了後の世代で起こりうる）。fire() の後に subscribe した受信側が
            // 現在値 `true` を観測できる前提（設計 3.1 節）が崩れるため、受信側の有無に関わらず
            // 無条件に更新する `send_replace` を使う。
            self.tx.send_replace(true);
        }
    }

    /// この世代に属する 1 コネクション分のキャンセルハンドル（[`UpgradeCancel`]）
    /// を発行する。`run_until` が接続を spawn する際に呼び、
    /// `handle_connection_with_permit` → `try_handle_upgrade` へ伝搬する。
    pub(crate) fn handle(&self) -> UpgradeCancel {
        #[cfg(feature = "websocket")]
        {
            UpgradeCancel {
                rx: Some(self.tx.subscribe()),
                #[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
                keepalive: None,
            }
        }
        #[cfg(not(feature = "websocket"))]
        {
            UpgradeCancel {}
        }
    }
}

/// 1 コネクション分のキャンセル購読ハンドル（[`GenerationCancel::handle`] が発行）。
/// `Clone` 可能（`watch::Receiver` は `Clone`）。
///
/// [`handle_connection`][crate::server::handle_connection] /
/// [`handle_connection_with_peer_addr`][crate::server::handle_connection_with_peer_addr]
/// （`BoundServer::run_until` を経由しない直接呼び出し）は
/// [`UpgradeCancel::disabled`] を渡す。これらの経路には世代の概念がなく、
/// 発火するキャンセルシグナル自体が存在しないため（`handle_connection` の
/// doc「シャットダウンなし」と同じ扱い）。
pub(crate) struct UpgradeCancel {
    #[cfg(feature = "websocket")]
    rx: Option<tokio::sync::watch::Receiver<bool>>,
    /// 接続の寿命に紐づく保持物（per-core の active 接続数ガード等）。Upgrade 委譲時は
    /// セッションタスクへ move され、セッション終了まで解放されない。
    #[cfg(all(
        feature = "websocket",
        feature = "unstable-per-core",
        target_os = "linux"
    ))]
    keepalive: Option<Box<dyn std::any::Any + Send>>,
}

impl UpgradeCancel {
    /// 発火しないハンドル（`BoundServer::run_until` を経由しない直接呼び出し
    /// 向け、上記型 doc を参照）。
    pub(crate) fn disabled() -> Self {
        #[cfg(feature = "websocket")]
        {
            Self {
                rx: None,
                #[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
                keepalive: None,
            }
        }
        #[cfg(not(feature = "websocket"))]
        {
            Self {}
        }
    }

    /// 接続の寿命に紐づく保持物を載せる。Upgrade 委譲（WebSocket）では [`try_handle_upgrade`] が
    /// これをセッションタスクへ move し、委譲後も保持物が生き続ける。
    #[cfg(all(
        feature = "websocket",
        feature = "unstable-per-core",
        target_os = "linux"
    ))]
    pub(crate) fn with_keepalive(mut self, keepalive: Box<dyn std::any::Any + Send>) -> Self {
        self.keepalive = Some(keepalive);
        self
    }

    /// 保持物を取り出す（[`try_handle_upgrade`] がセッションタスクへ move するため）。
    #[cfg(all(
        feature = "websocket",
        feature = "unstable-per-core",
        target_os = "linux"
    ))]
    pub(crate) fn take_keepalive(&mut self) -> Option<Box<dyn std::any::Any + Send>> {
        self.keepalive.take()
    }

    /// キャンセル発火を待つ `Future` へ変換する（設計 3.2 節 (i)。`watch::Receiver` を委譲境界越しに
    /// 直接渡さず `Future` として渡し、`plugin-websocket` 側に `tokio` の `sync` feature を要求しない）。
    ///
    /// # TOCTOU 回避（設計 3.1 節「消費側の必須実装」）
    ///
    /// [`tokio::sync::watch::Receiver::wait_for`] を使う。単純な `changed()` は生成後の変更しか
    /// 検出できず、`fire()` が先に呼ばれた後に新規 subscribe すると永久に解決しない（委譲確定は
    /// リクエスト処理と非同期に進むため、この競合は実際に起こりうる）。`wait_for(|&v| v)` は
    /// 現在値を先に確認するので、既に `true` なら即座に解決する。
    ///
    /// `disabled()`（`rx = None`）は `std::future::pending()` を返し、永久に解決しない。
    /// `websocket` feature 無効時は [`try_handle_upgrade`] が呼ばないため、feature 限定にして
    /// dead code 警告を防ぐ。
    #[cfg(feature = "websocket")]
    pub(crate) fn into_future(
        self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        match self.rx {
            Some(mut rx) => Box::pin(async move {
                // 送信側（`GenerationCancel`）が全 drop された場合（通常運用では起こらない）、
                // `wait_for` は `Err` を返す。世代自体の終了を意味するため、キャンセルなし扱いでは
                // なくキャンセル済みとして即座に解決する（安全側。設計 8 節「シグナル取りこぼし」）。
                let _ = rx.wait_for(|&v| v).await;
            }),
            None => Box::pin(std::future::pending()),
        }
    }
}

/// WebRTC セッション（`PeerConnection`）の有界 drain シーム
/// （`docs/design/ws-cancellation-propagation.md` 10 節「WS 以外への水平展開」）。
///
/// [`GenerationCancel`]/[`UpgradeCancel`]（WS 委譲タスク向け、世代別購読）とは独立したシーム。
/// `plugin-webrtc` はパスインターセプト型で、セッションはプロセス内レジストリ
/// `WebRtcConfig::registry` で世代非依存に生存するため、発火時点のアクティブ接続スナップショットを
/// close するレジストリ drain 型にする（`fandhe_backend_plugin_webrtc::{close_active_peers,
/// drain_for_shutdown}` へ委譲）。`webrtc` feature 無効時・`Server::webrtc` 未登録時はフィールドを
/// 持たない ZST/no-op（pay-for-what-you-use）。
///
/// `Clone` は `WebRtcConfig` が `Arc` ベースで安価に共有できることに従う（`run_until` が世代交代の
/// たびに `spawn_generation_drain` へ複製を渡しつつ、自身は最終 shutdown まで元を保持するため）。
#[derive(Clone)]
pub(crate) struct SessionDrain {
    #[cfg(feature = "webrtc")]
    config: Option<fandhe_backend_plugin_webrtc::WebRtcConfig>,
    /// 試験用: 発火のたびに完了待ちの future を作る（協調層の順序試験で完了を遅らせる）。
    #[cfg(test)]
    test_wait: Option<TestWaitFactory>,
}

#[cfg(test)]
type TestWaitFactory = std::sync::Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

/// [`SessionDrain::fire_tracked`] が返す、drain 完了の待ちハンドル。
///
/// 待たずに drop すると drain タスクは切り離されて走り続ける（[`SessionDrain::fire`] と同じ）。
/// `webrtc` 無効時・未登録時は何も持たず、[`SessionDrainDone::wait`] は即座に戻る。
pub(crate) struct SessionDrainDone {
    #[cfg(feature = "webrtc")]
    handle: Option<tokio::task::JoinHandle<()>>,
    #[cfg(test)]
    test_wait: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>>,
}

impl SessionDrainDone {
    /// drain タスクの完了まで待つ。呼び出し側が共通の grace 期限で有界化する。
    pub(crate) async fn wait(self) {
        #[cfg(feature = "webrtc")]
        if let Some(handle) = self.handle {
            let _ = handle.await;
        }
        #[cfg(test)]
        if let Some(fut) = self.test_wait {
            fut.await;
        }
    }
}

/// 1 接続あたりの `PeerConnection::close()` 待ちの上限。超えても `close()` 自体は中断せず、
/// `fandhe_backend_plugin_webrtc` 側の切り離したタスクで完了まで続く（webrtc 0.21 は close せずに
/// drop するとドライバが残るため、待ちの上限と close の完遂を分離している）。
///
/// `run_until` の「grace + ε 以内に必ず戻る」保証（permit 回収タイムアウト、`server.rs` の doc）を
/// [`SessionDrain::fire`] が妨げないよう、`fire` は drain 処理を detached タスクへ切り離す。
/// WS 側の `CLOSE_GRACE`（`crates/plugin-websocket`）と役割は同様だが、DTLS/SCTP のクローズ
/// シーケンスは Close frame 応答待ちと性質が異なるため独立した定数とする。
#[cfg(feature = "webrtc")]
const SESSION_DRAIN_CLOSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

impl SessionDrain {
    /// `Server` に登録済みの [`fandhe_backend_plugin_webrtc::WebRtcConfig`]（あれば）を束縛して構築する。
    /// `WebRtcConfig` は世代を跨いで共有されるため、世代単位で作り直さず `run_until` の開始時に
    /// 1 度だけ構築する。
    pub(crate) fn new(server: &Server) -> Self {
        #[cfg(feature = "webrtc")]
        {
            Self {
                config: server.webrtc_config().cloned(),
                #[cfg(test)]
                test_wait: None,
            }
        }
        #[cfg(not(feature = "webrtc"))]
        {
            let _ = server;
            Self {
                #[cfg(test)]
                test_wait: None,
            }
        }
    }

    /// 試験用: 発火のたびに `make()` の future を完了待ちとして返すようにする。
    #[cfg(test)]
    pub(crate) fn with_test_wait(mut self, make: TestWaitFactory) -> Self {
        self.test_wait = Some(make);
        self
    }

    /// drain を発火する。`is_final` が `true` なら最終 graceful shutdown 相当
    /// （[`fandhe_backend_plugin_webrtc::drain_for_shutdown`]、以降の新規登録を拒否したうえで既存接続を
    /// close）、`false` なら rebind 世代 drain 相当（スナップショットの close のみ、
    /// [`fandhe_backend_plugin_webrtc::close_active_peers`]）。使い分けは
    /// `docs/design/ws-cancellation-propagation.md` 10 節。
    ///
    /// 呼び出し元（`run_until`・`spawn_generation_drain`）をブロックしないよう、drain 処理は
    /// `tokio::spawn` した detached タスクへ切り離す（`PeerConnection::close()` は有界だが非ゼロ時間の
    /// 非同期 I/O を伴うため）。`Server::webrtc` 未登録（`config` が `None`）なら何もしない。
    pub(crate) fn fire(&self, is_final: bool) {
        let _ = self.fire_tracked(is_final);
    }

    /// [`SessionDrain::fire`] と同じ発火で、完了を待てるハンドルを返す。
    ///
    /// 協調層が N ワーカのランタイム停止より先に drain を終えるために使う（有界化は呼び出し側）。
    pub(crate) fn fire_tracked(&self, is_final: bool) -> SessionDrainDone {
        #[cfg(feature = "webrtc")]
        let handle = self.config.clone().map(|config| {
            tokio::spawn(async move {
                if is_final {
                    fandhe_backend_plugin_webrtc::drain_for_shutdown(
                        &config,
                        SESSION_DRAIN_CLOSE_TIMEOUT,
                    )
                    .await;
                } else {
                    fandhe_backend_plugin_webrtc::close_active_peers(
                        &config,
                        SESSION_DRAIN_CLOSE_TIMEOUT,
                    )
                    .await;
                }
            })
        });
        #[cfg(not(feature = "webrtc"))]
        let _ = is_final;
        SessionDrainDone {
            #[cfg(feature = "webrtc")]
            handle,
            #[cfg(test)]
            test_wait: self.test_wait.as_ref().map(|make| make()),
        }
    }
}

/// 登録済みプラグインへパスインターセプトを試みる。
///
/// `RequestGate` → `UpgradeHandler` の評価を通過し、既定 `Handler::handle` を呼ぶ直前に
/// `handle_connection` が呼ぶ（`crates/core/src/server.rs` 冒頭の処理フロー doc を参照）。
/// - `Some(response)`: プラグインが処理を完結させた。呼び出し元は既定 `Handler` を呼ばずに送出する
/// - `None`: 対象パスではない、またはプラグイン無効。呼び出し元は既定 `Handler::handle`
///   （未登録時 404）へフォールスルーする
///
/// `webrtc-proxy`・`webrtc`・`graphql`・`openapi`・`static` のいずれも無効なら `server`/`head`/`body`
/// を一切参照せず即座に `None` を返す（依存ツリーにもプラグイン crate は現れない）。`graphql` は
/// `webrtc-proxy`・`webrtc` と同じ設定登録型で、スキーマ未登録時は feature が有効でもフォールスルーする。
///
/// `webrtc-proxy`・`webrtc` が同時に有効な場合は `webrtc-proxy`（別プロセス切り出し型、REQ-8 の MVP
/// 推奨方式）を先に評価し、`Some` を返した時点で `webrtc`（in-process 型）は評価しない
/// （通常はどちらか片方のみ登録する。`Server::webrtc_proxy` / `Server::webrtc` の doc を参照）。
pub(crate) async fn try_intercept(
    server: &Server,
    head: &RequestHead,
    body: &[u8],
) -> Option<Response> {
    #[cfg(feature = "webrtc-proxy")]
    {
        if let Some(config) = server.webrtc_proxy_config()
            && let Some(response) =
                fandhe_backend_plugin_webrtc_proxy::try_handle_rtc_offer(head, body, config).await
        {
            return Some(from_plugin_response(response));
        }
    }

    #[cfg(feature = "webrtc")]
    {
        if let Some(config) = server.webrtc_config()
            && let Some(response) =
                fandhe_backend_plugin_webrtc::try_handle_rtc_offer(head, body, config).await
        {
            return Some(response);
        }
    }

    // `server.graphql_config()` が `Some` のときのみ実行する設定登録型。未登録時は feature が
    // 有効でもフォールスルーする（`crates/plugin-graphql` の doc を参照）。
    #[cfg(feature = "graphql")]
    {
        if let Some(config) = server.graphql_config()
            && let Some(response) =
                fandhe_backend_plugin_graphql::try_handle_graphql(head, body, config).await
        {
            return Some(from_graphql_response(response));
        }
    }

    // `GET` / `HEAD` の `/openapi.json` / `/openapi.yaml` の静的サービング。`HEAD` も `GET` と
    // 同じ `Response` を組み立て、本文は送信時に落とす（`send_buffer::omits_body`）。
    // `server.openapi_registration()` が
    // フレームワーク固定スキーマ（`Embedded`）と利用者独自スキーマ（`Custom`、
    // `crates/plugin-openapi/src/custom.rs::OpenApiDoc`）を同一分岐で扱い、`Disabled`（既定）時は
    // feature が有効でもフォールスルーする（`Server::openapi` / `Server::openapi_with` の doc）。
    // json/yaml は `head.target()` の完全一致（クエリ付きはフォールスルー）で排他的に分岐する。
    #[cfg(feature = "openapi")]
    {
        use crate::server::OpenApiRegistration;

        let serves = matches!(head.method(), "GET" | "HEAD");
        if serves && head.target() == "/openapi.json" {
            let body = match server.openapi_registration() {
                OpenApiRegistration::Disabled => None,
                OpenApiRegistration::Embedded => Some(
                    fandhe_backend_plugin_openapi::OPENAPI_JSON
                        .as_bytes()
                        .to_vec(),
                ),
                OpenApiRegistration::Custom(doc) => Some(doc.json().to_vec()),
            };
            if let Some(body) = body {
                return Some(Response::new(200, body).with_content_type("application/json"));
            }
        }
        if serves && head.target() == "/openapi.yaml" {
            let body = match server.openapi_registration() {
                OpenApiRegistration::Disabled => None,
                OpenApiRegistration::Embedded => Some(
                    fandhe_backend_plugin_openapi::OPENAPI_YAML
                        .as_bytes()
                        .to_vec(),
                ),
                // `with_yaml` 未登録（`yaml()` が `None`）なら既定 `Handler`
                // へフォールスルーする（`OpenApiDoc::with_yaml` の doc を参照）。
                OpenApiRegistration::Custom(doc) => doc.yaml().map(<[u8]>::to_vec),
            };
            if let Some(body) = body {
                return Some(
                    Response::new(200, body)
                        // RFC 9512 が定める YAML の正式メディアタイプ。MIME
                        // スニッフィングの余地を残さないため常に明示する
                        // （`.claude/rules/security.md` A05）。
                        .with_content_type("application/yaml"),
                );
            }
        }
    }

    // 静的ファイル配信。`server.static_files_config()` が `Some`（明示登録済み）のときのみ
    // `try_handle_static` へ委譲する（未登録時は feature が有効でもフォールスルー）。ファイル I/O は
    // プラグイン側の `spawn_blocking` に閉じ、接続タスクをブロックしない（`.claude/rules/coding-rust.md`）。
    //
    // イシュー #419: `StaticFilesConfigBuilder::fallthrough_on_miss` が
    // 有効で配信対象を確定できないとき `try_handle_static` は `None` を返し、通常の対象外パスと
    // 同じ経路で既定 `Handler` へフォールスルーする（mount `/` で静的サイトと `Router` の動的
    // ルートを共存できる）。
    // `HEAD` にも `GET` と同じ応答（本文付き）が返る。本文は、ヘッダを確定させた後の送信時に
    // 落とす（`crate::send_buffer::omits_body`）。
    #[cfg(feature = "static")]
    {
        if let Some(config) = server.static_files_config() {
            let response = if head.method() == "HEAD" {
                fandhe_backend_plugin_static::try_handle_static_head(head, config).await
            } else {
                fandhe_backend_plugin_static::try_handle_static(head, config).await
            };
            if response.is_some() {
                return response;
            }
        }
    }

    // feature 構成によっては上の cfg ブロックの一部・全部が消え、引数が未使用
    // になりうる（webrtc-proxy 無効時は `server`・`body`、両方無効時は
    // `head` も未使用）。参照型（`Copy`）の再読み込みは各分岐での使用有無に
    // 関わらず安全なため、無条件の no-op で一括して警告を防ぐ。
    let _ = (server, head, body);

    None
}

/// `fandhe_backend_plugin_webrtc_proxy::Response`（プラグイン側の中間表現）を
/// [`fandhe_backend_http::response::Response`] へ変換する。
///
/// `content_type` は [`Response::with_content_type`] が `&'static str` のみを
/// 受け付ける制約に従う。プラグイン側の `content_type` フィールドも
/// `&'static str` に限定されているため、変換経路に外部入力由来の動的文字列が
/// 混入する余地はない（`crates/http/src/response.rs` の doc を参照）。
#[cfg(feature = "webrtc-proxy")]
fn from_plugin_response(response: fandhe_backend_plugin_webrtc_proxy::Response) -> Response {
    Response::new(response.status, response.body).with_content_type(response.content_type)
}

/// [`UpgradeHandler::matches`][crate::extension::UpgradeHandler::matches] が `true` を返した接続を
/// プラグイン側へ委譲する、一定シグネチャの Upgrade 型委譲シーム。
///
/// `crates/core/src/server.rs` の `handle_connection` から、読み取りバッファ解放・残余バイト列
/// （`leftover`）退避の直後に呼ばれる。
/// - `Some(stream)`: 委譲されなかった。`websocket` feature 無効時・`server.websocket_configs()` が空・
///   どの設定にも `fandhe_backend_plugin_websocket::matches` が一致しない場合で、呼び出し元は後続処理
///   （501 応答。`server.rs` の doc を参照）を続ける
/// - `None`: 完全に委譲済み。呼び出し元はこれ以上ストリームに触れない
///
/// # 委譲後の専用タスク再 spawn
///
/// マッチ確定時、ハンドシェイク + メッセージハンドラループ（既定エコー、`WebSocketConfig::with_handler`
/// で差し替え可能）を提供する `fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr` を、`handle_connection`
/// タスク内でインライン await せず `tokio::spawn` した専用タスクへ切り離す。インライン await すると、
/// `read_request`・応答直列化等を含む大きなステートマシンが WS 接続の生存中ずっとメモリに残る
/// （PoC-7 実測で接続あたり RSS が axum 比 155.2% となり、成功基準 110% を満たさなかった残差要因）。
/// マッチ確定と同時に `handle_connection` 側は `None` を受けて即座に終了して解放し、新タスクは WS
/// セッションのみを載せた小さな future になる（`docs/design/plugin-boundary.md` 5 節
/// 「委譲後の専用タスク再 spawn」）。
///
/// # `permit` の契約
///
/// 同時接続数上限は [`BoundServer::run`][crate::server::BoundServer::run] が保持する
/// `OwnedSemaphorePermit` で強制される。素朴に再 spawn すると、元タスクの終了で permit が解放され、
/// 長時間生存する WS セッションが `max_connections` の上限強制から漏れる
/// （リソース枯渇 DoS、`.claude/rules/security.md`）。
/// - 前提: 呼び出し元は `permit`（`&mut Option<OwnedSemaphorePermit>`）を渡す
/// - 動作: マッチ確定時に [`Option::take`] で所有権を奪って新タスクへ move する。呼び出し元には
///   `None` が残り、通常の permit drop 経路は何も解放しない
/// - 解放: 新タスク内で WS セッション終了（タスクの戻り）まで保持される
///
/// `websocket` feature 無効時は引数を一切参照せず即座に `Some(stream)` を返し、
/// `fandhe_backend_plugin_websocket` への依存・呼び出しコード・`tokio::spawn` もバイナリに含まれない。
///
/// [`fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr`] 内のエラー（ハンドシェイク検証違反・I/O・
/// プロトコルエラー）は新タスクの境界で吸収し、panic としてコア境界を越えさせない
/// （`.claude/rules/coding-rust.md`）。エラー時は接続を静かにクローズしたものとして扱い
/// （`handle_upgrade_with_peer_addr` が 400/426 応答の送出または I/O エラー時の未送出クローズを内部で行うため）、
/// 呼び出し元がフォールバック応答を重ねる必要はない。新タスク内の panic も `tokio::spawn` の境界で
/// 隔離され、accept ループへは波及しない。診断へ報告するのは、受理判定フックの誤りを示す
/// `WsError::NonFinalRejection` だけ（500 の送信後に 1 件）。
///
/// # 世代キャンセルシグナル
///
/// `cancel`（[`UpgradeCancel`]、`handle_connection_with_permit` 経由で `run_until` の世代から伝搬）は
/// [`UpgradeCancel::into_future`] で `Future` に変換し、spawn 済みタスク内で `handle_upgrade_with_peer_addr` の第 5
/// 引数としてそのまま渡す（設計 3.2 節 (i)）。発火時の切断シーケンス（ハンドシェイク前なら 101 を
/// 送出せず終了、確立後なら Close frame 送信 → `WebSocketConfig::close_grace`（既定 10 秒）上限で
/// 応答待ち）は `handle_upgrade_with_peer_addr`（`crates/plugin-websocket/src/lib.rs`・`session.rs`）が担い、コア側は
/// キャンセル `Future` の生成・受け渡しのみに責務を限定する（手動 race は行わない）。permit は
/// `handle_upgrade_with_peer_addr` の戻りまで保持される（上記「`permit` の契約」）。
///
/// # 接続元アドレスの受け渡し
///
/// `peer_addr` は呼び出し元（`crate::server::handle_connection_with_permit`）が保持する実 peer address
/// （[`crate::extension::GateContext::peer_addr`] と同一由来）。`websocket` feature 有効時は
/// `handle_upgrade_with_peer_addr` へそのまま渡し、確立したセッションの `WsOpenContext::peer_addr` から
/// 観測可能にする。`tokio::io::duplex` 等の非ソケット経路では `None` になるフェイルクローズ契約は
/// `GateContext::peer_addr` と同一。
pub(crate) async fn try_handle_upgrade<S>(
    stream: S,
    head: &RequestHead,
    leftover: Vec<u8>,
    server: &Server,
    permit: &mut Option<OwnedSemaphorePermit>,
    cancel: UpgradeCancel,
    peer_addr: Option<std::net::SocketAddr>,
) -> Option<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    #[cfg(feature = "websocket")]
    {
        if let Some(config) = server
            .websocket_configs()
            .iter()
            .find(|config| fandhe_backend_plugin_websocket::matches(head, config))
        {
            let config = config.clone();
            let head = head.clone();
            // permit の所有権をセッションタスクへ move する（関数 doc「`permit` の契約」）。
            // 呼び出し元には `None` が残り、通常の permit drop 経路は何も解放しない。
            let permit = permit.take();
            #[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
            let (cancel, keepalive) = {
                let mut cancel = cancel;
                let keepalive = cancel.take_keepalive();
                (cancel, keepalive)
            };
            let cancel_fut = cancel.into_future();
            let diagnostics = std::sync::Arc::clone(&server.diagnostics);
            tokio::spawn(async move {
                // 接続寿命の保持物（per-core の active 接続数ガード等）もセッション終了まで保持する。
                #[cfg(all(feature = "unstable-per-core", target_os = "linux"))]
                let _keepalive = keepalive;
                // セッション終了（この future の完了）まで permit を保持し、`max_connections`
                // のカウントから漏れないようにする。
                let _permit = permit;
                // キャンセル時の切断シーケンスは `handle_upgrade_with_peer_addr` 側の責務。エラーは
                // 接続の静かなクローズとして扱い panic に変換しない（関数 doc を参照）。`peer_addr` は
                // accept したソケットの実 peer address（`GateContext::peer_addr` と同一由来）をそのまま運ぶ。
                let result = fandhe_backend_plugin_websocket::handle_upgrade_with_peer_addr(
                    stream, &head, leftover, &config, cancel_fut, peer_addr,
                )
                .await;
                if let Err(fandhe_backend_plugin_websocket::WsError::NonFinalRejection(status)) =
                    result
                {
                    crate::diagnostics::emit(
                        &*diagnostics,
                        crate::diagnostics::DiagnosticEvent::NonFinalResponseStatus { status },
                    );
                }
            });
            return None;
        }
    }

    #[cfg(not(feature = "websocket"))]
    {
        let _ = (head, &leftover, server, &permit, cancel, peer_addr);
    }

    Some(stream)
}

/// `fandhe_backend_plugin_graphql::Response`（プラグイン側の中間表現）を
/// [`fandhe_backend_http::response::Response`] へ変換する。[`from_plugin_response`] と
/// 同一の変換原則（`content_type` は `&'static str` 限定）に従う。
#[cfg(feature = "graphql")]
fn from_graphql_response(response: fandhe_backend_plugin_graphql::Response) -> Response {
    Response::new(response.status, response.body).with_content_type(response.content_type)
}

/// レスポンス後処理型シーム（CORS プラグインで新設、圧縮プラグインが第 2 インスタンス）。
///
/// `handle_connection_with_permit`（`crates/core/src/server.rs`）が `try_intercept` 応答・既定
/// `Handler` 応答のいずれかを確定させた直後、keep-alive 再判定・`serialize` の前に呼ぶ。
/// パスインターセプト型プラグイン応答にも既定 `Handler` 応答にも同一の後処理を適用でき、`Handler`
/// ラッパー方式にはない利点を持つ（`docs/design/plugin-boundary.md` の設計比較）。
///
/// 登録済みプラグインへ**逐次適用**する（CORS → 圧縮の順固定。圧縮は body を確定させる後処理のため
/// 必ず最後、`crates/plugin-compression/src/lib.rs` の crate doc）。`cors` / `compression` が無効、
/// または `Server::cors` / `Server::compression` が未登録なら該当の適用をスキップし、両方スキップ時は
/// `response` を無改変で返す（設定登録型のフォールスルー）。
///
/// # プリフライトとの二重付与防止
///
/// CORS プリフライト（`OPTIONS` + `Origin` + `Access-Control-Request-Method`）は
/// `fandhe_backend_routes::Router::options_fallback`（利用者が
/// `fandhe_backend_plugin_cors::preflight_response` を直接配線）で完結済みのため、
/// `fandhe_backend_plugin_cors::is_preflight` が `true` のリクエストには何もしない。
///
/// # `RequestGate` 拒否応答・パースエラー応答を通さない設計判断
///
/// 本関数は `RequestGate` 拒否応答・パースエラー応答（400 等）の送出経路とは別で、`try_intercept` /
/// `Handler::handle` の結果にのみ適用される。拒否応答は最小情報で返すフェイルクローズ方針を
/// 維持するための意図的な設計（`docs/design/plugin-boundary.md`・`.claude/rules/security.md`）。
///
/// 同期部分（ヘッダ検査・`with_header`・[`fandhe_backend_plugin_compression::plan_compression`] 判定）は
/// 軽量なため接続タスク上で同期のまま行い、重い gzip 圧縮のみ下記のとおりオフロードする。
///
/// # 公開 API 化は不採用
///
/// 本関数を含むレスポンス後処理型シーム一式（`finalize_response` / `finalize_streaming_head`）は外部へ
/// 公開しない。ユーザー向けのレスポンス改変には既存の公開拡張点
/// [`crate::interceptor::Interceptor::map_response`] があり、機能差がほぼ無いため
/// （比較は `docs/design/finalize-seam-public-api.md`）。
///
/// # 巨大応答の spawn_blocking オフロード
///
/// `compression` feature 有効・`Server::compression` 登録済みで、
/// [`fandhe_backend_plugin_compression::plan_compression`] が圧縮確定（`CompressionPlan::Compress`）と
/// 判定した body 長が `config.blocking_threshold()` **以上**のときのみ、gzip 圧縮
/// （[`fandhe_backend_plugin_compression::compress_body`]）を `tokio::task::spawn_blocking` へ切り離す。
/// しきい値未満は接続タスク上で同期実行する（小さい応答ではディスパッチ費用が圧縮費用を上回りやすい。
/// `CompressionConfigBuilder::blocking_threshold` の doc・実測根拠は `docs/design/plugin-boundary.md`
/// 5.10.7 節）。
///
/// オフロード時は body を `Arc<Vec<u8>>` で包みクロージャへ `clone`（参照カウント増のみ）を渡し、
/// 完了後に `Arc::try_unwrap` で `Vec<u8>` を回収する（通常は成功。失敗時のみ `(*arc).clone()` へ
/// フォールバックする）。`spawn_blocking` が `Err`（クロージャ panic・runtime シャットダウン等）を
/// 返した場合は圧縮結果を空扱いにし、[`fandhe_backend_plugin_compression::attach_compressed`] の
/// フェイルセーフ（圧縮結果が空なら無圧縮のまま返す）へ合流させる。`Content-Encoding: gzip` は
/// 圧縮成功を確認した場合のみ付与されるため、gzip を広告して identity body を送る不整合はこの経路でも
/// 構造上起こらない（応答完全性、`.claude/rules/security.md`）。
pub(crate) async fn finalize_response(
    server: &Server,
    head: &RequestHead,
    response: Response,
) -> Response {
    #[allow(unused_mut)]
    let mut response = response;

    #[cfg(feature = "cors")]
    {
        response = apply_cors(server, head, response);
    }

    // 圧縮は最終 body を確定させる後処理のため、他のレスポンス後処理（現状は CORS のみ）より必ず
    // 後に適用する（`crates/plugin-compression/src/lib.rs` の crate doc）。
    #[cfg(feature = "compression")]
    {
        if let Some(config) = server.compression_config() {
            use fandhe_backend_plugin_compression::CompressionPlan;

            match fandhe_backend_plugin_compression::plan_compression(head, config, response) {
                CompressionPlan::Skip(skipped) => response = skipped,
                CompressionPlan::Compress(mut planned) => {
                    // body だけを一時的に取り出す（`Response` の他フィールド
                    // は非公開のため、部分ムーブではなく `mem::take` で
                    // 借用制約を回避する）。
                    let body = std::mem::take(&mut planned.body);
                    let compressed = if body.len() >= config.blocking_threshold() {
                        // 巨大応答: 圧縮本体のみ spawn_blocking へ切り離す
                        // （上記関数 doc「巨大応答の spawn_blocking
                        // オフロード」節を参照）。
                        let body = std::sync::Arc::new(body);
                        let body_for_blocking = std::sync::Arc::clone(&body);
                        let compressed = tokio::task::spawn_blocking(move || {
                            fandhe_backend_plugin_compression::compress_body(&body_for_blocking)
                        })
                        .await
                        .unwrap_or_default();
                        planned.body = std::sync::Arc::try_unwrap(body)
                            .unwrap_or_else(|shared| (*shared).clone());
                        compressed
                    } else {
                        // しきい値未満: 接続タスク上で同期実行。
                        let compressed = fandhe_backend_plugin_compression::compress_body(&body);
                        planned.body = body;
                        compressed
                    };
                    response =
                        fandhe_backend_plugin_compression::attach_compressed(planned, compressed);
                }
            }
        }
    }

    // feature 構成によっては上の cfg ブロックの一部・全部が消え、引数が
    // 未使用になりうる（`try_intercept` と同じ理由。冒頭の doc を参照）。
    // 参照型（`Copy`）の再読み込みは各分岐での使用有無に関わらず安全。
    let _ = (server, head);

    response
}

/// CORS ヘッダ付与ロジック（[`finalize_response`] / [`finalize_streaming_head`] 共通ヘルパ）。
///
/// `server.cors_config()` が `Some`（`Server::cors` 登録済み）かつプリフライトでない場合のみ
/// [`fandhe_backend_plugin_cors::apply_cors_headers`] を適用する。両呼び出し元で判定条件を重複実装
/// すると乖離のリスクがあるため、`cors` feature 有効時にのみコンパイルされる本関数へ集約する
/// （`.claude/rules/security.md` A01/A05「CORS 設定不備」対策、判定ロジックの単一情報源化）。
#[cfg(feature = "cors")]
fn apply_cors(server: &Server, head: &RequestHead, response: Response) -> Response {
    if let Some(config) = server.cors_config()
        && !fandhe_backend_plugin_cors::is_preflight(head)
    {
        fandhe_backend_plugin_cors::apply_cors_headers(head, config, response)
    } else {
        response
    }
}

/// ストリーミング応答（[`crate::server::Handler::handle_streaming`]）のヘッド確定時に適用する
/// レスポンス後処理型シーム（[`finalize_response`] とは別のシーム）。
///
/// `crate::server::write_streaming_response` が `Interceptor::map_response` 適用直後・
/// `head_response.body` クリア前に 1 回だけ呼ぶ（通常応答経路の「`map_response` の後に
/// `finalize_response`」と順序を揃える。`crate::interceptor` モジュール doc の評価順序一覧）。
///
/// # 適用範囲: CORS のみ
///
/// `cors` feature 有効かつ `Server::cors` 登録時のみ [`apply_cors`] を適用する。gzip 圧縮は body 全体を
/// 前提とし、chunked framing をコアが直接書き出すストリーミング設計（bounded mpsc バックプレッシャ・
/// `finish` 省略時は終端チャンクなしで打ち切りクローズという応答完全性契約、`crate::streaming`
/// モジュール doc）と両立しないため接続しない（`map_response` の body 改変を不採用にした判断と同根、
/// `docs/design/plugin-boundary.md` 5.9.7 節）。チャンク単位のストリーミング圧縮は専用エンコーダ
/// （[`fandhe_backend_plugin_compression::StreamingGzipEncoder`]）による別シーム
/// [`prepare_streaming_compression`] が担う（本関数の直後・`serialize_chunked_head` の前に呼ばれる）。
///
/// `cors` feature 無効時・`Server::cors` 未登録時は `response` を無改変で返す薄い関数で、同期・
/// `.await` なしのため [`finalize_response`] と同じコスト特性を持つ。公開 API 化はしない
/// （ユーザー向けのレスポンス改変は [`crate::interceptor::Interceptor::map_response`]。
/// `docs/design/finalize-seam-public-api.md`）。
pub(crate) fn finalize_streaming_head(
    server: &Server,
    head: &RequestHead,
    response: Response,
) -> Response {
    #[allow(unused_mut)]
    let mut response = response;

    #[cfg(feature = "cors")]
    {
        response = apply_cors(server, head, response);
    }

    // feature 無効時は `server`/`head` が未使用になりうる（`finalize_response`
    // と同じ理由）。
    let _ = (server, head);

    response
}

/// [`prepare_streaming_compression`] が返す、ストリーミング応答 body のチャンク単位変換器。
///
/// `compression` feature 無効時、または圧縮が確定しなかった場合は
/// identity（入力をそのまま返す）として振る舞う。`crate::server::
/// write_streaming_response` 本体を cfg-free に保つ既存原則（PoC-3、本
/// モジュール冒頭 doc）を守るため、`#[cfg(feature = "compression")]` は
/// 本型の内部にのみ閉じる。
#[cfg(feature = "compression")]
pub(crate) struct StreamingBodyEncoder {
    gzip: Option<fandhe_backend_plugin_compression::StreamingGzipEncoder>,
}

/// `compression` feature 無効時の [`StreamingBodyEncoder`]。フィールドを
/// 持たず、`transform`/`finish` は入力をそのまま透過する薄い型
/// （pay-for-what-you-use）。
#[cfg(not(feature = "compression"))]
pub(crate) struct StreamingBodyEncoder;

#[cfg(feature = "compression")]
impl StreamingBodyEncoder {
    fn identity() -> Self {
        Self { gzip: None }
    }

    fn gzip(encoder: fandhe_backend_plugin_compression::StreamingGzipEncoder) -> Self {
        Self {
            gzip: Some(encoder),
        }
    }

    /// `data` を変換する。圧縮確定時は [`fandhe_backend_plugin_compression::
    /// StreamingGzipEncoder::encode_chunk`] へ委譲し、未確定時は `data` を
    /// そのまま返す。`None` はエンコーダ失敗を意味し、呼び出し元
    /// （`write_streaming_response`）は書き込みエラーと同様に接続クローズを
    /// 行う契約（`crates/plugin-compression/src/lib.rs` crate doc の
    /// 「エンコーダ失敗時は接続クローズ」節を参照）。
    pub(crate) fn transform(&mut self, data: Vec<u8>) -> Option<Vec<u8>> {
        match self.gzip.as_mut() {
            Some(encoder) => encoder.encode_chunk(&data).ok(),
            None => Some(data),
        }
    }

    /// 残余データ（圧縮確定時は gzip trailer 含む）を取り出しつつエンコーダを
    /// 終端する。未確定時は空バイト列（送出不要の意）を返す。
    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        match self.gzip {
            Some(encoder) => encoder.finish().ok(),
            None => Some(Vec::new()),
        }
    }
}

#[cfg(not(feature = "compression"))]
impl StreamingBodyEncoder {
    fn identity() -> Self {
        Self
    }

    pub(crate) fn transform(&mut self, data: Vec<u8>) -> Option<Vec<u8>> {
        Some(data)
    }

    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        Some(Vec::new())
    }
}

/// ストリーミング応答（[`crate::server::Handler::handle_streaming`]）body のチャンク単位圧縮を
/// 確定させるシーム（[`finalize_streaming_head`] の次段）。
///
/// `crate::server::write_streaming_response` が [`finalize_streaming_head`] 直後・
/// `Response::serialize_chunked_head` 前に 1 回だけ呼ぶ。返す [`StreamingBodyEncoder`] を body 送出
/// ループが `RecvOutcome::Chunk` ごとに適用する。
///
/// `compression` feature 有効かつ `Server::compression` 登録済みの場合のみ
/// [`fandhe_backend_plugin_compression::begin_streaming_compression`] へ委譲し（`compress_streaming`
/// opt-in 判定は同関数内部が担う、`crates/plugin-compression/src/lib.rs` の doc）、それ以外はヘッドを
/// 無改変で返して identity エンコーダを渡す（設定登録型のフォールスルー）。
///
/// # HTTP/1.0 経路には接続しない
///
/// 呼び出し元は HTTP/1.1 chunked 経路でのみ本関数を呼ぶ契約（`begin_streaming_compression` doc の
/// 「呼び出し契約」節）。HTTP/1.0（EOF 終端）応答は identity（無圧縮）のまま送出する。
pub(crate) fn prepare_streaming_compression(
    server: &Server,
    head: &RequestHead,
    response: Response,
) -> (Response, StreamingBodyEncoder) {
    #[cfg(feature = "compression")]
    {
        if let Some(config) = server.compression_config() {
            let (response, encoder) =
                fandhe_backend_plugin_compression::begin_streaming_compression(
                    head, config, response,
                );
            let encoder = match encoder {
                Some(encoder) => StreamingBodyEncoder::gzip(encoder),
                None => StreamingBodyEncoder::identity(),
            };
            return (response, encoder);
        }
    }

    // feature 構成によっては `server`/`head` が未使用になりうる（他の
    // シームと同じ理由。冒頭の doc を参照）。
    let _ = (server, head);

    (response, StreamingBodyEncoder::identity())
}

/// [`GenerationCancel`] / [`UpgradeCancel`] の TOCTOU 回避を直接検証するユニットテスト
/// （`docs/design/ws-cancellation-propagation.md` 3.1 節「消費側の必須実装」）。
///
/// 統合テスト（`crates/core/tests/ws_cancellation.rs`）は最終 shutdown・
/// rebind 経路を実 TCP 接続で検証するが、「発火後に subscribe したレシーバが
/// 即座に解決するか」という TOCTOU 回避の核心は世代構造体を直接操作する
/// ユニットテストの方が決定的に検証できる（タイミング依存の実接続シナリオを
/// 経由しないため）。
#[cfg(all(test, feature = "websocket"))]
mod cancel_tests {
    use super::{GenerationCancel, UpgradeCancel};
    use std::time::Duration;

    /// 発火**後**に生成したハンドルの `into_future()` が即座に解決すること
    /// （設計 3.1 節「委譲確定と発火の競合」いずれの順序でも取りこぼしなく
    /// 検出できる」の直接検証）。単純な `changed()` ベースの実装であれば、
    /// この呼び出し順序では永久に解決しない（設計 3.1 節が明記する失敗
    /// パターン）。
    #[tokio::test]
    async fn fires_before_subscribe_still_resolves_immediately() {
        let generation = GenerationCancel::new();
        generation.fire();

        // 発火後に subscribe した新規ハンドル。
        let cancel = generation.handle();
        let fut = cancel.into_future();

        tokio::time::timeout(Duration::from_secs(1), fut)
            .await
            .expect(
                "fire() 後に subscribe したハンドルの into_future() は\
                 即座に解決するはず（wait_for ベースで TOCTOU を回避）",
            );
    }

    /// 発火**前**に生成したハンドルも、後続の `fire()` で解決すること
    /// （通常の通知経路の非退行確認）。
    #[tokio::test]
    async fn fires_after_subscribe_resolves_on_fire() {
        let generation = GenerationCancel::new();
        let cancel = generation.handle();
        let fut = cancel.into_future();

        generation.fire();

        tokio::time::timeout(Duration::from_secs(1), fut)
            .await
            .expect("fire() 後、既存の subscribe 済みハンドルも解決するはず");
    }

    /// [`UpgradeCancel::disabled`]（世代を持たない直接呼び出し経路向け）の
    /// `into_future()` は永久に解決しないこと（`handle_connection` /
    /// `handle_connection_with_peer_addr` が世代なしで発火しないハンドルを
    /// 渡す契約の直接検証）。
    #[tokio::test]
    async fn disabled_never_resolves() {
        let cancel = UpgradeCancel::disabled();
        let fut = cancel.into_future();

        let result = tokio::time::timeout(Duration::from_millis(200), fut).await;
        assert!(
            result.is_err(),
            "disabled() のハンドルは発火源を持たないため解決しないはず"
        );
    }
}

/// [`SessionDrain`] のユニットテスト。
///
/// 実 `PeerConnection` を close する核心の振る舞い（`WebRtcConfig::
/// begin_terminal_drain`・`activate_slot` のフェイルクローズ判定・
/// `take_active_peers`）は `crates/plugin-webrtc/tests/session_drain.rs` が実
/// ICE/DTLS で直接検証する（`crates/core` に `webrtc-rs` 由来の dev-dep を持ち込ま
/// ない既存方針、`crates/core/tests/plugin_boundary_webrtc.rs` の crate doc を参照）。
/// 本モジュールはコア側の配線契約——`Server::webrtc` 未登録時・`webrtc` feature
/// 無効時の no-op、登録済み時の `fire` が panic しないこと——に責務を限定する。
#[cfg(all(test, feature = "webrtc"))]
mod session_drain_tests {
    use super::{Server, SessionDrain};

    /// `Server::webrtc` 未登録（`webrtc_config()` が `None`）の場合、
    /// `SessionDrain::fire` は `is_final` いずれの値でも panic せず即座に戻る
    /// （`fandhe_backend_plugin_webrtc` への委譲自体が発生しない no-op 経路）。
    #[tokio::test]
    async fn fire_is_noop_when_webrtc_not_registered() {
        let server = Server::new();
        let drain = SessionDrain::new(&server);

        drain.fire(true);
        drain.fire(false);

        // detached タスクへ切り離された処理（登録ありの場合）が万一残っていても
        // 本テストの完了を妨げないことを確認するため、一呼吸置く。
        tokio::task::yield_now().await;
    }

    /// `Server::webrtc` 登録済み・Active な接続が 0 件の状態で `fire` を呼んでも
    /// panic しないこと（`fandhe_backend_plugin_webrtc::{close_active_peers,
    /// drain_for_shutdown}` が空レジストリに対して安全な no-op であることの、
    /// コア側呼び出し経路を通した確認）。
    #[tokio::test]
    async fn fire_does_not_panic_with_empty_registry() {
        let server = Server::new().webrtc(fandhe_backend_plugin_webrtc::WebRtcConfig::new());
        let drain = SessionDrain::new(&server);

        drain.fire(false);
        drain.fire(true);

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

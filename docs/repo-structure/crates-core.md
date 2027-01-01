# Repository Structure: crates/ の core

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── crates/                # cargo workspace
│   ├── core                           # 最小コア（実験 feature `unstable-per-core` の N ワーカ起動は
│   │                                    # `src/per_core.rs`・`src/per_core/worker_count.rs`・`src/per_core/stats.rs`・`src/workers/multi.rs`、
│   │                                    # テストは `tests/per_core_startup.rs`・`tests/per_core_failure.rs`・`tests/per_core_propagation.rs`（#1126）・`tests/per_core_unsupported.rs`・`tests/per_core_acceptance.rs`・`tests/per_core_webrtc_rejection.rs`・`examples/per_core_accept.rs`（#1128）、#1125・#1127。`src/conn_diff.rs`・`src/conn_diff_allow.rs` は
│   │                                    # `cfg(any(test, fuzzing))` の差分ハーネス（分割比較と独立実装との比較）・許可リスト判定、#1124。`src/linger.rs` は
│   │                                    # エラー応答の後と、未読の入力が残る正常応答の後の読み捨て（#1421）、統合テストは `tests/linger_close.rs`、#1392。
│   │                                    # `src/bounded_write.rs` は応答の送信（ストリーミングを含む）の時間の上限と flush、統合テストは `tests/response_write_limit.rs`・`tests/response_flush.rs`、#1396・#1404・#1405）。`webrtc-proxy`（TASK-2.1、#18）・`webrtc`
│   │                                    # （TASK-8.1、#26）・`websocket`（TASK-4.1、#22）・
│   │                                    # `graphql`（TASK-2.4、#21）・`openapi`（TASK-2.1、#256）・
│   │                                    # `cors`（イシュー #305）・`compression`
│   │                                    # （イシュー #321）・`static`（イシュー #318）の
│   │                                    # 8 feature で `dep:` 構文により
│   │                                    # 各プラグインを着脱可能に配線済み（`webrtc-proxy` 優先評価）。
│   │                                    # `openapi` は `Server::openapi()` か
│   │                                    # `Server::openapi_with(doc)` の明示登録（opt-in）時のみ、
│   │                                    # `GET` / `HEAD` の `/openapi.json` と `/openapi.yaml`（#279）に応える。`cors` は
│   │                                    # `Server::cors(config)` 登録時のみ「レスポンス後処理型」
│   │                                    # シーム（`crate::plugin::finalize_response`。ストリーミング応答は `finalize_streaming_head`）経由で実
│   │                                    # リクエストへ CORS ヘッダを付与し、プリフライトは利用者が
│   │                                    # `fandhe_backend_plugin_cors::preflight_response` を
│   │                                    # `Router::options_fallback`（#304）へ直接配線する 2 点構成。
│   │                                    # `compression` は `Server::compression(config)` 登録時のみ
│   │                                    # `finalize_response`（CORS の後、逐次適用。ストリーミング応答は
│   │                                    # `prepare_streaming_compression`、既定は無効）経由で条件充足レスポンスを
│   │                                    # gzip 圧縮する（`fandhe-backend-plugin-compression`、
│   │                                    # 外部依存は `flate2` のみ）。
│   │                                    # `BoundServer::run_until(shutdown)` で graceful shutdown
│   │                                    # （accept 停止 → in-flight 完了待ち → grace 超過時強制
│   │                                    # クローズ）に対応（既存 `run()` は `run_until` への薄い
│   │                                    # 委譲として後方互換を維持、`Server::shutdown_grace_period`
│   │                                    # で待機上限を設定可能、イシュー #313。
│   │                                    # `docs/design/graceful-shutdown.md` 参照）。
│   │                                    # `Handler::handle_streaming`（opt-in 既定メソッド）+
│   │                                    # `streaming::{StreamingResponse, BodyWriter}` で
│   │                                    # レスポンス側 chunked ストリーミング送信を提供（bounded
│   │                                    # mpsc によるバックプレッシャ・`finish` 省略時は終端
│   │                                    # チャンクなしで打ち切りクローズ、既存 `Handler::handle`
│   │                                    # 実装は無変更で後方互換維持、イシュー #319）。
│   │                                    # `static` / `compression` feature 有効時は設定型
│   │                                    # `StaticFilesConfig` / `CompressionConfig` を
│   │                                    # `plugin_static` / `plugin_compression` モジュールとして
│   │                                    # 再エクスポートし、プラグインクレートへの直接依存を
│   │                                    # 追加せずに構築可能にする（イシュー #421）。イシュー #435 で
│   │                                    # 本パターンを残り全設定登録型 feature（`websocket` /
│   │                                    # `graphql` / `cors` / `tracing` / `openapi` / `webrtc` /
│   │                                    # `webrtc-proxy`）へ水平展開し、対応する `plugin_*`
│   │                                    # モジュール経由でも各設定型を構築可能にした。
│   │                                    # `Interceptor`（`interceptor` モジュール、イシュー #420）で
│   │                                    # 3 拡張点で表現できないリダイレクト・レスポンス改変を
│   │                                    # ユーザー向けに提供。`intercept`（ルーティング・プラグイン
│   │                                    # 評価前、`RequestGate`/`UpgradeHandler` より後・
│   │                                    # `plugin::try_intercept` より前）と `map_response`
│   │                                    # （最終応答確定後・`finalize_response` より前）の 2 フック、
│   │                                    # `Server::interceptor` で複数登録可（登録順評価）。feature
│   │                                    # ゲート不要（外部依存ゼロ、pay-for-what-you-use）。
│   │                                    # `RequestGate::check` の拒否応答 `GateOutcome::Reject` は
│   │                                    # イシュー #424 で `status`/`body` の個別フィールドから
│   │                                    # 検証済み `Response`（`crates/http`）をそのまま運ぶ形へ
│   │                                    # 変更し、レート制限の `429 + Retry-After` 等ヘッダ付き
│   │                                    # 拒否応答をゲート実装から返せるようにした（`GateOutcome::
│   │                                    # reject(status, body)` ヘルパでヘッダなしの従来相当の
│   │                                    # 構築も可能。ヘッダ検証は `Response::with_header` の
│   │                                    # 既存フェイルクローズ機構に委ねる）。`map_response` は
│   │                                    # イシュー #434 で `Handler::handle_streaming`
│   │                                    # によるストリーミング応答のヘッド（ステータス・
│   │                                    # `Content-Type`・追加ヘッダ）にも適用対象を拡張した
│   │                                    # （`write_streaming_response` がヘッド確定時に 1 回・
│   │                                    # 登録順で適用。body は chunked framing がコアの直接
│   │                                    # 書き出しループを経由するため反映されず破棄する契約。
│   │                                    # `finalize_response`（CORS → 圧縮を逐次適用する
│   │                                    # 通常応答経路専用シーム）自体は引き続き未適用。
│   │                                    # イシュー #451 でストリーミング応答用の関数
│   │                                    # `finalize_streaming_head` を新設し、`map_response`
│   │                                    # 適用直後のヘッドへ CORS ヘッダ付与を適用する
│   │                                    # ようにした。イシュー #461 で関数
│   │                                    # `prepare_streaming_compression` を追加し、body
│   │                                    # 全体を保持しない専用エンコーダ
│   │                                    # （`StreamingGzipEncoder`）経由でチャンク単位の
│   │                                    # ストリーミング gzip 圧縮を接続した
│   │                                    # （`CompressionConfigBuilder::compress_streaming`
│   │                                    # opt-in・既定 OFF、HTTP/1.1 chunked 経路限定、
│   │                                    # `docs/design/interceptor-extension-point.md`・
│   │                                    # `docs/design/plugin-boundary.md` 5.9.7 節・
│   │                                    # 5.10.6 節参照）。イシュー #468 で `finalize_response`
│   │                                    # を `async fn` へ変更し、body 長がしきい値
│   │                                    # （`CompressionConfigBuilder::blocking_threshold`、
│   │                                    # 既定 64 KiB）以上の gzip 圧縮を
│   │                                    # `tokio::task::spawn_blocking` へ切り離すように
│   │                                    # した（巨大応答の圧縮による tokio ワーカ
│   │                                    # スレッド長時間占有の緩和、しきい値未満は
│   │                                    # 従来どおりインライン実行。実測根拠は
│   │                                    # `benches/reports/
│   │                                    # issue468-compression-blocking.md`・
│   │                                    # `docs/design/plugin-boundary.md` 5.10.7 節）。
│   │                                    # イシュー #486 で `RequestGate::check` へ
│   │                                    # `ctx: &GateContext` 引数を追加し、accept した
│   │                                    # ソケットの実 peer address（`GateContext::
│   │                                    # peer_addr`）を gate 実装から参照可能にした
│   │                                    # （BREAKING CHANGE、`CHANGELOG.md` 移行手順・
│   │                                    # `docs/design/gate-peer-addr.md` 参照）。
│   │                                    # `tokio::io::duplex` 等の非ソケット経路では
│   │                                    # `None` になるフェイルクローズ契約。実 peer
│   │                                    # address を注入したい呼び出し元向けに新設の
│   │                                    # 公開 API `handle_connection_with_peer_addr`
│   │                                    # も追加した。イシュー #485 で
│   │                                    # `BoundServer::rebind_handle` /
│   │                                    # `RebindHandle::rebind` を追加し、稼働中の
│   │                                    # accept ループを止めずに listening アドレスを
│   │                                    # 差し替え可能にした（`rebind()` は呼び出し側で
│   │                                    # 新規 `TcpListener` を bind してから差し替えを
│   │                                    # 依頼する構造のため bind 失敗時は旧 listener・
│   │                                    # in-flight に無影響、fail-closed）。差し替え
│   │                                    # 直前までの「旧世代」接続は
│   │                                    # `Server::shutdown_grace_period` を上限に
│   │                                    # `run_until` 自体をブロックせず背景 drain し、
│   │                                    # 超過分は強制クローズする（既存の graceful
│   │                                    # shutdown・拡張点の評価順序は不変、
│   │                                    # `docs/design/rebind.md` 参照）。WS 委譲タスクの
│   │                                    # 世代キャンセル機構（`GenerationCancel`/
│   │                                    # `UpgradeCancel`、`websocket` feature ゲート、
│   │                                    # イシュー #489〜#497）に続き、イシュー #498 で
│   │                                    # `SessionDrain`（`webrtc` feature ゲート、独立
│   │                                    # シーム）を新設し、`Server::webrtc` 登録済みの
│   │                                    # `PeerConnection`（`plugin-webrtc` の
│   │                                    # `WebRtcConfig::registry`）へも最終 graceful
│   │                                    # shutdown・rebind 世代 drain 両経路から有界な
│   │                                    # 明示 close を伝播するようにした（WS 以外の
│   │                                    # 長時間委譲プラグインへの水平展開第 1 弾、
│   │                                    # `docs/design/ws-cancellation-propagation.md`
│   │                                    # 10 節参照）。`RebindHandle::rebind` の doc に
│   │                                    # 「`Server::webrtc` 登録済みの場合、rebind と
│   │                                    # 無関係な進行中の WebRTC 通話もレジストリ全件が
│   │                                    # 強制切断される」という副作用を明記した
│   │                                    # （レビュー対応。実接続を確立し
│   │                                    # `BoundServer::rebind_handle().rebind()` 経由で
│   │                                    # force-close されることを end-to-end で検証する
│   │                                    # `crates/plugin-webrtc/tests/rebind_force_close.rs`
│   │                                    # を一時追加したが、`fandhe-backend-core`
│   │                                    # （`webrtc` feature）への dev-dependency
│   │                                    # 追加が package レベルの循環を生み、`cargo
│   │                                    # metadata` ベースの pay-for-what-you-use
│   │                                    # 検証（`cargo geiger`）を偽陽性で FAIL させる
│   │                                    # ことが判明したため削除した（実ビルドの依存
│   │                                    # グラフ自体は汚染されない。standalone crate
│   │                                    # 化による再設計は別途 Issue で追跡）。同
│   │                                    # クレートの `WebRtcConfig::activate_slot` は
│   │                                    # `terminal_draining` の判定を `registry` の
│   │                                    # `Mutex` ロック外で読んでいたため、終端 drain
│   │                                    # （`drain_for_shutdown`）と並行するシグナリング
│   │                                    # 完了が drain 後に `Active` 化してしまう TOCTOU
│   │                                    # が起こりえた。判定を `Active` 遷移と同一ロック
│   │                                    # 区間へ統合し修正した（この回帰テストは
│   │                                    # `crates/plugin-webrtc/src/config.rs` の
│   │                                    # `activate_slot_rejects_pc_even_after_
│   │                                    # take_active_peers_already_ran` として
│   │                                    # 引き続き実 `PeerConnection` で検証する）。
│   │                                    # イシュー #518 で、drain（最終 graceful
│   │                                    # shutdown・rebind 旧世代 drain の両経路）
│   │                                    # 開始時点で idle（リクエスト待ち）状態にある
│   │                                    # keep-alive 接続の扱いを `BoundServer::
│   │                                    # run_until` の doc へ公開契約として明記した
│   │                                    # （#313 実装当初から一貫していた既存挙動の
│   │                                    # 明文化であり挙動変更なし。即座には閉じない・
│   │                                    # grace 期限内に完了する範囲で後続リクエストを
│   │                                    # 受理・完走し `Connection: close` を伴う
│   │                                    # （grace 超過時は強制クローズが優先し処理
│   │                                    # 途中でも abort されうる）・Upgrade は 503
│   │                                    # 拒否・grace + ε 以内に必ず閉じる、の 4 点。
│   │                                    # `docs/design/graceful-shutdown.md` 7.2 節・
│   │                                    # `docs/design/rebind.md` 5.6 節参照）。イシュー
│   │                                    # #728 で、WebSocket の Upgrade 委譲経路
│   │                                    # （`plugin::try_handle_upgrade`）へ accept した
│   │                                    # ソケットの実 peer address（`GateContext::
│   │                                    # peer_addr` と同一由来、イシュー #486）を渡す
│   │                                    # ようにした（新関数 `fandhe_backend_plugin_
│   │                                    # websocket::handle_upgrade_with_peer_addr` へ
│   │                                    # 委譲。
│   │                                    # `docs/design/ws-connection-context-and-close.md`
│   │                                    # 15 節参照）。イシュー #720 で、accept 失敗・
│   │                                    # TCP_NODELAY 設定失敗・graceful shutdown /
│   │                                    # rebind の grace 超過強制クローズの 4 箇所に
│   │                                    # あった `eprintln!` 直書きを、利用側で差し替え
│   │                                    # 可能な診断シンクへ移行した（新規モジュール
│   │                                    # `diagnostics`。trait `Diagnostics`・イベント型
│   │                                    # `DiagnosticEvent`（`#[non_exhaustive]`）・既定
│   │                                    # シンク `StderrDiagnostics` を追加し、
│   │                                    # `Server::diagnostics(sink)` で登録する。未登録時
│   │                                    # （既定）は `StderrDiagnostics` が現行の
│   │                                    # `eprintln!` 出力と文言・接頭辞・出力先が完全
│   │                                    # 互換。新規外部依存の追加なし、feature ゲート
│   │                                    # 不要（`Interceptor` と同じ「外部依存ゼロの純
│   │                                    # コア機能」の位置づけ）。grace 超過 2 箇所は
│   │                                    # 強制クローズの完了後に通知する順序へ変更した
│   │                                    # （利用側シンクの異常・遅延がフェイルクローズを
│   │                                    # 妨げないため）。設計は
│   │                                    # `docs/design/diagnostics-sink.md` 参照）。イシュー #721 で `Middleware` に
│   │                                    # `on_response_with_status`（送出ステータス付き
│   │                                    # 観測フック）を追加した。既定実装が既存
│   │                                    # `on_response`（同じく既定 no-op を新設）へ
│   │                                    # 委譲するため、`on_response` だけを実装した
│   │                                    # 既存コードは無変更で動作する（コアは新フックの
│   │                                    # みを呼び出す非破壊追加）。イシュー #924 で
│   │                                    # `RequestGate::check` に第 3 引数
│   │                                    # `extensions: &mut RequestExtensions` を追加した
│   │                                    # （**BREAKING**）。ゲートが得た検証結果を同じリクエストの
│   │                                    # ハンドラへ渡す経路で、コアは全ゲート `Allow` 時のみ器を
│   │                                    # `RequestHead` へ移す（移行手順は `CHANGELOG.md`、
│   │                                    # 設計は `docs/design/gate-request-extensions.md`）。イシュー #1544 で
│   │                                    # `AsyncRequestCheck`（`src/request_check.rs`、統合テストは
│   │                                    # `tests/async_request_check.rs`、
│   │                                    # `Server::async_check`）を追加した。全ゲートの許可後・
│   │                                    # Upgrade 判定の前に、I/O を `await` して要求を通すか決める
│   │                                    # （設計は `docs/design/async-request-check.md`）。時間切れと
│   │                                    # panic は `Diagnostics` へ報告する（イシュー #1564）。
```

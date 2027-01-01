# Repository Structure: crates/ の http・routes・webrtc・graphql・openapi

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
│   ├── http / routes                  # HTTP プリミティブ・ルーティング（`Router::route_param` で
│   │                                    # `{name}` パスパラメータ対応、TASK-176、#176。末尾
│   │                                    # ワイルドカードセグメント `{*name}` にも対応し、`/` を含む
│   │                                    # 残りパス全体を 1 個以上のセグメント条件で束縛（中間配置は
│   │                                    # 登録時エラー、静的ファイル配信プラグイン等の前提整備、
│   │                                    # イシュー #317）。chunked
│   │                                    # Transfer-Encoding 対応（sans-IO `ChunkedDecoder`、
│   │                                    # DoS 上限・fuzz target 追加、イシュー #181）。`RequestHead::path`
│   │                                    # / `query` でクエリ文字列を分離し `Router::dispatch` の
│   │                                    # パス照合をクエリ付きリクエストに対応させる（/search 前提整備、
│   │                                    # イシュー #258）。`query::parse_query` でクエリ文字列
│   │                                    # key-value 分解を sans-IO 純関数として提供（ゼロコピー・
│   │                                    # DoS 上限内蔵・非デコード、イシュー #306）。
│   │                                    # `form::parse_form` で `application/x-www-form-urlencoded`
│   │                                    # ボディパーサを提供（`query`/`percent` を合成し `+` → 空白
│   │                                    # 変換等のフォーム固有デコード仕様・DoS 上限・Content-Type
│   │                                    # 検証ヘルパを内蔵、イシュー #308）。`form::
│   │                                    # parse_form_with_limit` + `FormLimits` で上限を呼び出し側が
│   │                                    # 指定でき（既定 8 KiB・256 組は不変）、`FormError` は
│   │                                    # `IntoResponse` で 413（上限超過）/ 400（不正入力）の固定
│   │                                    # メッセージ応答になる（イシュー #831）。
│   │                                    # `Router::options_fallback` で OPTIONS
│   │                                    # プリフライトを opt-in フックへ委譲可能にし、明示登録された
│   │                                    # OPTIONS ルートを常に優先しつつ未登録なら従来どおり
│   │                                    # 405 + `Allow` を維持（CORS プラグイン前提整備、イシュー #304）。
│   │                                    # `preflight` が CORS プリフライト判定の単一の定義と、認証ゲートが
│   │                                    # 免除した要求の印 `CorsPreflight` を提供。
│   │                                    # `Response::with_set_cookie` + 構築時検証済み専用型
│   │                                    # `cookie::SetCookie` で `Set-Cookie` ヘッダを安全に構築
│   │                                    # （RFC 6265 cookie-name/cookie-value/path-value 検証、
│   │                                    # `HttpOnly`/`Secure`/`SameSite`/`Path`/`Max-Age` 属性対応、
│   │                                    # 認証・セッション実装前提整備、イシュー #303）。
│   │                                    # `cookie::parse_cookie_header` で RFC 6265 準拠の
│   │                                    # Cookie ヘッダ読み取りパーサを提供（cookie-pair 構文検証・
│   │                                    # DoS 上限内蔵・非デコード。`RequestHead::cookies` が複数
│   │                                    # `Cookie` ヘッダの結合・累積上限適用を担う、イシュー #309）。
│   │                                    # `error::IntoResponse` / `error::error_response` で
│   │                                    # エラーレスポンス共通化ヘルパを提供（serde 非依存、
│   │                                    # JSON エラーボディ標準形 `{"error":"..."}` を手実装
│   │                                    # エスケープで直列化、`message` は `&'static str` 限定で
│   │                                    # スタックトレース・内部情報の流出経路を型レベルで排除、
│   │                                    # イシュー #310）。`Router::fallback` /
│   │                                    # `Router::fallback_with` で静的・パラメータいずれのルートにも
│   │                                    # 一致しなかったリクエストの共通処理（カスタム 404・SPA の
│   │                                    # index.html 返却等）を登録可能にし、`FallbackPolicy` で
│   │                                    # 405（メソッド不一致）も委譲するかを個別選択（既定は 404
│   │                                    # のみ委譲する安全側、イシュー #316）。`Router::route_async` /
│   │                                    # `route_param_async` で async ハンドラを登録可能にし、
│   │                                    # 既定ハンドラ契約（`crates/core` の `Handler::handle`）を
│   │                                    # `fandhe_backend_routes::HandlerFuture`（boxed future）
│   │                                    # 返却へ移行（`Router::route`/`route_param` の同期登録 API は
│   │                                    # 内部アダプタで非破壊のまま維持。3 拡張点
│   │                                    # （`Middleware`/`UpgradeHandler`/`RequestGate`）は意図的に
│   │                                    # 同期のまま据え置き、`sqlx` 等の非同期 I/O をハンドラ本体で
│   │                                    # 直接 await 可能にする、イシュー #315、
│   │                                    # `docs/design/async-handler.md`）。
│   │                                    # `Response::serialize_chunked_head` /
│   │                                    # `serialize_streaming_head_http10` +
│   │                                    # `chunked::{encode_chunk, encode_terminator}`（sans-IO
│   │                                    # エンコーダ）でレスポンス側 chunked ストリーミング送信を
│   │                                    # 提供（`crates/core` の `Handler::handle_streaming` opt-in
│   │                                    # 拡張点から使用、既存の Content-Length 応答は無変更で
│   │                                    # 後方互換維持、イシュー #319）。
│   │                                    # `Response::serialize_into` +
│   │                                    # `buffer::SendBuffer`（`crates/core` の非公開実装。
│   │                                    # `Vec<u8>` を包む内部専用型で公開 API 面には出さない、
│   │                                    # イシュー #595 P1 対応）で通常応答経路の
│   │                                    # レスポンス直列化バッファを接続単位で再利用
│   │                                    # できるようにした（イシュー #584。`RecvBuffer`
│   │                                    # と対になる送信側、64 KiB 縮小上限を共用）。
│   │                                    # 整数（status / Content-Length）は
│   │                                    # `to_string()` の alloc を避ける非公開ヘルパ
│   │                                    # `write_decimal` で手書き直列化する（itoa 等の
│   │                                    # 依存追加なし）。既存 `Response::serialize` は
│   │                                    # `serialize_into` への薄い委譲として後方互換を
│   │                                    # 維持。`crates/core` の接続ループ
│   │                                    # （`handle_connection_with_permit`）が
│   │                                    # 通常応答・gate 拒否応答の直列化とストリーミング応答の枠付けに `SendBuffer`
│   │                                    # を使う（エラー/503/501 等の直後に接続を
│   │                                    # 閉じる一発応答経路は対象外のまま）。`Router` の
│   │                                    # 静的ルート lookup を借用キー化 + FxHash 化した
│   │                                    # （イシュー #583。`routes` フィールドを
│   │                                    # `HashMap<(String, String), _>` から
│   │                                    # `FxHashMap<Box<str>, FxHashMap<Box<str>, _>>`
│   │                                    # （外側 path・内側 method のネスト map、ハッシャは
│   │                                    # `rustc-hash`）へ変更し、`dispatch` の静的ルート
│   │                                    # 照合をリクエストごとの `String` 確保ゼロの `&str`
│   │                                    # 借用 2 段照合にした。405 応答の `Allow` 集約も
│   │                                    # 全キー線形走査から対象パスの inner map 参照へ縮小。
│   │                                    # 外部依存は `rustc-hash`（推移依存ゼロ・unsafe
│   │                                    # ゼロ）のみ追加。FxHash は衝突攻撃耐性を持たないが
│   │                                    # 本 map のキーは起動時登録の固定集合でリクエストは
│   │                                    # 照合側にしか現れないため HashDoS は成立しない）。
│   │                                    # `find_subslice`（リクエストヘッド終端 `\r\n\r\n`・
│   │                                    # ヘッダ行区切り `\r\n` 探索）を `memchr::memmem::find`
│   │                                    # ベースへ変更した（イシュー #586。SIMD 最適化された
│   │                                    # 探索へ委譲、シグネチャ・空 needle 時 `None` の契約は
│   │                                    # 不変。`memchr` は既に workspace 依存ツリーに存在した
│   │                                    # v2.8.3 へ統一解決され新規バージョンの流入なし、
│   │                                    # `docs/dep-impact/records-2026-08_09.md` 参照）。`RequestHead`
│   │                                    # の内部表現をヘッド部 1 個の所有バッファ
│   │                                    # （`Box<str>`）+ method / target / 各ヘッダ名・値を
│   │                                    # `Range<usize>` として保持する方式へ変更した（イシュー
│   │                                    # #591、性能改善ツリー #579 Phase 3。設計は
│   │                                    # `docs/design/zero-copy-request-head.md`）。1 リクエスト
│   │                                    # あたりの追加ヒープアロケーションがヘッダ本数 N に
│   │                                    # 依存しない定数個（`buf` 1 + `headers` 1）になったことを
│   │                                    # `crates/http/tests/alloc_count.rs`（`GlobalAlloc`
│   │                                    # を実装する計測専用 dev-dependency `stats_alloc`
│   │                                    # 経由で N=1/N=30 の alloc 回数を比べる常設テスト。
│   │                                    # libtest のスレッドの確保が混ざらないよう、
│   │                                    # `harness = false` で `main` から直接測る
│   │                                    # （`tests/common/mod.rs`）。
│   │                                    # `unsafe` は crate 内部に閉じ本クレートには
│   │                                    # 導入しない、PR #602 レビュー指摘 P0 対応。理由記載は
│   │                                    # `docs/design/zero-copy-request-head.md` 11 節）で
│   │                                    # 固定した。`method` / `target` は非公開
│   │                                    # フィールド化し、`RequestHead::method()` /
│   │                                    # `RequestHead::target()`（`&str` 返却）のアクセサ
│   │                                    # 経由でのみ取得させる（**BREAKING CHANGE**、旧
│   │                                    # `pub method: String` / `pub target: String` は廃止、
│   │                                    # 移行手順は `CHANGELOG.md` 参照）。`Router::merge`
│   │                                    # で複数クレートが公開する `Router` を 1 つに合成
│   │                                    # できるようにし、重複するルート登録・両方への
│   │                                    # fallback/options_fallback 登録は `RouterMergeError`
│   │                                    # でフェイルクローズに検出する（イシュー #722）。
│   │                                    # イシュー #1221 でヘッド部の UTF-8 検証を先頭 1 回へ集約し `is_tchar` を表引き化、
│   │                                    # `crates/http` へ `#![forbid(unsafe_code)]` を追加（差分テスト・corpus 再生で等価性を固定）。
│   │                                    # イシュー #829 で `Response::with_vary`（全 Vary 行と `*` を
│   │                                    # 考慮し重複なく足す）/ `with_no_store`（何度呼んでも 1 つ）を
│   │                                    # 加法的に追加。plugin 側の移行は #830。
│   │                                    # `SetCookie` は `__Host-`/`__Secure-` 接頭辞を構築時
│   │                                    # 検証する（イシュー #810。`new` は接頭辞付き名を拒否、
│   │                                    # `host_prefixed`/`secure_prefixed` が `Secure`・`Path=/`
│   │                                    # を自動付与、`CookieError` は `#[non_exhaustive]` 化の
│   │                                    # BREAKING CHANGE、`CHANGELOG.md` 参照）。イシュー #827 で
│   │                                    # `SetCookie::session`/`session_removal`（`HttpOnly`・`Secure`・
│   │                                    # `SameSite=Lax`・`Path=/` の既定値と同属性の削除用、`SessionSameSite`
│   │                                    # は `None` を型で排除）を加法的に追加。イシュー #828 で
│   │                                    # `location::SameOriginLocation`（`/` 始まりのみ受理・`//`・`\`・制御文字を
│   │                                    # 拒否・非デコード）と `Response::see_other`（303）、fuzz target
│   │                                    # `same_origin_location` を加法的に追加
│   │                                    # イシュー #924 で `extensions::RequestExtensions` と
│   │                                    # `RequestHead::extensions()` / `extensions_mut()` を加法的に追加
│   │                                    # （ゲートが入れたリクエスト単位の値の器。パーサは常に空で構築、
│   │                                    # `Debug` は件数のみ、`PartialEq` の比較対象外）
│   │   └── fuzz/                      # cargo-fuzz 専用クレート（root workspace から exclude、TASK-15.3-1、#87）。
│   │                                    # `connection_diff_*` は接続レベルの差分 fuzz（core・hyper・httparse に依存、#1124）。
│   │                                    # 比較対象の版を固定するため `Cargo.lock` をコミットする（#1559）。
│   │                                    # lock は `deny.toml` と合わせて CI の dep-audit ジョブが監査する（#1565）
│   ├── plugin-webrtc-proxy            # WebRTC シグナリングプロキシプラグイン（別プロセス切り出し型、
│   │                                    # TASK-8.2-2、#74。`crates/core` の `webrtc-proxy` feature 経由で配線、TASK-2.1、#18）
│   ├── plugin-webrtc                  # in-process WebRTC プラグイン（`webrtc-rs` 0.21 系を直接依存、TASK-8.1、#26。
│   │                                    # `crates/core` の `webrtc` feature 経由で配線。攻撃表面が大きいため
│   │                                    # `plugin-webrtc-proxy` が MVP 推奨、クレート境界で完全分離）。
│   │                                    # イシュー #870 で webrtc 0.17 → 0.21 へ移行し RUSTSEC-2026-0387 を解消した
│   │                                    # （`webrtc` の型は公開 API に出さず `handler.rs` の `SignalingHandler` に閉じ込める。
│   │                                    # UDP バインドアドレスが必須化され `WebRtcConfig::with_udp_bind_addrs`
│   │                                    # を追加、既定は `0.0.0.0:0`（IPv4 のみ）で空リストは `POST /rtc/offer` が 500 で拒否。
│   │                                    # 0.21 は `close()` せず drop するとドライバが残るため、枠の除去と `close()` は必ず対。
│   │                                    # 方針は `docs/design/webrtc-rs-version-strategy.md` 3.1 節）。
│   │                                    # イシュー #874 で `WebRtcConfig::with_data_channel_send_buffer_limit`
│   │                                    # （1 チャネルあたりの送信バッファ上限、既定 1 MiB、`0` は無制限）を追加し、
│   │                                    # `PeerConnection` 生成時に webrtc へ配線した（上限到達時は `send` が待つバックプレッシャ）。
│   │                                    # イシュー #877 で `WebRtcConfig::with_max_data_channels_per_connection`
│   │                                    # （1 接続あたりの同時データチャネル数、既定 16、`0` は無制限）を追加した。超過分は
│   │                                    # `on_data_channel` で即 close し接続は維持（webrtc 0.21 に設定 API がないため自前計数）。
│   │                                    # イシュー #888 で webrtc 0.21.1 にもストリーム数の設定 API がないことを確認し自前計数を維持
│   │                                    # （API 公開時の併用方針は `docs/design/webrtc-rs-version-strategy.md` 3.2 節）。
│   │                                    # イシュー #889 で webrtc 0.21.1 にも SCTP の RTO の設定 API がない（rtc-sctp の const 固定）ことを確認して不採用
│   │                                    # （再検討条件は `docs/design/webrtc-rs-version-strategy.md` 3.3 節）。
│   │                                    # `close_active_peers` / `drain_for_shutdown`（`drain` モジュール）で
│   │                                    # `WebRtcConfig::registry` 上のアクティブな `PeerConnection` を
│   │                                    # 1 接続あたり有界タイムアウトで明示的に close する API を追加した
│   │                                    # （イシュー #498。WS 委譲タスクの世代キャンセル機構（#489〜#497）を
│   │                                    # WS 以外の長時間委譲プラグインへ水平展開する第 1 弾。`crates/core` 側は
│   │                                    # `SessionDrain`（`webrtc` feature ゲート、独立シーム）が最終 graceful
│   │                                    # shutdown・rebind 世代 drain の両経路から発火する。`drain_for_shutdown`
│   │                                    # のみ `WebRtcConfig::begin_terminal_drain` で以降の新規登録を拒否する
│   │                                    # フェイルクローズ判定を伴う。設計・棲み分けは
│   │                                    # `docs/design/ws-cancellation-propagation.md` 10 節を参照）
│   │   └── tests-e2e/                  # `RebindHandle::rebind` 経由の実接続 force-close e2e
│   │                                    # テスト専用 standalone crate（root workspace から
│   │                                    # exclude、`crates/http/fuzz` と同パターン、イシュー
│   │                                    # #507）。core（`webrtc` feature）と本クレートを
│   │                                    # 同時参照するテストを通常 dev-dependencies に置くと
│   │                                    # package レベルの循環で `cargo metadata`（`cargo
│   │                                    # geiger` 等）ベースの pay-for-what-you-use 検証を
│   │                                    # 偽陽性 FAIL させる（PR #506）ため独立 workspace 化
│   │                                    # した。実行は `scripts/webrtc-e2e.sh`（CI は
│   │                                    # `webrtc-e2e` ジョブ）
│   ├── plugin-graphql                 # GraphQL プラグイン（パスインターセプト型、TASK-2.4、#21 で境界確立。
│   │                                    # REQ-2 の「2 種のプラグイン着脱」受け入れ基準は当初 webrtc-proxy と
│   │                                    # 共に実証（#21。実 WebSocket が並行実装中だったための代替ペア）、
│   │                                    # 現在は仕様が名指しする websocket と共に実ペアで再実証済み
│   │                                    # （イシュー #261、`docs/acceptance/req2-plugin-mechanism.md`）。
│   │                                    # TASK-5.1、#38 で async-graphql による実クエリ実行へ実装。
│   │                                    # `Server::graphql` にスキーマ登録した場合のみ `POST /graphql` を
│   │                                    # 処理し、未登録時は feature 有効でもフォールスルー。
│   │                                    # `GraphQlConfig::with_request_data` でゲートの検証結果を resolver へ渡す）
│   ├── plugin-openapi                 # OpenAPI ドキュメント生成プラグイン（ApiDoc + utoipa::path 定義、TASK-3.1、#30。
│   │                                   # gen-openapi CLI・openapi.json 静的埋め込み、TASK-3.2、#31。
│   │                                   # `crates/core` の `openapi` feature 経由で配線、TASK-2.1、#256。
│   │                                   # `Server::openapi()` 登録時のみ `GET` / `HEAD` の `/openapi.json` を配信。
│   │                                   # `/openapi.yaml` も同一 opt-in・同一スキーマ源
│   │                                   # （ApiDoc）で配信（#279。YAML 変換依存は開発用
│   │                                   # `gen-cli` feature に閉じ、サーバ経路には現れない）。
│   │                                   # `OpenApiDoc::from_json`（構築時 JSON 検証済み）+
│   │                                   # `Server::openapi_with(doc)` で利用者アプリ独自の
│   │                                   # OpenAPI スキーマも同じ `/openapi.json` /
│   │                                   # `/openapi.yaml` で配信可能（YAML は `with_yaml` で渡したときだけ。`Server::openapi()`
│   │                                   # とは後勝ちで排他、イシュー #320）
```

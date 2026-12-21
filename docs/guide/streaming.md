# レスポンスストリーミングガイド

fandhe-backend は、レスポンス body を一括ではなく逐次送信する chunked
ストリーミング送信を opt-in で提供する。SSE
（`text/event-stream`）・大きなファイルの逐次生成・進捗つき長時間処理の応答などに
使う。入口は既定ハンドラ trait の opt-in 既定メソッド
`Handler::handle_streaming`（`crates/core/src/server.rs`）と、
`fandhe_backend_core::streaming` モジュールの `StreamingResponse` / `BodyWriter`
（`crates/core/src/streaming.rs`）である。

既存の `Handler::handle` のみを実装した型は本機能を一切意識せずに動作し続ける
（`handle_streaming` の既定実装は常に `None` を返し、従来どおり `Content-Length`
一括応答になる。後方互換）。

## 基本形: `Router::route_streaming` + producer タスク

`Router` には、自作の `Handler` で包まずにストリーミングのルートを登録できる。
`fandhe_backend_core::RouterStreamingExt` の `route_streaming`（静的パス）と
`route_param_streaming`（`{name}`・末尾 `{*name}`）を使う。ハンドラは同期で `StreamingResponse` を返し、
非同期の処理は `tokio::spawn` した producer タスクが担う。

```rust,no_run
use fandhe_backend_core::{RouterStreamingExt, StreamingResponse};
use fandhe_backend_routes::Router;

let router = Router::new()
    .route_streaming("GET", "/events", |_head, _body| {
        let (response, writer) = StreamingResponse::channel(200, Some("text/event-stream"), 4);
        tokio::spawn(async move {
            writer.send(b"data: hello\n\n".to_vec()).await.ok();
            writer.finish().await.ok();
        });
        response
    })
    .route_param_streaming("GET", "/logs/{id}", |_head, params, _body| {
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
        let id = params.get("id").unwrap_or("").to_owned();
        tokio::spawn(async move {
            writer.send(id.into_bytes()).await.ok();
            writer.finish().await.ok();
        });
        response
    })
    .unwrap();
```

ルートの規則は通常のルートと同じ。静的 → パラメータ（登録順）の優先順位、`HEAD` の `GET` への委譲
（ヘッダだけを送る）、405 の `Allow`（ストリーミングルートの method も入る）、`options_fallback`、
`merge` の重複検出、同じ (method, path) の再登録の後勝ちは、種類（通常・ストリーミング）をまたいで働く。
`fallback` はストリーミングにできない。ストリーミングを使わない `Router` の性能は変わらない。

`Router` を包む独自のハンドラは、`handle` だけでなく `handle_streaming` も内側の `Router` へ委譲する。
委譲しないと、ストリーミングルートに当たった要求は `Router::dispatch` が 500 にする（通常の応答として完了させない）。
低水準 API（`Router::route_streaming_erased` など）に `StreamingResponse` 以外を返すハンドラを登録した誤りは、
要求ごとに空の 500 と診断 `DiagnosticEvent::StreamingPayloadMismatch` になる。コアは応答を作るときに
`Handler::respond` だけを呼び、`Router` はルートを 1 回だけ解決する。包むハンドラは `respond` も内側へ委譲すると、
解決が 1 回になりこの診断も届く。委譲しないときも応答（空の 500）は同じだが、`StreamingPayloadMismatch` は
診断へ届かない。静的パスの誤りを `Result` で受け取るには
`RouterStreamingExt::try_route_streaming` を使う（検査は `try_route` と同じ）。

### 独自 `Handler` で使う場合

`Router` を使わず、`handle_streaming` を自分で実装してもよい。`handle_streaming` が `Some(StreamingResponse)` を返すと、コアの書き出しループは
通常の一括応答経路の代わりに chunked framing で逐次送信する。典型パターンは
`StreamingResponse::channel` で得た `BodyWriter` を `tokio::spawn` した producer
タスクへ move し、producer がデータ生成の都合に合わせて `send` / `finish` を呼ぶ
構成である（完全な実行例は `crates/core/src/server.rs` の
`Handler::handle_streaming` doc test を正とする）。

```rust,no_run
use fandhe_backend_core::server::Handler;
use fandhe_backend_core::streaming::StreamingResponse;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

struct StreamingHandler;

impl Handler for StreamingHandler {
    fn handle(&self, _head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        Box::pin(async { Response::empty(404) })
    }

    fn handle_streaming(&self, _head: &RequestHead, _body: &[u8]) -> Option<StreamingResponse> {
        // status / Content-Type / チャネル容量（bounded mpsc）を指定して構築する
        let (response, writer) = StreamingResponse::channel(200, Some("text/plain"), 4);
        tokio::spawn(async move {
            writer.send(b"hello ".to_vec()).await.ok();
            writer.send(b"world".to_vec()).await.ok();
            writer.finish().await.ok();
        });
        Some(response)
    }
}
```

ここから先の説明は、どちらの登録方法にも当てはまる。

`Content-Type` が不要なら既定容量（8）の `StreamingResponse::new(status)` も使える。

`Cache-Control` や `Set-Cookie` などの任意ヘッダは `with_header(name, value)` で付ける（producer を `tokio::spawn` する前に呼ぶ）。
検査規則は一括応答の `Response::with_header` と同じで、`Transfer-Encoding` / `Content-Length` / `Connection` は付けられない。
`Content-Encoding` を付けた場合、ストリーミング圧縮は自動で止まる。

## チャネル構築とバックプレッシャ

`StreamingResponse::channel(status, content_type, capacity)` の `capacity` は
bounded mpsc チャネルの容量である。

| 項目 | 挙動 |
|------|------|
| チャネル満杯時の `send` | 受信側（コアの書き出しループ）がソケットへ書き出して空きができるまで `.await` で待機する（バックプレッシャ） |
| サーバ側バッファ上限 | 高々「`capacity` × 1 チャンク分」に有界。producer がソケットの処理速度を追い越して無制限にメモリを積み上げることはない（DoS 対策） |
| `capacity = 0` | `1` に切り上げる（panic しないフェイルセーフ） |
| 既定容量（`new`） | 8（数チャンク分のパイプライン化を許しつつ上限を小さく保つ妥協値） |
| `BodyWriter` の clone | 可。`mpsc::Sender` のセマンティクスを継承し、複数タスクから送信できる |

## `send` / `finish` の契約

| 操作 | 契約 |
|------|------|
| `send(data)` | 1 チャンク分を送る。空 `Vec` も成功するが、ワイヤへは無出力（誤終端防止）。接続の維持にも切断の検知にも使えない（下の「応答の期限と、進まないときの上限」） |
| `finish()` | 正常終端。受信側は終端チャンク（`0\r\n\r\n`）を送出し、応答を完全なものとして扱う（keep-alive 継続も許される）。`self` を消費するため「`finish` 後の `send`」は型レベルで書けない |
| `finish` を呼ばずに drop | **打ち切り**。受信側は終端チャンクを送出せず接続をクローズする |
| 戻り値 `Err(StreamClosed)` | 受信側が既に終了（クライアント切断等）した後の送信。producer は以降の送信を止めてタスクを終了してよい。何も送らない producer には、次の送信で初めて届く |

`finish` 省略時に終端チャンクを送らないのは fail-closed の応答完全性維持である。
打ち切られた応答をクライアント・キャッシュに「完全な応答」と誤認させない
（RFC 9112 の length 整合性。`crates/core/src/streaming.rs` のモジュール doc を参照）。

### 応答の期限と、進まないときの上限

期限は応答の開始時に 1 つ決まり、ヘッダの送信・次のチャンクの待ち・チャンクの送信・終端のすべてで共有する。
チャンクを送っても延びない。長さは接続の残り生存期間（`Server::max_connection_lifetime`、既定 300 秒）そのもので、
まとめて送る応答のような猶予は付けない。生存期間を過ぎてから始まった応答は、ヘッドも送らずに接続を閉じる。
期限は書き込みのたびに書き始める前に確かめる。期限を過ぎてから受け取ったチャンクと終端（`finish`）は、
相手がすぐ受け取れる場合でも送らずに接続を閉じ、`Middleware::on_response` は呼ばない。

1 回の待ちには、別に「30 秒（固定）と、期限までの残りの短い方」の上限がある。

| 待ち | 上限に達する条件 |
|------|----------------|
| 書き込み 1 回（ヘッド・チャンク 1 つ・終端）・flush | 開始から 30 秒。`Server::streaming_write_resets_on_progress(true)` のときは、30 秒の間に 1 バイトも書けない（少しでも書けたら数え直す） |
| 次のチャンク | 30 秒待っても `send` / `finish` が来ない |

少しずつしか受け取らない相手へ大きなチャンクを送るときは、チャンクを小さく分けるか、
`streaming_write_resets_on_progress(true)` を設定する。

期限か上限に `finish` の前に達すると、HTTP/1.1 では終端チャンクを送らずに接続を閉じる。HTTP/1.0 では本文の終わりを
接続の終了で示すため、切れた本文を相手は見分けられない。

イベントがまばらな producer（SSE や long-poll）は、30 秒未満の間隔で **実際のデータ** を送る。途中の中継の無通信タイムアウトより
短い間隔にもする（例は 15 秒。短くしすぎると通信量が増える）。SSE ではコメント行 `: ping\n\n` を送る。`:` で始まる行はコメントで、
`EventSource` は読み捨てるため、イベントとしては届かない。

空のチャンク（`writer.send(Vec::new())`）はワイヤへ何も送らない（chunk-size 0 は終端の予約値のため、コアは空データを書かない）。
次のチャンクの待ち（30 秒）は数え直されるが、相手にも途中の中継にも何も届かないので、中継が無通信の接続を閉じるのを防げない。
書き込みも起きないため、書き込みの失敗で相手の切断を知ることもできない。

サーバは、次のチャンクを待つ間も相手の切断を見る。読み取りエラーならすぐ、EOF なら 1 秒（`PEER_CLOSED_GRACE`）の間にチャンクが
来なければ、応答を打ち切って受信側を閉じる。その後の `send` が `Err(StreamClosed)` を返す。何も送らない producer は、
次の送信まで知らない。チャネルに溜まった分だけ遅れることもあり、最初の `send` で返るとは限らない。これを受けたら producer を終える。

- 送信側だけを閉じた相手（half-close）は、EOF の後も 1 秒以内の間隔でチャンクが来る限り全文を受け取る。それより長く止まれば打ち切る
- 次の要求のバイトが先に届いた後（パイプライン）は、その応答の間は切断を見ない。届いたバイトは失わず、応答の後に処理する

以上は今の動作の説明で、契約ではない。理由は `docs/design/streaming-peer-close.md`。

### SSE のハートビートの例

```rust,ignore
let (response, writer) = StreamingResponse::channel(200, Some("text/event-stream"), 4);
tokio::spawn(async move {
    let mut ticker = tokio::time::interval(Duration::from_secs(15));
    ticker.tick().await; // 最初の tick はすぐ来るので 1 回消費する
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                // コメント行。EventSource は読み捨てる
                if writer.send(b": ping\n\n".to_vec()).await.is_err() {
                    return; // 相手が切断した
                }
            }
            event = events.recv() => match event {
                // event の値に改行を含めない（含むなら行ごとに `data:` を付ける）
                Some(event) => {
                    if writer.send(format!("data: {event}\n\n").into_bytes()).await.is_err() {
                        return;
                    }
                }
                None => {
                    let _ = writer.finish().await;
                    return;
                }
            },
        }
    }
});
```

この例の動作は `crates/core/tests/streaming_heartbeat.rs` で確かめている（producer のコードはテストと同じ流れに保つ。テストは終了通知のため `break` して `done` へ知らせる）。

SSE のように長く続ける応答では、`max_connection_lifetime` を伸ばすか、クライアント側の再接続（`EventSource` は
自動で行う）を前提にする。`streaming_write_resets_on_progress(true)` のときは、少しずつ受け取り続ける接続も応答全体の
期限まで接続の枠（`Server::max_connections`）を使う。生存期間を伸ばすときは、長く続く応答の数と枠の数を合わせて決める。
有効にしてよい条件は [`docs/design/streaming-write-limits.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/streaming-write-limits.md) を参照。

## HTTP バージョン別の挙動

| クライアント | framing | 接続 |
|-------------|---------|------|
| HTTP/1.1 | `Transfer-Encoding: chunked` ヘッド + チャンク列 + 終端チャンク | `finish` で正常終端すれば keep-alive 継続可 |
| HTTP/1.0 | ふだんは `Connection: close` で、framing なしの生データを送り、接続の終了で本文を終える。205 と、置き換えた空の 500 は `Content-Length: 0` で送る | ふだんは応答完了 = 接続クローズ。205 と置き換えた空の 500 は長さが決まるため、keep-alive を求められていれば `Connection: keep-alive` を付けて接続を保つ |

HTTP/1.0 は `Transfer-Encoding: chunked` を理解しない前提のクライアントが残るため、
コアが自動でフォールバックする。ハンドラ側の実装を分ける必要はない。

また RFC 9112 §6.3 に従い、204・304 を `handle_streaming` から返した場合は
body 送出ループへ入らず、ヘッド送出のみで応答を完了させる。

200〜999 以外は最終応答に使えないため、空の 500（`Content-Length: 0`）に変えて送り、`Diagnostics` へ
報告する。205 は変えずに、本文なしの `Content-Length: 0` で送る。どちらもチャンクは送らず、producer の
`send` / `finish` は `StreamClosed` を返す。

`HEAD` への応答も、`GET` と同じヘッダ（`Transfer-Encoding: chunked` を含む）だけを送って完了とする。
チャンクは待たないため、producer の `send` / `finish` は以後 `StreamClosed` を返す。クライアント切断と
同じく、エラーを受けたら producer を終えること。`Middleware::on_response` はヘッダの送信後に 1 回呼ばれる。

## 通常 `handle` との使い分け

| 観点 | `handle`（一括応答） | `handle_streaming` |
|------|---------------------|--------------------|
| body | 応答全体を組み立ててから `Content-Length` 付きで送信 | チャンク単位で逐次送信（全体サイズ不要） |
| 契約 | async（`HandlerFuture` を返す） | 同期のまま（チャネルを組み立てて即座に返り、非同期 I/O は producer タスクが担う） |
| 適する用途 | 通常の API 応答・小さな body | SSE・大きな逐次生成 body・長時間処理の進捗通知 |
| レスポンス後処理型プラグイン（CORS ヘッダ付与・gzip 圧縮） | 適用される（`finalize_response`） | CORS ヘッダ付与は適用される（`finalize_streaming_head`）。gzip 圧縮は既定では適用されず、`CompressionConfigBuilder::compress_streaming(true)` の明示 opt-in 時のみチャンク単位で適用される（`prepare_streaming_compression`、HTTP/1.1 chunked 経路限定） |

`Router` のストリーミングルートも `handle_streaming` の列と同じに扱われる。
コアは `Handler::respond` 経由で応答を決めるため、`Router` を直接登録したときも、`respond` を内側へ委譲する
独自ラッパーのときも、照合は 1 要求 1 回で、確保は増えない。`respond` を委譲しない独自ラッパーのときだけ、
ストリーミングでない要求の照合が 1 回増える（`handle_streaming` と `handle` を順に呼ぶため。応答は同じ）。

評価順序にも注意する。パスインターセプト型プラグイン（graphql / openapi /
static 等）が処理を完結させなかった場合にのみ `Handler::respond` が呼ばれる。既定の `respond` は
`handle_streaming` を先に呼び、`Some` ならこのリクエストに対して `handle` は呼ばれない。`None` なら
`handle` の一括応答経路に入る。

## セキュリティ・制約

- bounded チャネルのバックプレッシャにより、producer 起因のメモリ積み上げは
  「`capacity` × 1 チャンク分」に有界（[`.claude/rules/security.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/.claude/rules/security.md)
  のリソース枯渇 DoS 対策）
- ヘッドと各チャンクは、書いた直後に flush する。`handle_connection` に書き込みを溜めるラッパーを渡しても、
  次のチャンクを待たずに届く
- 応答全体の期限と、1 回の待ちの上限（30 秒）がある（上の「応答の期限と、進まないときの上限」節）。達したら接続を閉じる（フェイルクローズ）
- タイムアウト・書き込みエラー・producer 打ち切りの場合、`Middleware::on_response`（および `on_response_with_status`）
  は呼ばれない（「完走した応答のみ観測する」契約）
- CORS ヘッダ付与（`Server::cors` 登録時）はストリーミング応答にも適用される。
  gzip 圧縮は既定では適用されず、`compress_streaming(true)` を明示 opt-in
  した場合のみチャンク単位で適用される（BREACH 類似リスクへの配慮から
  既定 OFF。SSE 等で秘密情報と攻撃者制御入力を混在させる場合は有効化しない、
  または対象外の `Content-Type` に構成する。詳細は
  [`fandhe_backend_plugin_compression`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/crates/plugin-compression/src/lib.rs)
  の crate doc・`docs/design/plugin-boundary.md` 5.10.6 節を参照）。HTTP/1.0
  経路（EOF 終端）はストリーミング圧縮の対象外で常に identity のまま送出する
- 通常応答（`Handler::handle`）の gzip 圧縮は body 長がしきい値
  （`CompressionConfigBuilder::blocking_threshold`、既定 64 KiB）以上の場合
  `spawn_blocking` へオフロードされるが、**ストリーミング応答のチャンク
  単位圧縮（`compress_streaming`）は対象外**で常に接続タスク上で実行
  される。1 チャンクを過大にする実装（例: 数百 KiB 以上を 1 回の
  `BodyWriter::send` にまとめて送出する）は、そのチャンクの gzip 圧縮が
  接続タスクの tokio ワーカスレッドを長時間占有しうる。逐次配信の意味論を
  保つため意図的にチャンク単位で圧縮する設計（`crates/plugin-compression`
  crate doc「チャンク単位のストリーミング gzip 圧縮」節）である以上、
  大きな単一チャンクを送出する必要がある場合は通常応答（`Handler::handle`。
  しきい値以上なら上記のとおりオフロードされる）を使うことを推奨する（実測根拠・設計判断は
  `docs/design/plugin-boundary.md` の「巨大応答の gzip 圧縮を
  spawn_blocking へ切り離す」節を参照）

## 関連ドキュメント

- 拡張点の全体像（`Handler` と 4 拡張点の関係）: [`extension-points.md`](./extension-points.md)
- graceful shutdown との組み合わせ（in-flight 接続の完了待ち）:
  [`graceful-shutdown.md`](./graceful-shutdown.md)
- API・契約の正とする doc comment: `crates/core/src/streaming.rs`・
  `crates/core/src/server.rs`（`Handler::handle_streaming`）
- sans-IO chunked エンコーダ: `crates/http/src/chunked.rs`（`encode_chunk` /
  `encode_terminator`）

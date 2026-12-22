# AGENTS.md

このプロジェクトのコードを変更する AI エージェントと人が守る決まりです。プロジェクトは
[fandhe-backend](https://fandhe-ai.github.io/fandhe-backend/) のテンプレートから作られています。
構成・コマンド・決まりを変えたら、このファイルもプロジェクトに合わせて書き換えてください。

## 構成

| パス | 役割 |
|------|------|
| `Cargo.toml` | 依存、有効にする feature、リリースビルドの設定 |
| `src/main.rs` | ルートとハンドラ（`build_router`）、CORS の許可設定（`cors_config`）、サーバの組み立てと起動（`main`）、テスト |
| `openapi.json` | API のスキーマ。手書きで、`GET` / `HEAD` の `/openapi.json` で配信する |
| `static/` | 配信する静的ファイル（`index.html` は API を呼ぶ画面） |
| `deny.toml` | 依存の検査（`cargo deny check`）の設定 |
| `tests/` | 起動から SIGTERM での停止までの統合テスト（unix） |
| `README.md` | 起動方法、エンドポイントの一覧、`curl` の例 |

## 変更後に必ず流すコマンド

プロジェクトのルートで実行し、すべて成功してから完了とします。

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
```

整形の違反は `cargo fmt` で直します。警告やテストの失敗を、抑制や削除で消さないでください。

## ルートを足す・変えるとき

次を同じ変更の中で直します。

- `src/main.rs` の `build_router`: ルートとハンドラ
- `src/main.rs` のテスト: 正常系と、不正な入力・存在しない ID などの失敗系。ステータス、ヘッダ、本文を確かめる
- `openapi.json`: パス、method、入力、応答。テストは JSON として読めるかしか見ないので、実装とのずれは自分で確かめる
- `README.md`: エンドポイントの一覧と `curl` の例
- `static/index.html`: 変えたルートを `fetch` で呼んでいる場合
- `cors_config`: 別のオリジンから使う method やヘッダが増えた場合は、`allow_methods`・`allow_headers` に足す

CORS は、プリフライトに答える `options_fallback`（`build_router`）と、実際の応答にヘッダを付ける
`Server::cors`（`main`）の 2 か所で動きます。両方に同じ設定を渡し、片方だけを外さないでください。
`options_fallback` はルータ全体に効くので、パスごとに足す必要はありません。

OpenAPI の配信はルータより先に処理されます。`index.html` は起動時に読み込み、`GET /index.html` の
完全一致のルートで返します（`Server::static_files` のプレフィックス mount は使っていません）。

## 守ること

- **使う feature だけを有効にする。** 使わなくなった機能は、`main.rs` の配線と `Cargo.toml` の feature の両方から外す。
  依存を足す前に、今ある依存で足りないかを確かめる。足したら `cargo deny check` も流す（cargo-deny が入っている場合）。
- **非同期の処理を止めない。** ハンドラで同期のファイル I/O・通信・重い計算をしない。非同期の API を使うか、
  `tokio::task::spawn_blocking` に移す。`Middleware`・`RequestGate`・`Interceptor` は同期の API なので、
  中で I/O を待たず、チャネルなどで別のタスクへ渡す。ロックを持ったまま、ほかの処理を `.await` しない。
- **要求の内容で panic させない。** ハンドラでは `.unwrap()`・`.expect()` を使わず、失敗を 4xx・5xx の応答にして返す。
  使ってよいのは、起動時の固定の設定とテストだけ。
- **入力を検証する。** 本文・パス・クエリ・ヘッダは信用せず、形式・長さ・範囲を確かめてから使う。
- **既定の上限を外さない。** 本文の大きさ、接続数、接続の時間、読み取りの待ち時間には既定の上限がある。
  変えるときは必要な値だけにし、理由を残す。
- **認証・認可は `RequestGate` で行う。** `Server::gate` で登録し、判定できないときは必ず拒否する。
  method で判定する場合、`GET` に行う検査は `HEAD` にも同じに行う。`GET` だけを見ると、`HEAD` で検査を避けられるおそれがある。
- **CORS で許可するオリジンを絞る。** 実際のフロントエンドの配信元だけを許可する。CORS は認証の代わりにならない。
- **秘密情報を残さない。** 鍵・トークン・パスワードをコード、ログ、エラーの応答、コミットに含めない。個人情報もログに出さない。
- **`panic = "abort"` を設定しない。** フレームワークは、panic を 1 つの接続の中に留めるために既定の unwind を使う。
  `abort` にすると、1 つの panic でサーバ全体が止まる。

## 詳しい説明

使っている版の API は docs.rs で確かめてください。ガイドは開発中の内容を含むことがあります。

- はじめ方: <https://fandhe-ai.github.io/fandhe-backend/getting-started/>
- 拡張点（`RequestGate`・`Middleware` など）: <https://fandhe-ai.github.io/fandhe-backend/guides/extension-points/>
- ルーティング: <https://fandhe-ai.github.io/fandhe-backend/api/router-api/>
- サーバの設定と既定の上限: <https://fandhe-ai.github.io/fandhe-backend/api/server-api/>
- CORS・圧縮・静的配信などの設定: <https://fandhe-ai.github.io/fandhe-backend/api/plugin-config-api/>
- リリースビルドの設定: <https://fandhe-ai.github.io/fandhe-backend/guides/build-optimization/>
- API の一覧: <https://docs.rs/fandhe-backend-core>・<https://docs.rs/fandhe-backend-http>・<https://docs.rs/fandhe-backend-routes>
- 版を上げるときの変更点: <https://github.com/Fandhe-AI/fandhe-backend/blob/main/CHANGELOG.md>

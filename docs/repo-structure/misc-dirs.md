# Repository Structure: templates・examples・site・tools・ts

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── templates/              # 利用者向け配布テンプレート（イシュー #364）
│   └── app                            # feature 一式（cors / compression / static / openapi）を
│                                        # 組み合わせた実運用形 ToDo API 雛形。root workspace
│                                        # 非メンバー（`[workspace] members = ["."]` の standalone
│                                        # workspace）+ `publish = false`。依存は `version` + `path`
│                                        # 併記で、リポジトリ内では常に最新実装に対して検証する。
│                                        # release profile は LTO fat・`codegen-units = 1`（`panic` は unwind のまま）。
│                                        # `AGENTS.md` はコピー先のプロジェクトで作業する人と AI エージェント向けの決まり
│                                        # （有無は `scripts/standalone-crates-io-check.sh` が検査する）
├── examples/               # Next.js 流 `with-<feature>` 独立サンプル群（イシュー #365）。
│                            # 1 サンプル = 1 機能で、各サンプルは templates/app と同じ
│                            # standalone workspace 構成（root workspace 非メンバー・
│                            # `publish = false`）。3 種のサンプル置き場との重複回避方針は
│                            # examples/README.md を参照
│   ├── with-cors                      # CORS の 2 層配線を見せる最小 ToDo API サンプル
│   ├── with-graphql                   # GraphQL の配線（`Server::graphql` へのスキーマ登録 +
│   │                                    # `POST /graphql` 最小クエリ実行）を見せるサンプル
│   │                                    # （イシュー #360）
│   ├── with-websocket                 # ユーザー定義 WebSocket メッセージハンドラ
│   │                                    # （`WebSocketConfig::with_handler`）を見せるサンプル
│   └── with-interceptor               # コア拡張点 `Interceptor` の 2 フック（`intercept`
│                                        # によるリダイレクト・`map_response` によるレスポンス
│                                        # 改変）を見せる最小サンプル（イシュー #433）
├── site/                   # GitHub Pages ドキュメントサイトコンテンツ（index.md・nav.toml。
│                            # `tools/docs-site-gen` の生成対象。base_path=/fandhe-backend。
│                            # ヘッダー・フッターのブランド名・リポジトリ URL・タグライン等は
│                            # `nav.toml` の `[site]` で指定する。
│                            # CSS・JS・検索インデックスは生成器が出力するため `site/assets/` に
│                            # `site.css` 等の予約アセット名を置かない）
│   ├── guides.md                      # Guides セクション索引ページ（イシュー #393）。要約付き
│   │                                    # リンク一覧を持ちセクション先頭に配置、既存
│   │                                    # `docs/guide/README.md` は /guides/reading/ へ再登録し
│   │                                    # 他ページからの .md リンク互換を維持
│   ├── api.md                         # API Reference セクション索引ページ（イシュー #393）。
│   │                                    # 要約付きリンク一覧を持ちセクション先頭に配置
│   └── examples/                      # Examples セクション原稿（イシュー #392）。索引
│                                        # （examples.md）+ with-cors / with-graphql /
│                                        # with-websocket / templates-app の 4 紹介ページ。
│                                        # `examples/README.md`・各 README を再構成し、
│                                        # GitHub 上の実体への絶対 URL 導線を張る
├── tools/
│   ├── docs-site-gen/      # 公開 docs サイトの生成器一式（setup-github-pages スキルが配置・更新、
│                            # PR #757）。`build-local.sh`（CI と同一の入口）が fandhe-frontend の
│                            # docs-site を `FF_REV` の commit に固定して匿名 `cargo install --git`
│                            # （`--locked`、インストール先は `target/docs-site-install`。registry
│                            # 依存 0 件を事前検査）で取得し、`--no-page-sections` で生成する
│                            # （リンク検査は fail-closed）。ブランド表示は `site/nav.toml` の
│                            # `[site]` で指定し、生成後の置換は行わない（旧構成の wrapper crate・
│                            # `rebrand_site.py`・`brand.toml` は agent-util-skills イシュー #57 の
│                            # 移行で廃止）。配下はすべてスキル所有ファイルで、手で編集すると
│                            # スキルの更新が競合する（`.scaffold-manifest.json` が配置時の
│                            # ハッシュを記録）。
│                            # fandhe-frontend のデザイン変更にはスキルの再実行で追従する
│   └── doc-examples/       # `docs/guide`・`docs/api` の Rust のコード例をコンパイル検査する
│                            # 非公開の独立 workspace クレート（イシュー #1444）。`src/manifest.rs` の
│                            # 登録表と `build.rs` の照合で、登録のない例・理由のない除外を
│                            # ビルドエラーにする。`scripts/doc-examples-check.sh` が実行し、
│                            # CI は `doc` ジョブから呼ぶ。依存は path 指定と tokio だけ
├── ts/                     # openapi-typescript 連携パイプライン（TASK-6.1、#54、REQ-6）。
│                            # crates/plugin-openapi/openapi.json → openapi-typescript →
│                            # ts/src/generated/schema.d.ts（コミット対象）→ openapi-fetch
│                            # ベースの型安全クライアント（src/client.ts）の一方向パイプライン。
│                            # ビルド時専用で Rust バイナリ・依存ツリーに一切影響しない
│                            # （docs/design/openapi-typescript-pipeline.md 参照）
```

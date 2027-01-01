# Repository Structure: scripts/

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── scripts/               # CI・運用スクリプト（TASK-15.2 で追加）
│   ├── README.md                      # 使い方・前提ツール・CI との対応
│   ├── fuzz.sh / fuzz-corpus-guard.sh   # fuzz 実行（`--target NAME` で絞り込み）/ コーパスは追加のみ（例外は全種を引き継ぐ target の移行）・必須の種の存在検査（#1124、
│   │                                    # セルフテスト `tests/run-fuzz-corpus-guard-tests.sh`）
│   │                                    # 受け入れ検証は `--discard-new-inputs` で実行し、コーパスへ書かない（#1370、
│   │                                    # セルフテスト `tests/run-accept-clean-worktree-tests.sh`）。
│   │                                    # `crates/http/fuzz/Cargo.lock` のずれは開始前に失敗させる（#1559）
│   ├── help.sh                        # Make 非依存の操作一覧（`make help` と手動同期）
│   ├── hooks.sh                       # lefthook install（`make hooks` / `make setup` から）
│   ├── unbounded-limits-check.sh      # 非テストコードの無制限値検出 + 許可リスト、package-contents-check.sh は
│   │                                    # `cargo package --list` への benches 等の混入検査（ci.yml `limits-package-check`、イシュー #1087。
│   │                                    # 既定上限の golden は `crates/core/tests/limits_golden.rs`・`Server::limits`）
│   ├── dep-audit.sh                   # 全 feature 構成の cargo audit / cargo deny check（ci.yml dep-audit ジョブ）
│   ├── dep-audit-refs.sh              # ルートの外の独立 workspace をすべて発見して cargo deny / cargo audit
│   │                                    # （dep-audit.sh から呼ばれる。lock をコミットしていない workspace は作業ツリーの外で生成。専用の deny.toml が無ければルートの設定、#1584）
│   ├── core-no-default-features-test.sh # core を --no-default-features でテストし feature 無効境界テスト 8 本の実行を検査（ci.yml test ジョブ、#1437）
│   ├── unstable-feature-check.sh      # 実験 feature（`unstable-*`）の漏れ検査（`cargo tree --format {f}`、0 件でも実行・判定不能は FAIL、
│   │                                    # ci.yml unsafe-triage ジョブ、イシュー #1088）。`unsafe-triage.sh` は依存 crate 込みの unsafe ラチェット
│   │                                    # （`unsafe-deps-baseline.json`）も担う。`deny.toml` の `bans` でアロケータ・io_uring・別ランタイムを禁止
│   ├── ci-cache-slim-target.sh        # ビルドキャッシュ保存前の target 縮小（ワークスペース成果物を除去、ci.yml）
│   ├── ci-cache-prune-generations.sh  # main の旧世代ビルドキャッシュ削除（cache-prune.yml、
│   │                                    # セルフテストは tests/run-ci-cache-tests.sh。方針は .claude/rules/ci-cache.md「キャッシュ方針」）
│   ├── bench-alarm-issue.sh           # 退行警報を人を呼ばない issue として起票（層 3・4、完全一致のタイトルで重複抑止、既定は表示のみ、#1130。CHANGEPOINT 種別は #1145。既存警報は状態ファイルの番号の GET → REST 一覧の順に探す、#1291）
│   ├── dep-impact.sh                  # 依存クレート数・バイナリサイズ・unsafe 件数の計測（markdown 出力）
│   ├── setup-required-checks.sh       # main の実際の保護 ruleset `main-protection`（TASK-14.1、
│   │                                    # #39・TASK-14.3、#41）の定義・適用・`--check` による
│   │                                    # live 差分検出（イシュー #693。required status check
│   │                                    # 19 件・PR 必須化・force push/削除禁止を対象）
│   ├── commit-msg-check.sh            # Conventional Commits 形式のシェル検証（lefthook の
│   │                                    # commit-msg フックから呼ばれる。外部依存なし）
│   ├── openapi-two-stage.sh           # gen-openapi --check → cargo build --all-features の 2 段階ビルド検証（TASK-3.2、#31）
│   ├── openapi-ts.sh                  # gen-openapi --check → ts/ の schema.d.ts 鮮度検証 → tsc --noEmit の openapi-typescript 連携パイプライン検証（TASK-6.1、#54）
│   ├── openapi-ts-negative.sh         # openapi-ts.sh の陰性対照（意図的な型不一致の tsc --noEmit エラー検出）CI 常設検証（TASK-6.2、#55）
│   ├── clean-worktrees.sh             # .claude/worktrees/ 残存ワークツリーの棚卸し・退避・削除（既定 dry-run、--apply で実削除、イシュー #221）
│   ├── standalone-path-deps-check.sh  # templates/・examples/ を path 依存のまま（リポジトリ内のクレートで）`cargo test`
│   │                                    # （ci.yml `standalone-path-deps`、イシュー #1438。
│   │                                    # セルフテスト `tests/run-standalone-path-deps-tests.sh`）
│   ├── standalone-crates-io-check.sh  # templates/・examples/ の path 依存を除去し crates.io 公開版のみで build/test 検証（standalone-crates-io.yml から週次 + PR paths で実行、イシュー #371。`--versions-only` は templates/・examples/ と examples/README.md の版の照合と templates/* の AGENTS.md の有無の検査だけを行い、ci.yml の `unsafe-triage` ジョブで実行。セルフテスト `tests/run-standalone-crates-io-tests.sh`。対象クレート直下に `.standalone-crates-io-skip`（理由必須）があれば crates.io 未再公開の新 API 依存を理由に build/test を SKIP し、全件 SKIP なら fail-closed で異常終了する。次回 crates.io 再公開時の削除手順は docs/design/crates-io-release.md 8 節、イシュー #433）
│   ├── docs-site-visual.sh            # （ビルドは公開サイトと同じ `tools/docs-site-gen/build-local.sh`。
│   │                                    # PR #757 で旧生成器から切り替え）docs サイトを headless chromium でライト/ダーク/no-JS ×
│   │                                    # 複数解像度撮影し `docs/acceptance/issue399-docs-site-visual.md`
│   │                                    # の視覚証跡一式を生成（イシュー #399。CI 常設化はしない）
│   ├── webrtc-e2e.sh                  # `crates/plugin-webrtc/tests-e2e`（standalone crate）で
│   │                                    # `RebindHandle::rebind` の実接続 force-close e2e テストを
│   │                                    # `cargo test` 実行する（stable のみ、イシュー #507）
│   ├── doc-examples-check.sh          # `docs/guide`・`docs/api` の Rust のコード例を `tools/doc-examples`
│   │                                    # でコンパイル検査する（`doc` ジョブから呼ぶ、イシュー #1444）
│   ├── lib/cargo-audit.sh             # cargo audit の唯一の実行口（audit.toml があれば監査を失敗させる）と deny.toml の ignore の読み取り
│   ├── lib/log-dir.sh                 # 実行ごとの一時ログ置き場（成功時は消し、失敗時は場所と各ログの末尾を表示する）
│   └── accept/            # 受け入れ検証スクリプト（TASK-1.6-2 で追加、以降 REQ-2/5/6/8/13 分も収録）
│       ├── README.md                  # 検証基準・前提ツール・実行方法
│       ├── lib/common.sh              # PASS/FAIL/SKIP/WARN 集計の共通関数
│       ├── lib/openapi-accept-checks.sh  # openapi の受け入れ検証とセルフテストが共有する判定関数
│       ├── lib/plugin-accept-checks.sh  # graphql / websocket / webrtc の受け入れ検証とセルフテストが共有する判定関数
│       ├── lib/product-loc.awk        # 製品コードの行数（試験・fuzz 専用の項目を除く）
│       ├── lib/core-loop-cfg.awk      # コアループの関数内の feature 分岐の検出
│       ├── lib/plugin-deps.awk        # Cargo.toml の依存の表からプラグインを探す
│       └── core-deps-unsafe-audit.sh  # 依存数比・unsafe・audit/deny・LoC・拡張点・プラグイン非依存の検証本体（`--static` はビルドの要らない基準だけで、ci.yml の `unsafe-triage` ジョブで実行。セルフテスト `tests/run-core-deps-unsafe-audit-tests.sh`）
```

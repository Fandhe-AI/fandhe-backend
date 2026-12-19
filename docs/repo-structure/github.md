# Repository Structure: .github/

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── .github/
│   ├── actionlint.yaml                 # actionlint の設定。`runs-on` のセルフホストのラベルとして
│   │                                    # 軽量 job 用の `gha-light-public` だけを許可する
│   ├── workflows/
│   │   ├── ci.yml                      # 品質ゲート（必須チェック）。`unsafe-triage` ジョブは unsafe の
│   │   │                                # ラチェットに加え、`scripts/tests/` のうちビルド・ネットワーク不要で
│   │   │                                # 短いセルフテストをまとめて実行する（変更検知では省かない。
│   │   │                                # 各テストが CI の対象かは `scripts/README.md` の表）
│   │   ├── pages.yml                   # docs サイトのビルド・GitHub Pages デプロイ（setup-github-pages
│   │   │                                # スキルが管理。main への push と手動実行で起動。監視パスの
│   │   │                                # 追加は `sgp:user-paths` 区間の中だけに書く。PR 段階の
│   │   │                                # ビルド・リンク検査は ci.yml の `docs-site-build` ジョブが担う）
│   │   ├── cache-prune.yml             # main の旧世代ビルドキャッシュ削除（main への push で起動した
│   │   │                                # CI の完了後に `workflow_run` で起動。ci.yml のジョブにすると
│   │   │                                # PR の HEAD に required 外の skipped check-run が残り、
│   │   │                                # implement-issue-tree の自動マージ前ゲートを止めるため分離。
│   │   │                                # 方針は .claude/rules/ci-cache.md「キャッシュ方針」）
│   │   ├── main-red-notify.yml         # main の CI が赤（success 以外）になったら Issue で知らせる
│   │   │                                # （Fandhe-AI/actions の main-red-issue を `@latest` で呼ぶ。
│   │   │                                # CI の完了後に `workflow_run` で起動し、緑に戻ったら close。
│   │   │                                # cache-prune.yml と同じ理由で ci.yml から分離）
│   │   └── ai-review.yml               # Fandhe-AI/actions の `ai-review-multi.yml` を
│   │                                    # `@latest` で 1 つ呼ぶ薄い wrapper（旧 codex-review.yml、
│   │                                    # #528/#529 で移行）。codex・antigravity が同時に
│   │                                    # レビューし、集約の判定 `ai-review / ai-review-gate`
│   │                                    # が必須チェック。各 provider の `review` ジョブは
│   │                                    # self-hosted の sudo なし専用 runner（ラベルは provider
│   │                                    # 名）で動き、fork PR では実行しない。`preflight` /
│   │                                    # `post_feedback` / `ai-review-gate` は資格情報に触れない
│   │                                    # ため既定は ubuntu-latest。別枠の限定許可として wrapper の
│   │                                    # `post-feedback-runner` / `gate-runner` に限り
│   │                                    # `gha-light-public`（light-public）可（承認済み 2026-12-09。
│   │                                    # 軽量の job の単独の `runs-on: gha-light-public` は別枠で
│   │                                    # 可〔承認済み 2026-12-10〕。`.claude/rules/ci.md` 参照）
│   └── ai-review/
│       └── prompts/review.md           # レビュー制御ファイル（旧 `.github/codex/prompts/review.md`。
│                                        # schema は独自定義を廃止し ai-review 同梱既定を使用）。
│                                        # AGENTS.md「レビュー基準」節とともにリポジトリに残置し、
│                                        # PR の base コミット参照（`git show <base-sha>:<path>`）
│                                        # で消費される fail-closed 構成（自己参照防止、イシュー #524）
```

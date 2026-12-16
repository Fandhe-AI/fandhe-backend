# ドキュメント追随チェックリスト

`.claude/rules/feature-modification.md` から原文のまま移動した節。

## ドキュメント追随チェックリスト

変更種別ごとに以下の追随先を確認する（欠く場合は完遂と扱わない）。

| 変更種別 | 追随先 | 強制手段 |
|---------|--------|---------|
| 公開 API 追加・変更 | doc comment + doc test | 機械（CI `doc` / `test` ジョブ） |
| エンドポイント・拡張点追加 | AGENTS.md（TASK-2.3 でミドルウェア非同期 I/O 規約を先行記載。変更手順・判定基準・エスカレーション基準の明文化は TASK-11.3・#35 で「AI エージェント向け変更ガイド」節として完了） | 運用（セルフレビュー） |
| クレート・feature 構成変更 | CLAUDE.md Repository Structure（エントリの冒頭）と詳細の `docs/repo-structure/` 配下の該当ファイル・README・`docs/design/` | 運用（セルフレビュー） |
| 依存の追加・更新 | `docs/dep-impact/records.md` | 機械補助（`scripts/dep-impact.sh`）+ 運用 |
| 運用フロー・規約変更 | `.claude/rules/` 該当規約 + CLAUDE.md Rules 表 | 運用（セルフレビュー） |

- 公開 API の doc comment・doc test は [[coding-rust]] / [[code-comment-style]] の既存
  規約に従って書けば、機械強制（`missing_docs` + rustdoc lint + doc test）により
  `ci-complete` の判定対象に自動的に含まれる。追加作業は不要
- 該当種別が上表にない変更は、少なくとも CLAUDE.md か対応する `docs/design/*.md` への
  記録を検討し、判断がつかない場合はレビューで要判断事項として提示する


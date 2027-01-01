# CLAUDE.md から移した詳細

`CLAUDE.md` から原文のまま移した内容。

### パスベースの委譲先（要約）

| 対象 | 委譲先 Agent |
|------|-------------|
| `crates/core`・`http`・`routes` の実装 | `core-builder` |
| `crates/plugin-*` の実装 | `plugin-builder` |
| `axum-ref`・ベンチ・負荷試験 | `bench-builder` |
| コード・仕様の横断調査 | `explorer` |
| 外部仕様（crate / RFC）の調査 | `reference-researcher` |
| テスト・カバレッジ | `test-runner` |
| ファジング | `fuzz-runner` |
| 差分レビュー | `reviewer` |
| セキュリティ・依存監査 | `security-auditor` |
| 整形・lint | `linter` |
| ドキュメント | `docs-writer` |

## hooks（settings.json）

- **SessionStart**: 日本語 / 委譲 / pay-for-what-you-use / Conventional Commits（`--no-verify` 禁止） /
  implement-issue の計画承認フローをリマインド
- **PostToolUse**（Edit|Write）: `.rs` ファイル編集時に `rustfmt` で自動整形（rustfmt 未導入時は no-op）

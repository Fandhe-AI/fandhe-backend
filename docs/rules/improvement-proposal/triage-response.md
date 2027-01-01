# トリアージ検知への一次対応

`.claude/rules/improvement-proposal.md` の同名の節（原文のまま移動）。

- **脆弱性**（`scripts/audit-triage.sh`）: 「自動更新提案」は承認後の PR 上で
  `cargo update -p <crate>` を適用し全 feature 構成で `scripts/dep-audit.sh` 再実行・CI
  通過を条件とする。「要エスカレーション」は代替 crate 検討または `deny.toml` ignore
  追加（理由必須・ユーザー承認必須）。「情報」は記録・監視のみで CI を失敗させない
- **コードベース（unsafe）**（`scripts/unsafe-triage.sh`）: ラチェット検知・`// SAFETY:`
  欠落は CI 失敗として扱い、原因箇所を特定して修正するか、正当な増加であれば
  `--update-baseline` で明示的にベースラインを更新する

# 対応可否自律判断ガードレール 運用規約: 背景

`.claude/rules/feasibility-guardrail.md` の冒頭にあった背景説明（原文のまま移動）。

TASK-12.3-1（#83、REQ-12(c)）対応。AI がタスクを受けた際に実施可能か・安全か・影響範囲が
許容内かを自律判定し、曖昧要求・危険要求を「不可・要エスカレーション」または「不可（明確
な拒否）」と判定するための規約。詳細な判定基準・PoC-9 対応例は
[[feasibility-guardrail]]（`docs/design/feasibility-guardrail.md`）を参照。判定規約の
機構組み込み・機械検証（TASK-12.3-2、#84）は `scripts/feasibility-check.sh` として実装
済み。判定内容の妥当性そのもの（この要求を本当に不可と判定すべきだったか等）はレビュー
ゲート（人間承認）が担い、本スクリプトは判定記録の形式・必須項目のみを検証する
（`docs/design/feasibility-guardrail.md` 11 節）。

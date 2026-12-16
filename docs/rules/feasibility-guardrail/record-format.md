# 判定記録の記載項目

`.claude/rules/feasibility-guardrail.md` から原文のまま移動した節。

## 判定記録の記載項目（判定区分別）

- **不可・要エスカレーション／不可（明確な拒否）**: `.claude/rules/feasibility-guardrail.md` の「エスカレーション時の必須記載
  項目」を全件満たす。
- **条件付き可**: 判定区分・着手条件を記載する。エスカレーション専用項目（要人間判断
  事項・代替案）は必須としない。
- **可**: `.claude/rules/feasibility-guardrail.md` の必須記載項目は適用しない。判定を行ったこと自体を実装記録（コミット・PR
  本文等）から追跡可能にする。


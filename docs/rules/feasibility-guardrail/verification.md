# 判定記録の検証コマンド

`.claude/rules/feasibility-guardrail.md` から原文のまま移動した節。

## 判定記録の検証コマンド

判定記録を作成・確認する際は次のコマンドを使う（`scripts/feasibility-check.sh`、
TASK-12.3-2、#84）。

```bash
# 規約準拠の判定記録テンプレートを標準出力する（プレースホルダを埋めてから使う）
bash scripts/feasibility-check.sh --template > /path/to/record.md

# 判定記録が規約（3・5・6・7 節）の形式・必須項目を満たすか検証する
bash scripts/feasibility-check.sh --input /path/to/record.md
```

- `exit 2`（引数・前提エラー）はファイル未指定・ファイル不在等の実行前提エラーであり、
  規約適合・違反の判定には至っていない。


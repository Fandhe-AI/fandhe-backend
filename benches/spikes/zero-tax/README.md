# S3 フレームワーク税スパイク（zero-tax）

性能計画 `docs/design/world-fastest-plan.md` の S3。`crates/` は変更せず、項目ごとの
unified diff パッチを `variant.sh` が BASE コミットの書き出し先へ当てて検証・ビルドする。
CI 非対象・公開クレート非変更。

## 使い方

```
variant.sh check <item>          # 書き出し・適用・Server 構造体不変の確認
variant.sh test <item>           # extension_matrix（4 構成）・limits_golden・core 全テスト・clippy
variant.sh test-negative <item>  # わざと壊した版を extension_matrix が検出すること
variant.sh build <item|base>     # core-bench を release ビルドしパスを出力
```

`base` はパッチなし。base と項目は同じ BASE から作るため差はパッチだけになる。
出力は `target/`（gitignore）。

## 項目

| 項目 | イシュー | 内容 |
|------|---------|------|
| `derived-flags/` | #1103 | 登録済み拡張点から導出したフラグで未登録の処理を飛ばす |

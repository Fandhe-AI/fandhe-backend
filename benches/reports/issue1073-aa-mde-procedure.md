# イシュー #1073 A/A 計測（MDE 算出）: 実測未了・実行手順

## 状態

実測は未了。本コミットを作成した環境は macOS で dev-box02 ではなく、`aa-mde.sh` の前提（Linux・oha・静穏確認）を満たさない。
したがって独立セッションの生データ・中央値比の区間・偽陽性率・MDE・S3 の Go 閾値は本書に記載しない（推測値は置かない）。
駆動と解析の実装・セルフテスト（`bash scripts/tests/run-bench-aa-mde-tests.sh`、23 件 PASS）は完了している。

## dev-box02 での手順

1. core-bench をリリースビルドし `FANDHE_BIN` に指定する。
2. `bash benches/aa-mde.sh run --run-dir benches/out/aa-mde/<UTC> --sessions-per-arm 20 --seed 1 --max-sessions 16`
3. BLOCKED（exit 2）の間は `resume` を全件そろうまで繰り返す。
4. `analyze --out benches/reports/issue1073-aa-mde.json`（正本）→ `render` で md を作る。
5. 結果 JSON と md を `benches/reports/` に置く。

## 記録すべき限界と方針

- 同一機・同一物理ノード共有のため、隣接ノイズは A/A に含まれ、別ノード間の差は表せない。
- S3 の Go 閾値 T（MDE の 3 倍以上）に届かない場合は、セッション数 n を増やす、環境（静穏確認・CPU 固定）を締める、の順で対処する。

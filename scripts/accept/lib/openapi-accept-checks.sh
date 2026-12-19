#!/usr/bin/env bash
# openapi-accept.sh の判定（cargo・ネットワークに依存しない部分）。
# - 呼び出し元: openapi-accept.sh と scripts/tests/run-openapi-accept-tests.sh が source する
# - 判定をここだけに置き、本体やテストへ複製しない

# 性能レポート（$1）の確定判定行を読む。
# - 出力: PASS / BLOCKED / UNKNOWN（判定行が無い）/ MISSING（レポートが無い）
# - 見出し行の行頭一致で読み、本文や履歴注記の「BLOCKED」を判定行と取り違えない
openapi_perf_verdict() {
    if [ ! -f "$1" ]; then
        echo "MISSING"
    elif grep -q "^### 判定結果（再計測、#259）: PASS" "$1"; then
        echo "PASS"
    elif grep -q "^### 判定結果（再計測、#259）: BLOCKED" "$1"; then
        echo "BLOCKED"
    else
        echo "UNKNOWN"
    fi
}

# ワークフロー（$1）に openapi-two-stage ジョブと、そのスクリプトの呼び出しの両方があれば 0 を返す。
ci_has_openapi_two_stage() {
    grep -q "openapi-two-stage:" "$1" && grep -q "scripts/openapi-two-stage.sh" "$1"
}

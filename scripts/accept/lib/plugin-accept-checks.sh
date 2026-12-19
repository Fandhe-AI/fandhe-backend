#!/usr/bin/env bash
# graphql / websocket / webrtc の受け入れ検証が共有する判定関数（副作用なし）。
#
# - 呼び出し元: graphql-accept.sh・websocket-accept.sh・webrtc-accept.sh と、それぞれの
#   セルフテスト（scripts/tests/run-{graphql,websocket,webrtc}-accept-tests.sh）
# - 前提: source して使う。cargo・ネットワークには触れない
# - 判定をここだけに置き、本体やテストへ複製しない（複製すると本体の退行を検知できない）

# cargo tree の行に対する依存の照合パターン（webrtc だけはクレート名の列に対して照合する）。
# shellcheck disable=SC2034 # source 元が使う
GRAPHQL_DEP_PATTERN='async-graphql|fandhe-backend-plugin-graphql'
# shellcheck disable=SC2034 # source 元が使う
WEBSOCKET_DEP_PATTERN='tokio-tungstenite|tungstenite|fandhe-backend-plugin-websocket'
# webrtc 0.21 系は依存の大半が `rtc` / `rtc-*` という名前なので、それらも数える（`rtcp` は別クレート）。
# shellcheck disable=SC2034 # source 元が使う
WEBRTC_FAMILY_PATTERN='webrtc|^rtc([[:space:]-]|$)'

# 標準入力のうち、パターン（$1、ERE）に一致する行数を出す。0 件でも成功で終わる。
count_matching_lines() {
    grep -cE "$1" || true
}

# `cargo tree --prefix none` の出力（標準入力）からクレート名の列だけを取り出す。
# 行全体で照合すると、workspace のパスにパターンの語を含むチェックアウト先で誤検出する。
crate_name_column() {
    awk '{print $1}'
}

# feature 無効時の依存除外を判定する。
# - 引数: $1 cargo tree の終了コード、$2 該当する依存の件数
# - 出力: PASS / FAIL（残留、または件数が不正）/ UNMEASURABLE（cargo tree の失敗。PASS にしない）
evaluate_dep_exclusion() {
    if [ "$1" != 0 ]; then
        echo "UNMEASURABLE"
    elif [ "$2" = 0 ]; then
        echo "PASS"
    else
        echo "FAIL"
    fi
}

# ディレクトリ（$1）の .rs にある `unsafe` の使用箇所を列挙する。行コメントだけの行は除く。
find_unsafe_usages() {
    grep -rn --include='*.rs' -E '\bunsafe\b' "$1" | grep -v -E '^[^:]*:[0-9]+:[[:space:]]*//' || true
}

# GraphQL の応答（$1）が { hello } の期待値を含めば 0、含まなければ 1 を返す。
graphql_hello_response_ok() {
    [[ "$1" == *'"hello":"world"'* ]]
}

# bench-ws-load.sh の RESULT_JSON（$1）に、劣化の定量化の記録があるかを判定する。
# - 前提: jq
# - 出力: PASS / NO_MATRIX（JSON として読めない・空ファイル）/ EMPTY（matrix が空・欠落、または劣化率なし）
evaluate_ws_latency_json() {
    local matrix_len fs_degradation
    if ! matrix_len="$(jq -r '.matrix | length' "$1" 2>/dev/null)" || ! [[ "${matrix_len}" =~ ^[0-9]+$ ]]; then
        echo "NO_MATRIX"
        return
    fi
    fs_degradation="$(jq -r '.heartbeat_rtt_p95_degradation.heartbeat_rtt_p95_degradation_pct.fullscratch' "$1" 2>/dev/null || echo "null")"
    if [ "${matrix_len}" -eq 0 ] || [ -z "${fs_degradation}" ] || [ "${fs_degradation}" = "null" ]; then
        echo "EMPTY"
        return
    fi
    echo "PASS"
}

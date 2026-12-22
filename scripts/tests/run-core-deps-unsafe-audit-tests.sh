#!/usr/bin/env bash
# scripts/accept/core-deps-unsafe-audit.sh --static のセルフテスト。
#
# 実物の本体と crates/{core,http,routes} を一時ディレクトリへ写し、違反を 1 つずつ注入して
# B・D・E・F が FAIL することを確かめる。awk の実装差を見るため、導入済みの awk すべてで繰り返す。
#
# 呼び出し元: ci.yml の unsafe-triage ジョブ、または手元で
# `bash scripts/tests/run-core-deps-unsafe-audit-tests.sh`。cargo・ネットワーク非依存。

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

PASS_COUNT=0
FAIL_COUNT=0

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

ROOT="${TMP}/repo"
SERVER="crates/core/src/server.rs"
ROUTES="crates/routes/src/lib.rs"
HTTP_TOML="crates/http/Cargo.toml"
RECORD="docs/acceptance/req1-deps-unsafe-audit.md"

# 検査が読むファイルだけを写した木を作り直す。
reset_tree() {
    rm -rf "${ROOT}"
    mkdir -p "${ROOT}/scripts" "${ROOT}/docs/acceptance"
    cp -R "${REPO_ROOT}/scripts/accept" "${REPO_ROOT}/scripts/lib" "${ROOT}/scripts/"
    cp "${REPO_ROOT}/Cargo.toml" "${ROOT}/"
    cp "${REPO_ROOT}/${RECORD}" "${ROOT}/${RECORD}"
    local crate
    for crate in core http routes; do
        mkdir -p "${ROOT}/crates/${crate}"
        cp -R "${REPO_ROOT}/crates/${crate}/src" "${REPO_ROOT}/crates/${crate}/Cargo.toml" "${ROOT}/crates/${crate}/"
    done
}

# 呼ばれたら記録を残して失敗する cargo。--static が cargo を使わないことを確かめる。
mkdir "${TMP}/bin"
printf '#!/bin/sh\necho "$*" >>"%s/cargo-called"\nexit 1\n' "${TMP}" >"${TMP}/bin/cargo"
chmod +x "${TMP}/bin/cargo"

# 検査を流し、出力を OUTPUT、終了コードを STATUS に入れる。
run_audit() {
    STATUS=0
    OUTPUT="$(TMPDIR="${TMP}" PATH="${TMP}/bin:${PATH}" CORE_AUDIT_AWK="${AWK}" \
        bash "${ROOT}/scripts/accept/core-deps-unsafe-audit.sh" --static 2>&1)" || STATUS=$?
}

# 引数: $1 説明、$2 出力に含まれるべき文字列
expect_pass() {
    run_audit
    if [ "${STATUS}" -eq 0 ] && [[ "${OUTPUT}" == *"$2"* ]]; then
        pass "[${AWK_NAME}] $1"
    else
        fail "[${AWK_NAME}] $1（終了コード ${STATUS}、期待: '$2'）
${OUTPUT}"
    fi
}

# 引数: $1 説明、$2 FAIL すべき基準、$3 その詳細に含まれるべき文字列。ほかの基準が落ちても失敗とみなす。
expect_fail() {
    local fails
    run_audit
    fails="$(grep '^\[FAIL\]' <<<"${OUTPUT}" || true)"
    if [ "${STATUS}" -eq 1 ] && [ "$(grep -c . <<<"${fails}")" -eq 1 ] &&
        [[ "${fails}" == "[FAIL] $2"* ]] && [[ "${OUTPUT}" == *"$3"* ]]; then
        pass "[${AWK_NAME}] $1"
    else
        fail "[${AWK_NAME}] $1（終了コード ${STATUS}、期待: '$2' だけが FAIL・'$3' を含む）
${OUTPUT}"
    fi
}

# ファイル（$1）の、パターン（$2）に最初に一致する行の後（$3 = after）か前（before）に $4 を挿す。
# 一致しなければ注入できていないので、全体を失敗させる。
inject() {
    local file="${ROOT}/$1" line
    line="$(grep -nE -m1 -- "$2" "${file}" | cut -d: -f1 || true)"
    if [ -z "${line}" ]; then
        echo "エラー: 注入先が見つからない: $1 の $2" >&2
        exit 1
    fi
    if [ "$3" = before ]; then line=$((line - 1)); fi
    {
        head -n "${line}" "${file}"
        printf '%s\n' "$4"
        tail -n "+$((line + 1))" "${file}"
    } >"${TMP}/injected"
    cp "${TMP}/injected" "${file}"
}

# 製品コードの行数を、出力の「製品コード N 行」から取る。
measured_loc() {
    run_audit
    sed -n 's/^\[[A-Z]*\] D: .*製品コード \([0-9]*\) 行.*/\1/p' <<<"${OUTPUT}"
}

set_limit() {
    sed "s/^core-loc-limit: .*/core-loc-limit: $1/" "${ROOT}/${RECORD}" >"${TMP}/record"
    cp "${TMP}/record" "${ROOT}/${RECORD}"
}

# 関数 $1 の本体の先頭の行（署名の次の `{` だけの行か、署名の行末が `{`）の後に $2 を挿す。
inject_body() {
    local file="${ROOT}/${SERVER}" line
    # shellcheck disable=SC2016
    line="$("${AWK}" -v name="$1" '
        !found && index($0, "fn " name "(") + index($0, "fn " name "<") { found = 1 }
        found && /\{[ \t]*$/ { print FNR; exit }
    ' "${file}")"
    if [[ -z "${line}" ]]; then
        echo "inject_body: 関数 $1 の本体の開始行が ${SERVER} に見つからない" >&2
        exit 1
    fi
    {
        head -n "${line}" "${file}"
        printf '%s\n' "$2"
        tail -n "+$((line + 1))" "${file}"
    } >"${TMP}/injected"
    cp "${TMP}/injected" "${file}"
}

run_cases() {
    local base fn

    echo "===== [${AWK_NAME}] 違反なし ====="
    reset_tree
    expect_pass "実物はそのまま通る" "結果: FAIL なし"

    echo "===== [${AWK_NAME}] B: unsafe ====="
    inject "${ROUTES}" '^mod pattern;' after 'fn injected() { unsafe { core::hint::unreachable_unchecked() } }'
    expect_fail "根拠の無い unsafe" "B: unsafe" "${ROUTES}"

    echo "===== [${AWK_NAME}] D: 行数 ====="
    reset_tree
    base="$(measured_loc)"
    set_limit "${base}"
    expect_pass "上限ちょうどは通る" "製品コード ${base} 行"
    inject "${ROUTES}" '^mod pattern;' after 'const INJECTED: u8 = 0;'
    expect_fail "上限を 1 行超える" "D: コア実質コード行数" "記録した上限 ${base} 行を超えた"

    reset_tree
    set_limit "${base}"
    inject "${ROUTES}" '^mod pattern;' after '#[cfg(test)]
mod injected_tests {
    const TEXT: &str = "GET / HTTP/1.1\r\n\
GET /b",
    "x";

    fn helper() {}
}
#[cfg(test)]
const INJECTED: u8 = 0;

// コメント'
    expect_pass "試験用の項目・空行・コメントは数えない" "製品コード ${base} 行"

    # 試験用の欄・match の腕の直後の製品コードまで読み飛ばさないこと。
    inject "${ROUTES}" '^mod pattern;' after 'struct Injected {
    #[cfg(test)]
    only_test: u8,
    product: u8,
}'
    expect_fail "試験用の欄の後の製品コードは数える" "D: コア実質コード行数" "製品コード $((base + 3)) 行"

    reset_tree
    set_limit "${base}"
    inject "${ROUTES}" '^mod pattern;' after '#[cfg(test)]
mod injected;'
    printf 'const A: u8 = 0;\nconst B: u8 = 0;\n' >"${ROOT}/crates/routes/src/injected.rs"
    expect_pass "試験専用のファイルは数えない" "製品コード ${base} 行"
    inject "${ROUTES}" '^mod pattern;' after '#[cfg(any(test, feature = "x"))]
const INJECTED: u8 = 0;'
    expect_fail "製品でも有効になる cfg は数える" "D: コア実質コード行数" "製品コード $((base + 2)) 行"

    reset_tree
    set_limit "多い"
    expect_fail "上限が数値でない" "D: コア実質コード行数" "上限の記録"
    reset_tree
    echo 'core-loc-limit: 999999' >>"${ROOT}/${RECORD}"
    expect_fail "上限が 2 行ある" "D: コア実質コード行数" "上限の記録"
    rm "${ROOT}/${RECORD}"
    expect_fail "記録が無い" "D: コア実質コード行数" "上限の記録"
    reset_tree
    printf '#[cfg(test)]\nmod unterminated {\n' >>"${ROOT}/${ROUTES}"
    expect_fail "試験用の項目の終わりが分からない" "D: コア実質コード行数" "終わりを判定できない"

    echo "===== [${AWK_NAME}] E: 拡張点とコアループ ====="
    for fn in run run_until run_loop_with handle_connection handle_connection_with_peer_addr handle_connection_with_permit before_timer read_next_request without_write_cap for_error body_timeout write_streaming_response; do
        reset_tree
        inject_body "${fn}" '        #[cfg(feature = "websocket")]'
        expect_fail "${fn} の中の feature 分岐" "E: コアループの feature 非分岐" '#[cfg(feature = "websocket")]'
    done
    reset_tree
    inject_body run_loop_with '        if cfg!(all(unix, feature = "websocket")) {}'
    expect_fail "cfg! と all の形" "E: コアループの feature 非分岐" 'cfg!(all(unix, feature = "websocket"))'
    reset_tree
    inject "${SERVER}" 'async fn handle_connection_with_permit' before '#[cfg(not(feature = "websocket"))]
#[allow(
    clippy::too_many_lines
)]
// コメント'
    expect_fail "関数の直前の feature 分岐" "E: コアループの feature 非分岐" '#[cfg(not(feature = "websocket"))]'
    reset_tree
    inject_body run_loop_with '        // #[cfg(feature = "websocket")]'
    expect_pass "コメント中の言及は見ない" "結果: FAIL なし"
    reset_tree
    sed 's/async fn run_loop_with/async fn renamed_loop/' "${ROOT}/${SERVER}" >"${TMP}/injected"
    cp "${TMP}/injected" "${ROOT}/${SERVER}"
    expect_fail "対象の関数が無い" "E: コアループの feature 非分岐" "計測不能: run_loop_with"
    reset_tree
    sed 's/trait RequestGate/trait RenamedGate/' "${ROOT}/crates/core/src/extension.rs" >"${TMP}/injected"
    cp "${TMP}/injected" "${ROOT}/crates/core/src/extension.rs"
    expect_fail "拡張点の trait が無い" "E: 3拡張点 trait 定義" "RequestGate"

    echo "===== [${AWK_NAME}] F: プラグイン非依存 ====="
    reset_tree
    inject "${HTTP_TOML}" '^\[dependencies\]' after 'fandhe-backend-plugin-cors = { workspace = true }'
    expect_fail "依存の表の plugin" "F: プラグイン非依存" "fandhe-backend-plugin-cors"
    reset_tree
    printf '\n[target."cfg(unix)".dependencies.renamed] # 改名\npackage = "fandhe-backend-plugin-cors"\n' >>"${ROOT}/${HTTP_TOML}"
    expect_fail "target 別の表と改名" "F: プラグイン非依存" 'package = "fandhe-backend-plugin-cors"'
    reset_tree
    inject "${HTTP_TOML}" '^\[dependencies\]' after '# plugin-cors はここに足さない
injected = "1" # plugin-cors'
    expect_pass "コメント中の plugin は見ない" "結果: FAIL なし"
    inject "${ROUTES}" '^mod pattern;' after 'use fandhe_backend_plugin_cors::Cors;'
    expect_fail "ソースの plugin" "F: プラグイン非依存" "fandhe_backend_plugin_cors"
}

# 導入済みの awk をすべて試す。macOS の /usr/bin/awk と Linux の mawk・gawk を想定する。
for AWK in awk gawk mawk; do
    command -v "${AWK}" >/dev/null 2>&1 || {
        echo "情報: ${AWK} が無いため省く"
        continue
    }
    AWK_NAME="${AWK}"
    run_cases
done

echo "===== awk の失敗 ====="
reset_tree
AWK="${TMP}/bin/broken-awk"
AWK_NAME="broken"
printf '#!/bin/sh\necho "illegal statement" >&2\nexit 2\n' >"${AWK}"
chmod +x "${AWK}"
run_audit
if [ "${STATUS}" -eq 1 ] && [ "$(grep -c '^\[FAIL\].*awk が失敗し計測不能: illegal statement' <<<"${OUTPUT}")" -eq 3 ]; then
    pass "awk の失敗は D・E・F の FAIL になり、理由が表示される"
else
    fail "awk の失敗の扱い（終了コード ${STATUS}）
${OUTPUT}"
fi

echo "===== 引数と cargo ====="
STATUS=0
bash "${ROOT}/scripts/accept/core-deps-unsafe-audit.sh" --unknown >/dev/null 2>&1 || STATUS=$?
if [ "${STATUS}" -eq 2 ]; then pass "不明な引数は終了コード 2"; else fail "不明な引数の終了コードが ${STATUS}"; fi
if [ ! -e "${TMP}/cargo-called" ]; then
    pass "--static は cargo を呼ばない"
else
    fail "--static が cargo を呼んだ: $(cat "${TMP}/cargo-called")"
fi

echo ""
echo "結果: PASS ${PASS_COUNT} 件 / FAIL ${FAIL_COUNT} 件"
[ "${FAIL_COUNT}" -eq 0 ]

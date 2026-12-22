#!/usr/bin/env bash
# regression-injection-verify.sh（#238、NFR-8 注入リグレッション検知ハーネス）の
# セルフテスト。
#
# `--gate-cmd` にスタブ（`fixtures/regression-injection/stub-gate.sh`）を注入して
# cargo・実クレートビルドに非依存で判定ロジック（検知率集計・閾値判定・タイムアウト
# 扱い・パッチ適用失敗とコンパイル失敗のフェイルクローズ）と `--check-apply` を検証する（third-party-verify.sh 系の
# セルフテスト方針・`run-ai-autonomy-accept-tests.sh` の隔離フィクスチャ方式を踏襲）。
#
# 実際の cargo ゲートを使った実測（本番計測）は
# `bash scripts/regression-injection-verify.sh` を直接実行して行う。本スクリプトの
# green はあくまで「集計ロジックが正しい」ことの保証であり、NFR-8 の実測検知率とは
# 別物である（advisor 指摘: 自己テストの green を実測の代わりにしない）。
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
HARNESS="${SCRIPTS_DIR}/regression-injection-verify.sh"
FIXTURES_DIR="${SCRIPT_DIR}/fixtures/regression-injection"
STUB_GATE="${FIXTURES_DIR}/stub-gate.sh"

PASS_COUNT=0
FAIL_COUNT=0

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

# haystack に needle が固定文字列として含まれるかを判定する（#511/#514: パイプ経由の
# grep -q 判定は set -euo pipefail 下で SIGPIPE/EPIPE により誤 FAIL・誤 pass を招くため
# bash 組み込みパターンマッチを使う。needle は必ずダブルクォートで囲み glob メタ文字を
# 文字どおりに扱わせる）。
assert_contains() {
    local desc="$1" haystack="$2" needle="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        pass "${desc}"
    else
        fail "${desc}（\"${needle}\" が出力に含まれません）"
    fi
}

# 共有 CARGO_TARGET_DIR 引数はセルフテストでは未使用（cargo を呼ばないため）だが、
# 未指定時に harness が `mktemp -d` で自動生成したディレクトリを毎回残さないよう、
# セルフテスト側でも明示的に指定して掃除する。
TARGET_DIR_STUB="$(mktemp -d)"
# `--check-apply` 用に、その場で組み立てるパッチ置き場（空・1 本だけ当たらない）。
PATCHES_TMP="$(mktemp -d)"
trap 'rm -rf "${TARGET_DIR_STUB}" "${PATCHES_TMP}"' EXIT

run_harness() {
    # 呼び出し元がすでに `set -e` の外側にいる前提で、戻り値は呼び出し元が拾う。
    bash "${HARNESS}" --patches-dir "$1" --gate-cmd "${STUB_GATE}" --target-dir "${TARGET_DIR_STUB}"
}

# ケース 1: 全 12 件検知 → 検知率 100% で exit 0、metric 行が pass=12 total=12
out1="$(run_harness "${FIXTURES_DIR}/patches-ok" 2>&1)"
rc1=$?
if [ "${rc1}" -eq 0 ]; then
    pass "全件検知（12/12）は exit 0"
else
    fail "全件検知（12/12）が非 0 終了しました（rc=${rc1}）: ${out1}"
fi
assert_contains "全件検知時の metric 行" "${out1}" "metric=injection_detection_rate pass=12 fail=0 pending=0 total=12"

# ケース 2: 1 件検知漏れ（11/12 ≒ 91%）→ 90% 以上のため exit 0
out2="$(STUB_MISS_IDS="R-05" run_harness "${FIXTURES_DIR}/patches-one-missed" 2>&1)"
rc2=$?
if [ "${rc2}" -eq 0 ]; then
    pass "1 件検知漏れ（11/12=91%）は exit 0（閾値 90% 以上）"
else
    fail "1 件検知漏れが非 0 終了しました（rc=${rc2}）: ${out2}"
fi
assert_contains "1 件検知漏れの metric 行" "${out2}" "metric=injection_detection_rate pass=11 fail=1 pending=0 total=12"

# ケース 3: 2 件検知漏れ（10/12 ≒ 83%）→ 90% 未満のため非 0
out3="$(STUB_MISS_IDS="R-05 R-09" run_harness "${FIXTURES_DIR}/patches-two-missed" 2>&1)"
rc3=$?
if [ "${rc3}" -ne 0 ]; then
    pass "2 件検知漏れ（10/12=83%）は非 0 終了（閾値未達）"
else
    fail "2 件検知漏れが exit 0 になりました（フェイルクローズ違反）"
fi
assert_contains "2 件検知漏れの metric 行" "${out3}" "metric=injection_detection_rate pass=10 fail=2 pending=0 total=12"

# ケース 4: タイムアウトは検知として扱われる（timeout 短縮のため小さな上限を注入）
out4="$(STUB_TIMEOUT_IDS="R-01" REGRESSION_INJECTION_TIMEOUT=2 run_harness "${FIXTURES_DIR}/patches-ok" 2>&1)"
rc4=$?
if [ "${rc4}" -eq 0 ]; then
    pass "タイムアウトケースを含んでも他全件検知なら exit 0"
else
    fail "タイムアウトケースを含む全件検知が非 0 終了しました（rc=${rc4}）: ${out4}"
fi
assert_contains "タイムアウトが timeout チャンネルとして記録される" "${out4}" "R-01: DETECTED（timeout）"

# ケース 5: パッチ適用不能ケースを含む場合はフェイルクローズ（検知率が閾値以上でも非 0）
out5="$(run_harness "${FIXTURES_DIR}/patches-bad-apply" 2>&1)"
rc5=$?
if [ "${rc5}" -ne 0 ]; then
    pass "パッチ適用不能ケースを含む場合は非 0 終了（フェイルクローズ）"
else
    fail "パッチ適用不能ケースを含むのに exit 0 になりました"
fi
assert_contains "パッチ適用不能ケースのエラーメッセージ" "${out5}" "パッチが適用できません"

# ケース 6: パッチディレクトリが存在しない場合は使用方法エラー（exit 2）
bash "${HARNESS}" --patches-dir "${FIXTURES_DIR}/does-not-exist" --gate-cmd "${STUB_GATE}" >/dev/null 2>&1
rc6=$?
if [ "${rc6}" -eq 2 ]; then
    pass "パッチディレクトリ不在は exit 2"
else
    fail "パッチディレクトリ不在の終了コードが想定外です（rc=${rc6}）"
fi

# ケース 7: 当てた後にコンパイルできないケースは検知に数えず、非 0 終了
out7="$(STUB_BUILD_FAIL_IDS="R-03" run_harness "${FIXTURES_DIR}/patches-ok" 2>&1)"
rc7=$?
if [ "${rc7}" -eq 1 ]; then
    pass "コンパイル失敗のケースを含む場合は exit 1"
else
    fail "コンパイル失敗のケースを含む場合の終了コードが想定外です（rc=${rc7}）"
fi
assert_contains "コンパイル失敗は ERROR として記録される" "${out7}" "R-03: ERROR（build-failed）"
assert_contains "コンパイル失敗は検知数に入らない" "${out7}" "pass=11 fail=0 pending=0 total=12"

# ケース 8: --check-apply は全パッチが当たれば exit 0
out8="$(bash "${HARNESS}" --check-apply --patches-dir "${FIXTURES_DIR}/patches-ok" 2>&1)"
rc8=$?
if [ "${rc8}" -eq 0 ]; then
    pass "--check-apply: 全パッチが当たれば exit 0"
else
    fail "--check-apply: 全パッチが当たるのに非 0 終了しました（rc=${rc8}）: ${out8}"
fi
assert_contains "--check-apply: 調べた本数を出す" "${out8}" "[PASS] 注入パッチ 12 本"

# ケース 9: --check-apply は、12 本のうち 1 本だけ当たらない場合も exit 1 で、直し方を示す
mkdir "${PATCHES_TMP}/one-bad" "${PATCHES_TMP}/empty"
cp "${FIXTURES_DIR}/patches-ok"/R-*.diff "${PATCHES_TMP}/one-bad/"
cp "${FIXTURES_DIR}/patches-bad-apply/R-01.diff" "${PATCHES_TMP}/one-bad/R-05.diff"
out9="$(bash "${HARNESS}" --check-apply --patches-dir "${PATCHES_TMP}/one-bad" 2>&1)"
rc9=$?
if [ "${rc9}" -eq 1 ]; then
    pass "--check-apply: 1 本でも当たらなければ exit 1"
else
    fail "--check-apply: 1 本当たらない場合の終了コードが想定外です（rc=${rc9}）"
fi
assert_contains "--check-apply: 当たらないケースの ID を出す" "${out9}" "[ERROR] R-05:"
assert_contains "--check-apply: 直し方を出す" "${out9}" "直し方:"

# ケース 10: --check-apply はパッチが 0 本なら exit 2
bash "${HARNESS}" --check-apply --patches-dir "${PATCHES_TMP}/empty" >/dev/null 2>&1
rc10=$?
if [ "${rc10}" -eq 2 ]; then
    pass "--check-apply: パッチ 0 本は exit 2"
else
    fail "--check-apply: パッチ 0 本の終了コードが想定外です（rc=${rc10}）"
fi

# ケース 11: 作業ツリーを調べる --check-apply と、起点を選ぶ --base-rev は併用できない
bash "${HARNESS}" --check-apply --base-rev HEAD --patches-dir "${FIXTURES_DIR}/patches-ok" >/dev/null 2>&1
rc11=$?
if [ "${rc11}" -eq 2 ]; then
    pass "--check-apply と --base-rev の併用は exit 2"
else
    fail "--check-apply と --base-rev の併用の終了コードが想定外です（rc=${rc11}）"
fi

# ケース 12〜15: 既定のゲートを偽の cargo で流し、ビルドの確認と検知の区別を確かめる。
# パッチは新しいファイルを足すだけなので、対象クレートのコードが変わっても当たる。
FAKE_BIN="${PATCHES_TMP}/bin"
FAKE_PATCHES="${PATCHES_TMP}/fake-core"
mkdir "${FAKE_BIN}" "${FAKE_PATCHES}"
ln -s "${FIXTURES_DIR}/fake-cargo.sh" "${FAKE_BIN}/cargo"
ln -s "${FIXTURES_DIR}/fake-cargo.sh" "${FAKE_BIN}/cargo-nextest"
cat >"${FAKE_PATCHES}/R-01.diff" <<'EOF'
diff --git a/crates/core/injection-self-test.txt b/crates/core/injection-self-test.txt
new file mode 100644
--- /dev/null
+++ b/crates/core/injection-self-test.txt
@@ -0,0 +1 @@
+self-test
EOF

run_fake_cargo() {
    PATH="${FAKE_BIN}:${PATH}" REGRESSION_INJECTION_TIMEOUT=2 \
        bash "${HARNESS}" --patches-dir "${FAKE_PATCHES}" --target-dir "${TARGET_DIR_STUB}" 2>&1
}

out12="$(FAKE_CARGO_HANG="nextest run --profile ci --no-run --all-features" run_fake_cargo)"
rc12=$?
if [ "${rc12}" -eq 1 ]; then
    pass "試験のビルドの時間切れは exit 1"
else
    fail "試験のビルドの時間切れの終了コードが想定外です（rc=${rc12}）"
fi
assert_contains "試験のビルドの時間切れは検知ではなく ERROR" "${out12}" "R-01: ERROR（build-failed）"

out13="$(FAKE_CARGO_FAIL="nextest run --profile ci --no-run --no-default-features" run_fake_cargo)"
assert_contains "core は無効構成のビルドの失敗も ERROR" "${out13}" "R-01: ERROR（build-failed）"

out14="$(FAKE_CARGO_FAIL="nextest run --profile ci --all-features" run_fake_cargo)"
assert_contains "ビルドが通った後の試験の失敗は検知" "${out14}" "R-01: DETECTED（nextest）"

out15="$(FAKE_CARGO_HANG="nextest run --profile ci --all-features" run_fake_cargo)"
assert_contains "ビルドが通った後の試験の時間切れは検知" "${out15}" "R-01: DETECTED（timeout）"

# ケース 16: 相対の --patches-dir を、リポジトリのルート以外から渡せる
out16="$(cd "${FIXTURES_DIR}" && bash "${HARNESS}" --check-apply --patches-dir patches-ok 2>&1)"
rc16=$?
if [ "${rc16}" -eq 0 ]; then
    pass "--check-apply: 相対の --patches-dir をルート以外から渡せる"
else
    fail "--check-apply: 相対の --patches-dir が非 0 終了しました（rc=${rc16}）: ${out16}"
fi

# ケース 17: 既定の置き場では、R-01〜R-12 の 1 本が無いだけで exit 1（使い捨ての写しで確かめる）
COPY_ROOT="${PATCHES_TMP}/copy"
COPY_PATCHES="${COPY_ROOT}/docs/reports/nfr8-injection-patches"
mkdir -p "${COPY_ROOT}/scripts" "${COPY_PATCHES}"
cp "${HARNESS}" "${COPY_ROOT}/scripts/"
cp "${SCRIPTS_DIR}/../README.md" "${COPY_ROOT}/"
cp "${FIXTURES_DIR}/patches-ok"/R-*.diff "${COPY_PATCHES}/"
bash "${COPY_ROOT}/scripts/regression-injection-verify.sh" --check-apply >/dev/null 2>&1
rc17a=$?
rm "${COPY_PATCHES}/R-07.diff"
out17="$(bash "${COPY_ROOT}/scripts/regression-injection-verify.sh" --check-apply 2>&1)"
rc17=$?
if [ "${rc17a}" -eq 0 ] && [ "${rc17}" -eq 1 ]; then
    pass "--check-apply: 既定の置き場は 12 本そろえば exit 0、1 本欠ければ exit 1"
else
    fail "--check-apply: 既定の置き場の終了コードが想定外です（12 本: ${rc17a}、11 本: ${rc17}）"
fi
assert_contains "--check-apply: 欠けたケースの ID を出す" "${out17}" "[ERROR] R-07: パッチがありません"

# ケース 18: 対象クレートを特定できないパッチは、何も流していないため検知に数えない
cat >"${FAKE_PATCHES}/R-01.diff" <<'EOF'
diff --git a/no-such-crate/injection-self-test.txt b/no-such-crate/injection-self-test.txt
new file mode 100644
--- /dev/null
+++ b/no-such-crate/injection-self-test.txt
@@ -0,0 +1 @@
+self-test
EOF
out18="$(run_fake_cargo)"
assert_contains "対象クレートを特定できないパッチは ERROR" "${out18}" "R-01: ERROR（build-failed）"

echo "---------------------------------------------------"
echo "PASS=${PASS_COUNT} FAIL=${FAIL_COUNT}"
if [ "${FAIL_COUNT}" -gt 0 ]; then
    exit 1
fi
exit 0

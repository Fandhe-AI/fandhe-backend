#!/usr/bin/env bash
# benches/bench-reject.sh の組み立て・ガードのセルフテスト（イシュー #1086）。
# - 組み立て: スタブ入力（計測なし）から result.json を作り、スキーマ検証と値を確かめる
# - ガード: 不正な設定がビルド・計測の前に exit 2 で止まること
# ci.yml の unsafe-triage ジョブから呼ばれる。実行: bash scripts/tests/run-bench-reject-tests.sh
# 前提: jq。スキーマ検証は python3 + jsonschema がある場合だけ行い、無ければ SKIP を表示する。

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="${ROOT}/benches/bench-reject.sh"
VAL="${ROOT}/benches/validate-result.sh"
PASS=0
FAIL=0
SKIP=0
ok() { PASS=$((PASS + 1)); echo "PASS: $1"; }
ng() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }
skip() { SKIP=$((SKIP + 1)); echo "SKIP: $1"; }
expect_rc() { if [[ "$2" -eq "$1" ]]; then ok "$3"; else ng "$3 (rc=$2)"; fi; }

command -v jq >/dev/null 2>&1 || { echo "jq が必要" >&2; exit 2; }
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

# スキーマ検証の可否を 1 度だけ調べる（既存の妥当な例で exit 2 になるか）。
CAN_VALIDATE=1
bash "${VAL}" "${ROOT}/benches/schema/examples/v1/full-saturated.json" >/dev/null 2>&1
[[ $? -eq 2 ]] && CAN_VALIDATE=0

ZERO="$(printf '0%.0s' $(seq 1 64))"
# mk_input <mode>: sat | unsat | nocpu | denom_unsat
mk_input() {
  jq -n --arg mode "$1" --arg zero "${ZERO}" '
    def raw($k): [{path: "raw/\($k)/run-64-1.json", sha256: $zero, bytes: 100}];
    def pts($k; $base; $srv; $lg; $cpu; $nerr):
      [64, 128, 256] | to_entries | map({
        connections: .value,
        rps: ($base * ([0.8, 0.99, 1.0][.key])),
        cpu_per_req_us: $cpu, server_cpu_pct: $srv, loadgen_cpu_pct: $lg,
        non_2xx: $nerr, conn_errors: 0, raw: raw($k)});
    ($mode == "nocpu") as $nocpu
    | ($mode == "unsat") as $unsat
    | (if $nocpu then null elif $mode == "edge_srv" then 94.999 else 97 end) as $srv
    | (if $nocpu then null elif $mode == "edge_lg" then 69.996 else 40 end) as $lg
    | (if $nocpu then null else 8.2 end) as $cpu
    | (if $unsat then 50 else $srv end) as $srv2
    | {meta: {
        run_id: "20261212T000000Z-0123456789ab-reject", started_at: "2026-12-12T00:00:00Z",
        finished_at: "2026-12-12T00:10:00Z", commit_sha: "0123456789abcdef0123456789abcdef01234567", dirty: false,
        load_tool_version: "0.0.0+0123456789ab",
        environment: {kernel: "6.8.0-stub", microcode: {unavailable: {reason: "stub"}}, cpu_model: "stub", governor: "performance",
                      turbo: {unavailable: {reason: "stub"}}, cstate: {unavailable: {reason: "stub"}}, smt: "off", irq_time_accounting: "CONFIG_IRQ_TIME_ACCOUNTING=y; tsc=noirqtime: なし",
                      nic: {unavailable: {reason: "stub"}}, numa: {unavailable: {reason: "stub"}}, rustc: "rustc stub",
                      sysctl: {}, tool_versions: {jq: "jq-stub"}},
        target: {name: "reject-bench", kind: "fandhe", version: "0.0.0-stub", source: "stub",
                 lockfile: {path: "benches/reject/Cargo.lock", sha256: $zero},
                 build: {profile: "release", lto: "fat", codegen_units: 1, opt_level: "3", panic: "unwind", rustflags: "", target_triple: "x"},
                 features: [], limits: {max_body_bytes: 1048576},
                 limits_golden: {status: "not_applicable", reason: "stub"},
                 response_headers: {date: true, content_type: "text/plain"}},
        args: {connections_sweep: "64 128 256", runs: 3, duration_s: 15, cpu_method: "stub", topology: "single_host"},
        runs: 3, duration_s: 15, warmup_s: 5,
        thresholds: {server_cpu_pct: 95, rps_growth_pct: 2, loadgen_cpu_pct: 70},
        server_cpu_reason: (if $nocpu then "取得不可（stub）" else null end),
        loadgen_cpu_reason: (if $nocpu then "取得不可（stub）" else null end)},
      groups: (
        [{key: "healthy.keep_alive", metric: "M1", path: "healthy", lifetime: "keep_alive",
          points: pts("healthy.keep_alive"; 486000; (if $mode == "denom_unsat" then 50 else $srv2 end); $lg; $cpu; 0)},
         {key: "healthy.reconnect_each", metric: "M1", path: "healthy", lifetime: "reconnect_each",
          points: pts("healthy.reconnect_each"; 30000; $srv; $lg; $cpu; 0)}]
        + ([["gate_401", "keep_alive", 520000], ["gate_403", "keep_alive", 530000], ["gate_429", "keep_alive", 510000],
            ["not_found_404", "keep_alive", 500000], ["payload_too_large_413", "reconnect_each", 33000],
            ["malformed_400", "reconnect_each", 35000]]
           | map({key: .[0], metric: "M5", path: .[0], lifetime: .[1], healthy_key: "healthy.\(.[1])",
                  points: pts(.[0]; .[2]; $srv2; $lg; $cpu; 0)})))}'
}

run_assemble() { # <mode> <outdir>
  mk_input "$1" >"${TMP}/in-$1.json" && bash "${SCRIPT}" --assemble "${TMP}/in-$1.json" "$2" >"${TMP}/log-$1.txt" 2>&1
}

# (a) 全経路飽和
run_assemble sat "${TMP}/sat"; rc=$?
expect_rc 0 "${rc}" "assemble sat: exit 0"
if [[ ${CAN_VALIDATE} -eq 1 ]]; then
  bash "${VAL}" "${TMP}/sat/result.json" >/dev/null 2>&1; expect_rc 0 $? "sat: スキーマ検証"
else skip "sat: スキーマ検証（jsonschema なし）"; fi
n="$(jq '[.cases[] | select(.metric == "M5" and .result != null)] | length' "${TMP}/sat/result.json")"
[[ "${n}" == "6" ]] && ok "sat: M5 が 6 件で result 非 null" || ng "sat: M5 result 件数 ${n}"
r="$(jq '.cases[] | select(.id == "m5-reject-bench-gate-401") | .result.ratio_vs_healthy' "${TMP}/sat/result.json")"
[[ "${r}" == "1.07" ]] && ok "sat: gate_401 の比 = 520000/486000 = 1.07" || ng "sat: gate_401 の比 ${r}"
jq -e '.harness.args.ratio_reference_saturated_all == true' "${TMP}/sat/result.json" >/dev/null && ok "sat: 分母は全て飽和" || ng "sat: ratio_reference_saturated_all"
grep -q 'gate_401' "${TMP}/sat/report.md" && ok "sat: report.md に経路が出る" || ng "sat: report.md"

# (a2) 境界値: met は出力する丸め後の値から計算する（出力値から再計算した結果と一致する）
run_assemble edge_srv "${TMP}/edge_srv"; expect_rc 0 $? "edge_srv: assemble"
jq -e '[.cases[] | select(.metric == "M5") | .saturation.conditions.server_cpu] | all(.value == 95 and .met == true)' "${TMP}/edge_srv/result.json" >/dev/null \
  && ok "94.999 は value=95 かつ met=true（丸め後の値で判定）" || ng "94.999 の境界で value と met が食い違う"
run_assemble edge_lg "${TMP}/edge_lg"; expect_rc 0 $? "edge_lg: assemble"
jq -e '[.cases[] | select(.metric == "M5") | .saturation.conditions.loadgen_cpu] | all(.value == 70 and .met == false)' "${TMP}/edge_lg/result.json" >/dev/null \
  && ok "69.996 は value=70 かつ met=false（lt は丸め後の値で判定）" || ng "69.996 の境界で value と met が食い違う"
if [[ ${CAN_VALIDATE} -eq 1 ]]; then
  bash "${VAL}" "${TMP}/edge_srv/result.json" "${TMP}/edge_lg/result.json" >/dev/null 2>&1; expect_rc 0 $? "境界値の結果 JSON がスキーマ・意味検査に適合する"
else skip "境界値: スキーマ検証（jsonschema なし）"; fi

# (b) 未飽和（サーバ CPU 不足）
run_assemble unsat "${TMP}/unsat"; rc=$?
expect_rc 0 "${rc}" "assemble unsat: exit 0"
if [[ ${CAN_VALIDATE} -eq 1 ]]; then
  bash "${VAL}" "${TMP}/unsat/result.json" >/dev/null 2>&1; expect_rc 0 $? "unsat: スキーマ検証"
else skip "unsat: スキーマ検証（jsonschema なし）"; fi
jq -e '[.cases[] | select(.metric == "M5")] | all(.saturation.status == "unsaturated" and .result == null and (.saturation.unsaturated_reasons | index("server_cpu")))' \
  "${TMP}/unsat/result.json" >/dev/null && ok "unsat: M5 全件が unsaturated・result null・理由に server_cpu" || ng "unsat: 未飽和の形"
jq -e '[.paths[] | select(.metric == "M5")] | all(.rps > 0 and .cpu_per_request_us != null and .ratio_vs_healthy_rps != null and .saturated == false)' \
  "${TMP}/unsat/summary.json" >/dev/null && ok "unsat: summary に rps・CPU/req・比が参考値として残る" || ng "unsat: summary"

# (c) CPU 取得不可（macOS 相当）
run_assemble nocpu "${TMP}/nocpu"; rc=$?
expect_rc 0 "${rc}" "assemble nocpu: exit 0"
if [[ ${CAN_VALIDATE} -eq 1 ]]; then
  bash "${VAL}" "${TMP}/nocpu/result.json" >/dev/null 2>&1; expect_rc 0 $? "nocpu: スキーマ検証"
else skip "nocpu: スキーマ検証（jsonschema なし）"; fi
jq -e '[.paths[] | select(.metric == "M5")] | all(.rps > 0 and .cpu_per_request_us == null)' "${TMP}/nocpu/summary.json" >/dev/null \
  && ok "nocpu: RPS だけ出て CPU/req は null" || ng "nocpu: summary"

# (d) 正常側だけ未飽和
run_assemble denom_unsat "${TMP}/denom"; rc=$?
expect_rc 0 "${rc}" "assemble denom_unsat: exit 0"
jq -e '.harness.args.ratio_reference_saturated_all == false' "${TMP}/denom/result.json" >/dev/null \
  && ok "denom_unsat: ratio_reference_saturated_all=false" || ng "denom_unsat: フラグ"
jq -e '[.cases[] | select(.id == "m5-reject-bench-gate-401")][0].result != null' "${TMP}/denom/result.json" >/dev/null \
  && ok "denom_unsat: M5 側が飽和なら result は出る" || ng "denom_unsat: result"

# (e) ガード（ビルド前に exit 2）
guard() { # <名前> <env...>
  local name="$1"; shift
  env "$@" bash "${SCRIPT}" >"${TMP}/guard.txt" 2>&1; rc=$?
  expect_rc 2 "${rc}" "guard: ${name}"
  if grep -q "Compiling\|Finished" "${TMP}/guard.txt"; then ng "guard: ${name} がビルドまで進んだ"; fi
}
guard "TARGET_HOST が非 loopback" TARGET_HOST=10.0.0.1
guard "TARGET_HOST がホスト名" TARGET_HOST=localhost
guard "TARGET_URL 指定" TARGET_URL=http://example.com
guard "未知の PATHS" PATHS="gate_401 nope"
guard "CONNECTIONS_SWEEP が 1 点" CONNECTIONS_SWEEP="64"
guard "CONNECTIONS_SWEEP が上限超え" CONNECTIONS_SWEEP="64 99999"
guard "RUNS が 0" RUNS=0
guard "RUNS が非整数" RUNS=abc
guard "SERVER_CPUS が不正" SERVER_CPUS="a;b"

# (e1) 外部バイナリ指定（REJECT_*_BIN）のガード
printf '#!/bin/sh\n' >"${TMP}/fake-bin"; chmod +x "${TMP}/fake-bin"; ln -s "${TMP}/fake-bin" "${TMP}/fake-link"
guard "REJECT_*_BIN が SKIP_BUILD なし" REJECT_SERVER_BIN="${TMP}/fake-bin" REJECT_LOAD_BIN="${TMP}/fake-bin"
guard "REJECT_SERVER_BIN が相対パス" SKIP_BUILD=1 REJECT_SERVER_BIN=fake-bin REJECT_LOAD_BIN="${TMP}/fake-bin"
guard "REJECT_LOAD_BIN が symlink" SKIP_BUILD=1 REJECT_SERVER_BIN="${TMP}/fake-bin" REJECT_LOAD_BIN="${TMP}/fake-link"
guard "REJECT_LOAD_BIN だけ指定" SKIP_BUILD=1 REJECT_LOAD_BIN="${TMP}/fake-bin"
guard "REJECT_SERVER_BIN に .." SKIP_BUILD=1 REJECT_SERVER_BIN="${TMP}/../fake-bin" REJECT_LOAD_BIN="${TMP}/fake-bin"

# (e2) CPU リスト展開は重複を排除する（分母・ワーカー数を taskset の実 CPU 数と一致させる）
eval "$(sed -n '/^expand_cpus() {/,/^}/p;/^cpu_count() /p' "${SCRIPT}")"
for c in "2,2:1" "2-3,3:2" "0-2,5:4" "3,1,1-2:3"; do
  got="$(cpu_count "${c%%:*}")"
  [[ "${got}" == "${c##*:}" ]] && ok "cpu_count ${c%%:*} = ${got}" || ng "cpu_count ${c%%:*} (got ${got}, want ${c##*:})"
done

# (e3) softirq 計上の証拠の読み取り（fixture。常に 0 で返す）
# shellcheck source=../../benches/lib/irq-time-accounting.sh
source "${ROOT}/benches/lib/irq-time-accounting.sh"
IB="${TMP}/irq/boot"; IP="${TMP}/irq/proc"; mkdir -p "${IB}" "${IP}"
chk() { # <名前> <期待部分文字列> <出力>
  [[ "$3" == *"$2"* ]] && ok "irq: $1" || ng "irq: $1 (got '$3')"
}
printf 'CONFIG_X=y\nCONFIG_IRQ_TIME_ACCOUNTING=y\n' >"${IB}/config-6.1.0-t"
printf 'quiet splash\n' >"${IP}/cmdline"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"; rc=$?
expect_rc 0 "${rc}" "irq: rc"
chk "y + noirqtime なし" "CONFIG_IRQ_TIME_ACCOUNTING=y; tsc=noirqtime: なし" "${out}"
printf '# CONFIG_IRQ_TIME_ACCOUNTING is not set\n' >"${IB}/config-6.1.0-t"
printf 'quiet\0tsc=noirqtime\0' >"${IP}/cmdline"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"
chk "not set + noirqtime あり（NUL 区切り）" "not set）; tsc=noirqtime: あり" "${out}"
rm -f "${IB}/config-6.1.0-t"
printf 'CONFIG_IRQ_TIME_ACCOUNTING=y\n' | gzip >"${IP}/config.gz"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"
chk "config.gz へフォールバック" "CONFIG_IRQ_TIME_ACCOUNTING=y" "${out}"
out="$(irq_time_accounting_evidence '../x' "${IB}" "${IP}")"
chk "不正な release でも config.gz から読む" "CONFIG_IRQ_TIME_ACCOUNTING=y" "${out}"
rm -f "${IP}/cmdline"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"
chk "cmdline を読めなければ noirqtime は不明" "tsc=noirqtime: 不明（cmdline を読めない）" "${out}"
rm -f "${IP}/config.gz"
printf 'quiet\n' >"${IP}/cmdline"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"
chk "config を読めなければ config は不明" "CONFIG_IRQ_TIME_ACCOUNTING: 不明（config を読めない）; tsc=noirqtime: なし" "${out}"
rm -f "${IP}/cmdline"
out="$(irq_time_accounting_evidence 6.1.0-t "${IB}" "${IP}")"; rc=$?
[[ -z "${out}" && ${rc} -eq 0 ]] && ok "irq: 何も読めなければ空・rc 0" || ng "irq: 空のはず (got '${out}' rc=${rc})"

# (f) 構文
bash -n "${SCRIPT}" && ok "bash -n" || ng "bash -n"
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck -S warning "${SCRIPT}" "${ROOT}/benches/lib/irq-time-accounting.sh" "${BASH_SOURCE[0]}" >/dev/null 2>&1 && ok "shellcheck" || ng "shellcheck"
else skip "shellcheck なし"; fi

echo "結果: PASS=${PASS} FAIL=${FAIL} SKIP=${SKIP}"
[[ ${FAIL} -eq 0 ]]

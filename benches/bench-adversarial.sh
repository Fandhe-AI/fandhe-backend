#!/usr/bin/env bash
# bench-adversarial.sh: M4 敵対的負荷（slowloris・読まない pipelining・巨大ヘッダ・接続保持）の計測。
# - 前提: oha・jq・curl・python3。攻撃先は自分で起動する core-bench のみ（loopback のリテラル IP 限定）
# - 出力: ${OUT_DIR}/result.json（結果 JSON スキーマ v1）。PASS/FAIL 判定は持たない
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・ガード違反
# 詳細: benches/README.md「bench-adversarial.sh」節
set -euo pipefail

TARGET_PORT="${TARGET_PORT:-3002}"
USER_TARGET_URL="${TARGET_URL:-}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

CLIENT="${SCRIPT_DIR}/lib/adversarial_client.py"
ALL_PATTERNS="slowloris,unread_pipelining,huge_headers,connection_hold"

# loopback のリテラル IP（127.0.0.0/8 か ::1）以外は拒否する。無効化手段は設けない。
assert_loopback_host() {
    local host="$1" o
    if [ "${host}" = "::1" ]; then
        return 0
    fi
    if [[ "${host}" =~ ^127\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]]; then
        for o in "${BASH_REMATCH[@]:1}"; do
            if [ "$((10#${o}))" -gt 255 ]; then
                echo "エラー: TARGET_HOST=${host} は不正な IPv4 です" >&2
                return 2
            fi
        done
        return 0
    fi
    echo "エラー: TARGET_HOST は loopback のリテラル IP（127.0.0.0/8 か ::1）のみ許可します（現在: ${host}）" >&2
    return 2
}

host_for_url() { if [[ "$1" == *:* ]]; then printf '[%s]' "$1"; else printf '%s' "$1"; fi; }

# 試行ごとのサーバ起動・停止で使うグローバル
ADV_SERVER_PID=""
ADV_CLIENT_PID=""
ADV_SAMPLER_PID=""
ADV_OHA_PID=""
ADV_CT=""

adv_cleanup() {
    local p
    for p in "${ADV_OHA_PID}" "${ADV_CLIENT_PID}" "${ADV_SAMPLER_PID}" "${ADV_SERVER_PID}"; do
        if [ -n "${p}" ] && kill -0 "${p}" 2>/dev/null; then
            pkill -P "${p}" 2>/dev/null || true
            kill "${p}" 2>/dev/null || true
            wait "${p}" 2>/dev/null || true
        fi
    done
    ADV_OHA_PID=""; ADV_CLIENT_PID=""; ADV_SAMPLER_PID=""; ADV_SERVER_PID=""
}

rss_now_kib() {
    local pid="$1"
    if [ -r "/proc/${pid}/status" ]; then
        awk '/^VmRSS:/ {print $2}' "/proc/${pid}/status"
    else
        ps -o rss= -p "${pid}" 2>/dev/null | tr -d ' ' || true
    fi
}

rss_peak_kib() {
    local pid="$1" sample_file="$2" v=""
    if [ -r "/proc/${pid}/status" ]; then
        v="$(awk '/^VmHWM:/ {print $2}' "/proc/${pid}/status")"
    fi
    if [ -z "${v:-}" ]; then
        # /proc が読めない（macOS・サーバ終了後）場合はサンプリング値の最大で代替する
        v="$(sort -n "${sample_file}" 2>/dev/null | tail -1)"
    fi
    printf '%s' "${v}"
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}

# 被害者負荷。失敗時も {"error":...} を書き、呼び出し側を落とさない。
run_victim() {
    local out="$1" t0 t1
    t0="$(python3 -c 'import time;print(time.time())')"
    if ! oha -z "${VICTIM_SECS}s" -c "${VICTIM_CONNECTIONS}" \
        -t "${VICTIM_TIMEOUT}s" --no-tui --output-format json "${BASE_URL}/health" >"${out}.tmp" 2>/dev/null \
        || ! jq -e . "${out}.tmp" >/dev/null 2>&1; then
        printf '{"error":"oha 失敗"}\n' >"${out}"
    else
        mv "${out}.tmp" "${out}"
    fi
    rm -f "${out}.tmp"
    t1="$(python3 -c 'import time;print(time.time())')"
    printf '{"start_epoch":%s,"end_epoch":%s}\n' "${t0}" "${t1}" >"${out%.json}.window.json"
}

# 実効 RUSTFLAGS。ビルドを自分で行わない場合や cargo config 由来は確認不能として明示する。
effective_rustflags() {
    local v
    if [ "${SKIP_BUILD:-0}" = "1" ] || [ -n "${TARGET_BIN_ADV:-}" ]; then
        echo "unknown: SKIP_BUILD または外部バイナリ指定のため確認不能"; return
    fi
    v="${CARGO_ENCODED_RUSTFLAGS:-${RUSTFLAGS:-${CARGO_BUILD_RUSTFLAGS:-}}}"
    if [ -n "${v}" ]; then printf '%s' "${v}" | tr '\037' ' '; return; fi
    if grep -rqs 'rustflags' "${WORKSPACE_ROOT}/.cargo" "${HOME}/.cargo/config.toml" "${HOME}/.cargo/config" 2>/dev/null; then
        echo "unknown: cargo config に rustflags の設定があり実効値を解決していない"; return
    fi
    echo ""
}

main() {
    local mode="full"
    [ "${QUICK:-0}" = "1" ] && mode="quick"
    local d_runs=3 d_close=360 d_victim=10 d_attack=20 d_slow=10 d_conn=256 d_hold=1000
    if [ "${mode}" = "quick" ]; then d_runs=1; d_close=15; d_victim=3; d_attack=5; d_slow=3; d_conn=32; d_hold=64; fi
    RUNS="${RUNS_ADV:-${d_runs}}"
    CLOSE_WAIT_MAX_S="${CLOSE_WAIT_MAX_S:-${d_close}}"
    VICTIM_SECS="${VICTIM_DURATION_S:-${d_victim}}"
    VICTIM_CONNECTIONS="${VICTIM_CONNECTIONS:-8}"
    VICTIM_TIMEOUT="${VICTIM_TIMEOUT_S:-2}"
    ATTACK_DURATION_S="${ATTACK_DURATION_S:-${d_attack}}"
    SLOW_INTERVAL_S="${SLOW_INTERVAL_S:-${d_slow}}"
    ATTACK_CONNECTIONS="${ATTACK_CONNECTIONS:-${d_conn}}"
    HOLD_CONNECTIONS="${HOLD_CONNECTIONS:-${d_hold}}"
    HUGE_HEADER_BYTES="${HUGE_HEADER_BYTES:-65536}"
    PIPELINE_BATCH="${PIPELINE_BATCH:-16}"
    SAMPLE_INTERVAL_S="${SAMPLE_INTERVAL_S:-0.2}"
    local patterns="${PATTERNS:-${ALL_PATTERNS}}"
    local n
    for n in RUNS CLOSE_WAIT_MAX_S VICTIM_SECS VICTIM_CONNECTIONS VICTIM_TIMEOUT ATTACK_DURATION_S \
        SLOW_INTERVAL_S ATTACK_CONNECTIONS HOLD_CONNECTIONS HUGE_HEADER_BYTES PIPELINE_BATCH; do
        (validate_integer "${!n}" "${n}") || exit 2
    done
    for n in RUNS ATTACK_CONNECTIONS HOLD_CONNECTIONS; do
        [ "${!n}" -ge 1 ] || { echo "エラー: ${n} は 1 以上（0 では攻撃なしの値が結果になる）" >&2; exit 2; }
    done

    assert_loopback_host "${TARGET_HOST}" || exit 2
    local url_host
    url_host="$(host_for_url "${TARGET_HOST}")"
    BASE_URL="http://${url_host}:${TARGET_PORT}"
    if [ -n "${USER_TARGET_URL}" ]; then
        echo "エラー: 外部 URL は指定できません。接続先は自分が起動した loopback のサーバに固定です" >&2
        exit 2
    fi
    TARGET_URL="${BASE_URL}"

    check_dependencies
    command -v python3 >/dev/null 2>&1 || { echo "エラー: python3 が必要です" >&2; exit 1; }

    local pat
    IFS=',' read -r -a PAT_LIST <<<"${patterns}"
    for pat in "${PAT_LIST[@]}"; do
        local known ok=0
        for known in ${ALL_PATTERNS//,/ }; do [ "${pat}" = "${known}" ] && ok=1; done
        [ "${ok}" = 1 ] || { echo "エラー: 不明なパターン '${pat}'" >&2; exit 2; }
    done
    local maxc="${ATTACK_CONNECTIONS}"
    [ "${HOLD_CONNECTIONS}" -gt "${maxc}" ] && maxc="${HOLD_CONNECTIONS}"
    local need=$((maxc + VICTIM_CONNECTIONS + 256)) have
    have="$(ulimit -n)"
    if [ "${have}" != "unlimited" ] && [ "${have}" -lt "${need}" ]; then
        echo "エラー: ulimit -n=${have} が不足（必要 ${need}）。'ulimit -n ${need}' 後に再実行してください" >&2
        exit 2
    fi
    if (exec 3<>"/dev/tcp/${TARGET_HOST}/${TARGET_PORT}") 2>/dev/null; then
        echo "エラー: ${TARGET_HOST}:${TARGET_PORT} は使用中です。別プロセスを攻撃しないため中止します" >&2
        exit 2
    fi

    local bin="${TARGET_BIN_ADV:-${BENCH_TARGET_DIR}/release/examples/core-bench}"
    ADV_RUSTFLAGS="$(effective_rustflags)"
    if [ "${SKIP_BUILD:-0}" != "1" ]; then
        (cd "${WORKSPACE_ROOT}" && cargo build --release --example core-bench -p fandhe-backend-core)
    fi
    [ -x "${bin}" ] || { echo "エラー: ${bin} がありません" >&2; exit 1; }

    local sha dirty started
    sha="$(git -C "${WORKSPACE_ROOT}" rev-parse HEAD)"
    dirty=false
    [ -n "$(git -C "${WORKSPACE_ROOT}" status --porcelain --untracked-files=no)" ] && dirty=true
    started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    local run_id
    run_id="$(date -u +%Y%m%dT%H%M%SZ)-${sha:0:12}-adversarial"
    local out="${OUT_DIR:-${BENCH_TARGET_DIR}/bench-adversarial/${run_id}}"
    mkdir -p "${out}/raw"
    trap adv_cleanup EXIT
    trap 'adv_cleanup; exit 130' INT
    trap 'adv_cleanup; exit 143' TERM

    local summary="" patterns_json="[]" worst_json="{}"
    for pat in "${PAT_LIST[@]}"; do
        local cid="m4-core-${pat//_/-}" conns="${ATTACK_CONNECTIONS}" t
        [ "${pat}" = "connection_hold" ] && conns="${HOLD_CONNECTIONS}"
        local rdir="${out}/raw/${cid}"
        mkdir -p "${rdir}"
        local trials=()
        for t in $(seq 1 "${RUNS}"); do
            echo "== ${pat} 試行 ${t}/${RUNS} ==" >&2
            BIND_ADDR="${url_host}:${TARGET_PORT}" "${bin}" >"${rdir}/server-${t}.log" 2>&1 &
            ADV_SERVER_PID=$!
            wait_for_health 10000 >/dev/null
            if [ -z "${ADV_CT}" ]; then
                ADV_CT="$(curl -s -o /dev/null -D - "${BASE_URL}/health" | tr -d '\r' | awk -F': ' 'tolower($1)=="content-type"{print $2; exit}')"
                [ -n "${ADV_CT}" ] || ADV_CT="(none)"
            fi
            local idle
            idle="$(rss_now_kib "${ADV_SERVER_PID}")"
            : >"${rdir}/rss-${t}.tsv"
            (while kill -0 "${ADV_SERVER_PID}" 2>/dev/null; do
                rss_now_kib "${ADV_SERVER_PID}" >>"${rdir}/rss-${t}.tsv"
                sleep "${SAMPLE_INTERVAL_S}"
            done) &
            ADV_SAMPLER_PID=$!
            run_victim "${rdir}/baseline-${t}.json"
            rm -f "${rdir}/ready-${t}"
            python3 -B -I -E "${CLIENT}" attack --pattern "${pat}" --host "${TARGET_HOST}" --port "${TARGET_PORT}" \
                --connections "${conns}" --close-wait-max "${CLOSE_WAIT_MAX_S}" \
                --attack-duration "$((VICTIM_SECS + 5 > ATTACK_DURATION_S ? VICTIM_SECS + 5 : ATTACK_DURATION_S))" \
                --slow-interval "${SLOW_INTERVAL_S}" --huge-header-bytes "${HUGE_HEADER_BYTES}" \
                --pipeline-batch "${PIPELINE_BATCH}" --ready-file "${rdir}/ready-${t}" \
                --out "${rdir}/attack-${t}.json" >&2 &
            ADV_CLIENT_PID=$!
            local waited=0
            while [ ! -e "${rdir}/ready-${t}" ]; do
                kill -0 "${ADV_CLIENT_PID}" 2>/dev/null || break
                sleep 0.2; waited=$((waited + 1))
                [ "${waited}" -gt 300 ] && break
            done
            if [ -e "${rdir}/ready-${t}" ]; then
                run_victim "${rdir}/victim-${t}.json"
            else
                echo "警告: 攻撃接続が揃わず被害者負荷を計測しません（${pat} #${t}）" >&2
            fi
            wait "${ADV_CLIENT_PID}" || { echo "エラー: 攻撃クライアントが失敗しました" >&2; exit 1; }
            ADV_CLIENT_PID=""
            local peak server_alive=true method="ps_sampling"
            kill -0 "${ADV_SERVER_PID}" 2>/dev/null || server_alive=false
            peak="$(rss_peak_kib "${ADV_SERVER_PID}" "${rdir}/rss-${t}.tsv")"
            [ -r "/proc/${ADV_SERVER_PID}/status" ] && method="vmhwm"
            [ "${server_alive}" = false ] && method="ps_sampling"
            if [[ "${peak}" =~ ^[0-9]+$ ]]; then
                jq -n --argjson idle "${idle:-0}" --argjson max "${peak}" --arg m "${method}" --argjson alive "${server_alive}" \
                    '{idle_kib:$idle,max_kib:$max,method:$m,server_alive:$alive}' >"${rdir}/rss-${t}.json"
            else
                # サーバが攻撃中に終了（クラッシュ・OOM）した等。観測値として記録し計測は続行する
                peak="unavailable"
                echo "警告: RSS を取得できませんでした（サーバ終了: $([ "${server_alive}" = true ] && echo いいえ || echo はい)）" >&2
                jq -n --argjson idle "${idle:-0}" --argjson alive "${server_alive}" \
                    '{idle_kib:$idle,max_kib:null,method:"unavailable",server_alive:$alive}' >"${rdir}/rss-${t}.json"
            fi
            adv_cleanup
            head -c 65536 "${rdir}/server-${t}.log" >"${rdir}/server-${t}.log.tmp" && mv "${rdir}/server-${t}.log.tmp" "${rdir}/server-${t}.log"
            trials+=("${t}")
            summary+="${pat} #${t}: rss_max=${peak}KiB idle=${idle}KiB $(jq -c '{closed,not_closed,close_ms_max}' "${rdir}/attack-${t}.json")"$'\n'
            rm -f "${rdir}/ready-${t}"
        done
        patterns_json="$(jq -c --arg p "${pat}" --argjson n "$(printf '%s\n' "${trials[@]}" | jq -s .)" '. + [{pattern:$p,trials:$n}]' <<<"${patterns_json}")"
        local ev
        ev="DOCUMENTED_WORST_CASE_BYTES_$(printf '%s' "${pat}" | tr '[:lower:]' '[:upper:]')"
        if [ -n "${!ev:-}" ]; then
            (validate_integer "${!ev}" "${ev}") || exit 2
            worst_json="$(jq -c --arg p "${pat}" --argjson v "${!ev}" '. + {($p):$v}' <<<"${worst_json}")"
        fi
    done

    write_meta "${out}" "${run_id}" "${started}" "${sha}" "${dirty}" "${patterns_json}" "${worst_json}" "${mode}"
    python3 -B -I -E "${CLIENT}" assemble --run-dir "${out}"
    validate_output "${out}/result.json"
    echo "# bench-adversarial 結果（mode=${mode}）"
    printf '%s' "${summary}"
    echo "result: ${out}/result.json"
}

# 抽出した定数を limits に載せる。読めなければ unavailable。
extract_const() {
    local file="$1" name="$2" v
    v="$(grep -E "^(pub )?const ${name}: [a-zA-Z0-9]+ = [0-9_]+( \* [0-9]+)*;" "${WORKSPACE_ROOT}/${file}" | head -1 \
        | sed -E 's/^[^=]*= //; s/;.*$//; s/_//g; s/ \* / * /g' || true)"
    if [[ "${v}" =~ ^[0-9]+(\ \*\ [0-9]+)*$ ]]; then echo "$((v))"; else echo null; fi
}
extract_secs() {
    local v
    v="$(grep -E "^const $1: Duration = Duration::from_secs\([0-9_]+\);" "${WORKSPACE_ROOT}/crates/core/src/server.rs" | head -1 \
        | sed -E 's/.*from_secs\(([0-9_]+)\).*/\1/; s/_//g' || true)"
    if [[ "${v}" =~ ^[0-9]+$ ]]; then echo "${v}"; else echo null; fi
}

write_meta() {
    local out="$1" run_id="$2" started="$3" sha="$4" dirty="$5" patterns_json="$6" worst_json="$7" mode="$8"
    local un='{"unavailable":{"reason":"env-manifest（#1078）未導入"}}'
    local oha_v py_v rustc_v kernel lock_sha
    oha_v="$(oha --version | awk '{print $2}')"
    py_v="$(python3 --version | awk '{print $2}')"
    rustc_v="$(rustc -V 2>/dev/null || echo)"
    kernel="$(uname -r)"
    lock_sha="$(sha256_of "${WORKSPACE_ROOT}/Cargo.lock")"
    local u="${un}" prof lto cgu opt pnc
    prof="$(awk '/^\[profile\.release\]/{f=1;next} /^\[/{f=0} f' "${WORKSPACE_ROOT}/Cargo.toml")"
    pf() { printf '%s\n' "${prof}" | sed -n "s/^$1[[:space:]]*=[[:space:]]*\"\{0,1\}\([^\"# ]*\).*/\1/p" | head -1; }
    lto="$(pf lto)"; cgu="$(pf codegen-units)"; opt="$(pf opt-level)"; pnc="$(pf panic)"
    jq -n \
        --arg run_id "${run_id}" --arg started "${started}" --arg finished "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        --arg sha "${sha}" --argjson dirty "${dirty}" --arg oha "${oha_v:-unknown}" --arg py "${py_v:-unknown}" \
        --arg rustc "${rustc_v}" --arg kernel "${kernel}" --arg lock "${lock_sha}" --arg mode "${mode}" \
        --arg ct "${ADV_CT:-(none)}" --arg rf "${ADV_RUSTFLAGS-unknown: 未取得}" --arg lto "${lto:-false}" --argjson cgu "${cgu:-16}" --arg opt "${opt:-3}" --arg pnc "${pnc:-unwind}" --argjson u "${u}" --argjson patterns "${patterns_json}" --argjson worst "${worst_json}" \
        --argjson hb "$(extract_const crates/http/src/request.rs MAX_HEADER_BYTES)" \
        --argjson hc "$(extract_const crates/http/src/request.rs MAX_HEADER_COUNT)" \
        --argjson bb "$(extract_const crates/http/src/body.rs MAX_BODY_BYTES)" \
        --argjson rt "$(extract_secs DEFAULT_READ_TIMEOUT)" \
        --argjson lt "$(extract_secs DEFAULT_MAX_CONNECTION_LIFETIME)" \
        --argjson mr "$(extract_const crates/core/src/server.rs DEFAULT_MAX_REQUESTS_PER_CONNECTION)" \
        --argjson mc "$(extract_const crates/core/src/server.rs DEFAULT_MAX_CONNECTIONS)" \
        --argjson vd "${VICTIM_SECS}" --argjson runs "${RUNS}" \
        --argjson conns "${ATTACK_CONNECTIONS}" --argjson hold "${HOLD_CONNECTIONS}" \
        --argjson cw "${CLOSE_WAIT_MAX_S}" --argjson vc "${VICTIM_CONNECTIONS}" \
        --argjson hh "${HUGE_HEADER_BYTES}" --argjson pb "${PIPELINE_BATCH}" --argjson si "${SLOW_INTERVAL_S}" \
        --arg rssm "$([ -r /proc/self/status ] && echo vmhwm || echo ps_sampling)" \
        '
        def lim(v; reason): if v == null then {unavailable:{reason:reason}} else v end;
        {
          schema: "fandhe-bench-result", schema_version: "1.0", target_name: "core",
          victim_duration_s: $vd, patterns: $patterns, documented_worst_case: $worst,
          run: {id: $run_id, started_at: $started, finished_at: $finished, commit_sha: $sha, dirty: $dirty},
          harness: {script: "benches/bench-adversarial.sh", load_tool: {name: "oha", version: $oha},
            args: {mode: $mode, runs: $runs, attack_connections: $conns, hold_connections: $hold,
                   close_wait_max_s: $cw, victim_connections: $vc, huge_header_bytes: $hh,
                   pipeline_batch: $pb, slow_interval_s: $si, rss_method: $rssm, schema_validated: false}},
          environment: {kernel: $kernel, microcode: $u, cpu_model: $u, governor: $u, turbo: $u, cstate: $u,
            smt: $u, nic: $u, numa: $u, rustc: (if $rustc == "" then $u else $rustc end),
            sysctl: {}, tool_versions: {oha: $oha, python3: $py}},
          targets: [{name: "core", kind: "fandhe", version: "workspace", source: "crates/core/examples/core-bench.rs",
            lockfile: {path: "Cargo.lock", sha256: $lock},
            build: {profile: "release", lto: $lto, codegen_units: $cgu, opt_level: $opt, panic: $pnc,
                    rustflags: $rf, target_triple: "host"},
            features: [],
            limits: {max_header_bytes: lim($hb; "抽出失敗"), max_header_count: lim($hc; "抽出失敗"),
                     max_body_bytes: lim($bb; "抽出失敗"), read_timeout_s: lim($rt; "抽出失敗"),
                     max_connection_lifetime_s: lim($lt; "抽出失敗"),
                     max_requests_per_connection: lim($mr; "抽出失敗"), max_connections: lim($mc; "抽出失敗")},
            limits_golden: {status: "not_applicable", reason: "limits golden（#1087）未導入"},
            response_headers: {date: true, content_type: $ct}}]
        }' >"${out}/meta.json"
}

# 検証器（#1079）が無い・jsonschema が無い場合は SKIP を表示して続行する。
validate_output() {
    local f="$1" v="${SCRIPT_DIR}/validate-result.sh"
    if [ -x "${v}" ] || [ -f "${v}" ]; then
        local rc=0
        bash "${v}" "${f}" || rc=$?
        if [ "${rc}" -eq 0 ]; then
            jq '.harness.args.schema_validated = true' "${f}" >"${f}.tmp" && mv "${f}.tmp" "${f}"
        elif [ "${rc}" -eq 2 ]; then
            echo "SKIP: 検証器の前提（jsonschema 等）が不足のため検証を省略" >&2
        else
            echo "エラー: 結果 JSON がスキーマ検証に失敗しました" >&2
            exit 1
        fi
    else
        echo "SKIP: スキーマ検証器（benches/validate-result.sh）が未導入のため検証を省略" >&2
    fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    main "$@"
fi

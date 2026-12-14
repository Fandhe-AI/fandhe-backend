#!/usr/bin/env bash
# L1（フレームワーク税）の内訳プロファイル（イシュー #1101）。fandhe（core-bench）と probe-tokio を
# 同じ条件で負荷をかけ、(1) user / sys の µs/req、(2) perf record のサンプルを項目別に分類する。
# - 前提: Linux、perf・oha・jq・awk・taskset、ビルド済みバイナリ（ビルドしない）。
#   perf record は dwarf（インライン展開の解決用）。vDSO の clock_gettime は dwarf で呼び出し元を
#   復元できないことがあるため、FANDHE_FP_BIN（-C force-frame-pointers=yes でビルドした
#   core-bench）があれば fp でも採り、date と time の割合の按分に使う。
# - 使い方: profile-l1.sh   （引数なし。結果は OUT_DIR の summary.json / summary.md）
# - 環境変数: FANDHE_BIN TOKIO_BIN FANDHE_FP_BIN OUT_DIR PROFILE_PORT PROFILE_WORKERS(既定 "1 2")
#   PROFILE_CONNS(256) PROFILE_RUNS(3) PROFILE_WARMUP(3) PROFILE_DURATION(10) PROFILE_PERF_DURATION(5)
#   PERF_EVENT(cycles:u。user 限定の修飾子 :u 必須、それ以外は拒否) PERF_FREQ(4999) PROFILE_SERVER_CPU_BASE(0) PROFILE_OHA_CPUS(oha 用 CPU 集合。既定は
#   サーバの次から 4 個) PROFILE_COMMIT(計測対象のコミット SHA) PROFILE_SUMMARIZE_ONLY(=1 で raw/ から summary のみ再生成)
#   PROFILE_RECLASSIFY(=1 で raw/ の folded を現在の l1-buckets.tsv で分類し直して summary を再生成。
#   OUT_DIR 必須。有効な run の folded（.folded.txt か .gz）が無ければ中止する。raw/*.json は書き換えない)
#   PROFILE_FP_CLASSIFY(=1 で fp の folded がある run（fandhe）は fp の folded を分類する。既定 0 は dwarf。
#   dwarf はサンプルを取りこぼすことがあり（GCP c4 で period の合計が fp の約 3 割の run があった）、項目の比率が偏る)
#   raw/ の folded は同じスタックの period を合計して畳み gzip で保存する（<tag>.folded[-fp].txt.gz。分類と date の
#   按分は period の合計しか使わないため結果は変わらない。1 サンプル 1 行のままだと fp で 1 run 数百 MB になる）
# - 注意: perf record の負荷は µs/req に混ぜない（サンプル採取なしの区間で CPU 時間を測る）。
#   privileged コンテナ等の計測専用環境で使う。出力に絶対パス・ホスト名を残さない。
set -euo pipefail

SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUMMARIZE_ONLY="${PROFILE_SUMMARIZE_ONLY:-0}"
RECLASSIFY="${PROFILE_RECLASSIFY:-0}"
FP_CLASSIFY="${PROFILE_FP_CLASSIFY:-0}"
[ "${RECLASSIFY}" != "1" ] || SUMMARIZE_ONLY=1
if [ "${SUMMARIZE_ONLY}" = "1" ]; then
    # 再集計は計測環境の外でもできるよう、バイナリ・ツールの検査を飛ばす（jq だけを使う）。
    FANDHE_BIN="${FANDHE_BIN:-}"; TOKIO_BIN="${TOKIO_BIN:-}"
else
    FANDHE_BIN="${FANDHE_BIN:?FANDHE_BIN（core-bench）を指定してください}"
    TOKIO_BIN="${TOKIO_BIN:?TOKIO_BIN（probe-tokio）を指定してください}"
fi
FANDHE_FP_BIN="${FANDHE_FP_BIN:-}"
if [ "${SUMMARIZE_ONLY}" = "1" ]; then
    OUT_DIR="${OUT_DIR:?再集計では OUT_DIR（計測済みの出力先）を指定してください}"
else
    OUT_DIR="${OUT_DIR:-${SELF_DIR}/out/$(date -u +%Y%m%dT%H%M%SZ)/profile}"
fi
PORT="${PROFILE_PORT:-3100}"
WORKERS_LIST="${PROFILE_WORKERS:-1 2}"
CONNS="${PROFILE_CONNS:-256}"
RUNS="${PROFILE_RUNS:-3}"
WARMUP="${PROFILE_WARMUP:-3}"
DURATION="${PROFILE_DURATION:-10}"
PERF_DURATION="${PROFILE_PERF_DURATION:-5}"
PERF_EVENT="${PERF_EVENT:-cycles:u}"
PERF_FREQ="${PERF_FREQ:-4999}"
CPU_BASE="${PROFILE_SERVER_CPU_BASE:-0}"

die() { echo "エラー: $*" >&2; exit 1; }
if [ "${SUMMARIZE_ONLY}" != "1" ] && compgen -G "${OUT_DIR}/raw/*-r[0-9]*" >/dev/null; then
    # 既存の計測先へ再採取すると、新しい gzip と古い平文・旧 run の json が共存して別時点の値を混ぜる。
    die "OUT_DIR/raw に既存の run 出力（*-r<N>*）があります。再採取は空の OUT_DIR で行ってください"
fi
validate_integer() { [[ "$2" =~ ^[0-9]+$ ]] || die "$1 は非負整数である必要があります（現在: $2）"; }
for v in PORT CONNS RUNS WARMUP DURATION PERF_DURATION PERF_FREQ CPU_BASE; do validate_integer "$v" "${!v}"; done
[[ "${FP_CLASSIFY}" =~ ^[01]$ ]] || die "PROFILE_FP_CLASSIFY は 0 か 1 です（現在: ${FP_CLASSIFY}）"
for w in ${WORKERS_LIST}; do validate_integer PROFILE_WORKERS "${w}"; done
# user 時間の内訳を user µs/req に掛けるため、PERF_EVENT は user 限定（修飾子に u を含み k・h を含まない）に限る。
# 既定値・フォールバックだけでなく、環境変数で明示指定された値（cycles・cpu-clock 等の kernel を含むもの）も拒否する。
is_user_only_event() {
    local mod="${1##*:}"
    # 複数イベント・グループ（, { } /）は単一イベントでないため拒否する（kernel サンプルの混入防止）。
    [[ "$1" != *[,{}/]* ]] || return 1
    [ "${mod}" != "$1" ] && [[ "${mod}" =~ ^[a-zA-Z]+$ ]] && [[ "${mod}" == *u* ]] && [[ "${mod}" != *[kh]* ]]
}
if [ "${SUMMARIZE_ONLY}" != "1" ]; then
    is_user_only_event "${PERF_EVENT}" || die "PERF_EVENT は user 限定（例: cycles:u・cpu-clock:u）にしてください（現在: ${PERF_EVENT}。kernel を含む採取は user µs/req と整合しない）"
fi
command -v jq >/dev/null 2>&1 || die "jq が必要です"
if [ "${SUMMARIZE_ONLY}" = "1" ]; then
    [ -d "${OUT_DIR}/raw" ] || die "OUT_DIR/raw がありません（${OUT_DIR}）"
    compgen -G "${OUT_DIR}/raw/*-r[0-9]*.json" >/dev/null || die "OUT_DIR/raw に計測結果（*-r<N>.json）がありません"
else
    for t in perf oha awk taskset curl; do command -v "${t}" >/dev/null 2>&1 || die "${t} が必要です"; done
    [ "$(uname -s)" = "Linux" ] || die "Linux 専用です"
    for b in "${FANDHE_BIN}" "${TOKIO_BIN}"; do [ -x "${b}" ] || die "実行できないバイナリです: $(basename "${b}")"; done
    [ -z "${FANDHE_FP_BIN}" ] || [ -x "${FANDHE_FP_BIN}" ] || die "FANDHE_FP_BIN を実行できません"
fi

NCPU=0
[ "${SUMMARIZE_ONLY}" = "1" ] || NCPU="$(nproc)"
CLK_TCK=100
[ "${SUMMARIZE_ONLY}" = "1" ] || CLK_TCK="$(getconf CLK_TCK)"
mkdir -p "${OUT_DIR}/raw"
WORK="$(mktemp -d)"
SERVER_PID=""
OHA_BG=""
cleanup() {
    [ -z "${OHA_BG}" ] || kill "${OHA_BG}" 2>/dev/null || true
    [ -z "${SERVER_PID}" ] || kill "${SERVER_PID}" 2>/dev/null || true
    rm -rf "${WORK}"
}
trap cleanup EXIT

if [ "${SUMMARIZE_ONLY}" != "1" ] && ! perf stat -e "${PERF_EVENT}" -- true >/dev/null 2>&1; then
    # user 時間の内訳を user µs/req に掛けるため、user 限定で採れないイベントへは落とさない。
    echo "警告: ${PERF_EVENT} が使えないため cpu-clock:u を試します" >&2
    PERF_EVENT="cpu-clock:u"
    perf stat -e "${PERF_EVENT}" -- true >/dev/null 2>&1 || die "user 限定のイベント（cycles:u / cpu-clock:u）が使えないため計測を中止します（kernel を含む採取は user µs/req と整合しない）"
fi

start_server() { # bin workers  -> SERVER_PID
    local bin="$1" workers="$2" cpus
    cpus="${CPU_BASE}-$((CPU_BASE + workers - 1))"
    BIND_ADDR="127.0.0.1:${PORT}" TOKIO_WORKER_THREADS="${workers}" PROBE_WORKERS="${workers}" \
        taskset -c "${cpus}" "${bin}" >"${WORK}/server.log" 2>&1 &
    SERVER_PID=$!
    local _
    for _ in $(seq 1 50); do
        curl -s -o /dev/null "http://127.0.0.1:${PORT}/health" 2>/dev/null && return 0
        sleep 0.1
    done
    die "サーバが起動しません"
}
stop_server() { kill "${SERVER_PID}" 2>/dev/null || true; wait "${SERVER_PID}" 2>/dev/null || true; SERVER_PID=""; }
cpu_ticks() { awk '{print $14 + 0, $15 + 0}' "/proc/$1/stat"; }  # utime stime
oha_cmd() { # seconds out.json
    taskset -c "${OHA_CPUS}" oha -z "$1s" -c "${CONNS}" --no-tui --output-format json "http://127.0.0.1:${PORT}/health" >"$2" 2>/dev/null
}
# oha の結果から完了数を返す。非 2xx、または deadline 以外のエラーがあれば空を返す（その run は無効）。
# -z 終了時に飛行中の要求が deadline で打ち切られるエラーは正常な終了として許容する。
valid_count() {
    jq -r 'if ((.statusCodeDistribution | keys) == ["200"]) and ((.errorDistribution // {}) | keys | all(.[]; test("deadline")))
           then .statusCodeDistribution["200"] else empty end' "$1"
}
fold_to() { # perf.data out.folded
    perf script -i "$1" -F comm,tid,period,ip,sym,srcline --inline 2>/dev/null | awk -f "${SELF_DIR}/perf-fold.awk" >"$2"
}
# folded を同じスタックで畳んで gzip で保存する（period の合計は変えない）。
save_folded() { # in.txt out.gz
    "${SELF_DIR}/fold-agg.sh" "$1" "$2" || die "folded の保存に失敗しました（$(basename "$2")）"
}
# 分類する folded を選ぶ（PROFILE_FP_CLASSIFY=1 かつ fp の folded があれば fp）。選んだ方の名前を返す
class_source() { # folded.txt folded-fp.txt
    if [ "${FP_CLASSIFY}" = "1" ] && [ -f "$2" ]; then echo fp; else echo dwarf; fi
}
# fp の folded から date の割合を求める（葉が vDSO の clock_gettime のサンプルのうち、直近の呼び出し元
# 6 フレーム以内に date があるもの。fp では呼び出し元が空名のフレームを挟むことがある）。
date_frac() {
    awk -F'\t' '
      { n = split($2, a, ";"); if (a[1] !~ /^(__kernel_clock_gettime|__vdso_clock_gettime|\[unknown\]\|\[vdso\])/) next
        tot += $1
        for (i = 2; i <= n && i <= 7; i++) if (a[i] ~ /core::date::/) { d += $1; break } }
      END { if (tot > 0) printf "%.4f", d / tot; else printf "0" }' "$1"
}

HEAD_SHA="${PROFILE_COMMIT:-$(git -c safe.directory='*' -C "${SELF_DIR}" rev-parse --short HEAD 2>/dev/null || echo unknown)}"
DIRTY="$({ git -c safe.directory='*' -C "${SELF_DIR}" status --porcelain --untracked-files=no 2>/dev/null || true; } | wc -l | tr -d ' ')"
SERVER_MAX=0
for w in ${WORKERS_LIST}; do [ "${w}" -le "${SERVER_MAX}" ] || SERVER_MAX="${w}"; done
OHA_CPUS="${PROFILE_OHA_CPUS:-$((CPU_BASE + SERVER_MAX))-$((CPU_BASE + SERVER_MAX + 3))}"
[ "${SUMMARIZE_ONLY}" = "1" ] || [ $((CPU_BASE + SERVER_MAX + 4)) -le "${NCPU}" ] || die "CPU が足りません（サーバ ${SERVER_MAX} + oha 4 + base ${CPU_BASE} > ${NCPU}）"

# 保存済みの folded を現在の分類規則で分け直し、計測値は raw/<tag>.json から引き継いだ run JSON を WORK に作る。
# folded が無い有効 run は古い buckets で代用せず中止する。
folded_of() { # raw_dir tag suffix out -> out に平文を展開。不在は 1 を返し、展開失敗は中止する
    # 平文と gz の共存は新旧の混在を疑うべき状態なので、どちらかを優先せず中止する。
    if [ -f "$1/$2.$3.txt" ] && [ -f "$1/$2.$3.txt.gz" ]; then die "$1/$2.$3.txt と .txt.gz が共存しています（新旧が混在している可能性。どちらかを除去してください）"; fi
    if [ -f "$1/$2.$3.txt" ]; then cp "$1/$2.$3.txt" "$4" || die "$1/$2.$3.txt のコピーに失敗しました"
    elif [ -f "$1/$2.$3.txt.gz" ]; then gzip -dc "$1/$2.$3.txt.gz" >"$4" || die "$1/$2.$3.txt.gz の展開に失敗しました"
    else return 1; fi
}
reclassify_runs() {
    local raw="${OUT_DIR}/raw" f tag frac
    for f in "${raw}"/*-r[0-9]*.json; do
        tag="$(basename "${f}" .json)"
        if [ "$(jq -r '.valid' "${f}")" != "true" ]; then
            cp "${f}" "${WORK}/${tag}.json"; RUN_FILES+=("${WORK}/${tag}.json"); continue
        fi
        folded_of "${raw}" "${tag}" folded "${WORK}/folded.txt" || die "有効な run ${tag} の folded（raw/${tag}.folded.txt[.gz]）がありません。再分類できません"
        frac="$(jq -r '.vdso_date_frac // 0' "${f}")"
        if folded_of "${raw}" "${tag}" folded-fp "${WORK}/folded-fp.txt"; then frac="$(date_frac "${WORK}/folded-fp.txt")"; fi
        src="$(class_source "${WORK}/folded.txt" "${WORK}/folded-fp.txt")"
        cin="${WORK}/folded.txt"; [ "${src}" = fp ] && cin="${WORK}/folded-fp.txt"
        "${SELF_DIR}/classify-l1.sh" --vdso-date-frac "${frac}" "${cin}" >"${WORK}/class.json" || die "分類に失敗しました（${tag}）"
        jq --argjson frac "${frac}" --arg src "${src}" --slurpfile c "${WORK}/class.json" '
            . + { vdso_date_frac: $frac, classified_from: $src, samples_total: $c[0].total_period,
                  vdso_unresolved_share: ($c[0].vdso_unresolved_period / $c[0].total_period),
                  buckets: $c[0].buckets }' "${f}" >"${WORK}/${tag}.json"
        RUN_FILES+=("${WORK}/${tag}.json")
        rm -f "${WORK}/folded.txt" "${WORK}/folded-fp.txt" "${WORK}/class.json"
    done
}

RUN_FILES=()
if [ "${RECLASSIFY}" = "1" ]; then
    reclassify_runs
elif [ "${PROFILE_SUMMARIZE_ONLY:-0}" = "1" ]; then
    # 計測済みの raw/*.json から summary だけを作り直す（集計式を直したときなど。分類はやり直さない）。
    for f in "${OUT_DIR}"/raw/*-r[0-9]*.json; do RUN_FILES+=("${f}"); done
else
    for server in fandhe tokio; do
        bin="${FANDHE_BIN}"; [ "${server}" = "tokio" ] && bin="${TOKIO_BIN}"
        for workers in ${WORKERS_LIST}; do
            for run in $(seq 1 "${RUNS}"); do
                tag="${server}-w${workers}-r${run}"
                rm -f "${WORK}/folded-fp.txt"
                start_server "${bin}" "${workers}"
                oha_cmd "${WARMUP}" "${WORK}/warm.json" || true
                # (1) サンプル採取なしの区間で CPU 時間と完了数を測る
                read -r u0 s0 < <(cpu_ticks "${SERVER_PID}")
                oha_cmd "${DURATION}" "${WORK}/oha.json" || true
                read -r u1 s1 < <(cpu_ticks "${SERVER_PID}")
                cnt="$(valid_count "${WORK}/oha.json" || true)"
                if [ -z "${cnt}" ] || [ "${cnt}" -le 0 ]; then
                    echo "無効: ${tag}（oha が非 2xx またはエラー）" >&2
                    jq -n --arg tag "${tag}" '{tag: $tag, valid: false}' >"${OUT_DIR}/raw/${tag}.json"
                    RUN_FILES+=("${OUT_DIR}/raw/${tag}.json"); stop_server; continue
                fi
                # (2) 同条件で perf record。oha を perf より長く走らせ、中央の区間を採る
                (oha_cmd $((PERF_DURATION + 4)) "${WORK}/oha2.json" || true) &
                OHA_BG=$!
                sleep 2
                perf record -q -p "${SERVER_PID}" -e "${PERF_EVENT}" -F "${PERF_FREQ}" --call-graph dwarf,16384 \
                    -o "${WORK}/perf.data" -- sleep "${PERF_DURATION}" >/dev/null 2>&1 || die "perf record に失敗しました"
                wait "${OHA_BG}" || true
                OHA_BG=""
                # perf の区間の oha も (1) と同じ基準（非 2xx・deadline 以外のエラーは無効）で検証する。
                if [ -z "$(valid_count "${WORK}/oha2.json" || true)" ]; then
                    echo "無効: ${tag}（perf 区間の oha が非 2xx またはエラー）" >&2
                    jq -n --arg tag "${tag}" '{tag: $tag, valid: false}' >"${OUT_DIR}/raw/${tag}.json"
                    RUN_FILES+=("${OUT_DIR}/raw/${tag}.json"); stop_server; continue
                fi
                fold_to "${WORK}/perf.data" "${WORK}/folded.txt"
                frac=0
                if [ "${server}" = "fandhe" ] && [ -n "${FANDHE_FP_BIN}" ]; then
                    stop_server; start_server "${FANDHE_FP_BIN}" "${workers}"
                    oha_cmd "${WARMUP}" "${WORK}/warm.json" || true
                    (oha_cmd $((PERF_DURATION + 4)) "${WORK}/oha3.json" || true) &
                    OHA_BG=$!
                    sleep 2
                    perf record -q -p "${SERVER_PID}" -e "${PERF_EVENT}" -F "${PERF_FREQ}" --call-graph fp \
                        -o "${WORK}/perf-fp.data" -- sleep "${PERF_DURATION}" >/dev/null 2>&1 || die "perf record(fp) に失敗しました"
                    wait "${OHA_BG}" || true
                    OHA_BG=""
                    if [ -z "$(valid_count "${WORK}/oha3.json" || true)" ]; then
                        echo "無効: ${tag}（fp 採取区間の oha が非 2xx またはエラー）" >&2
                        jq -n --arg tag "${tag}" '{tag: $tag, valid: false}' >"${OUT_DIR}/raw/${tag}.json"
                        RUN_FILES+=("${OUT_DIR}/raw/${tag}.json"); stop_server; continue
                    fi
                    fold_to "${WORK}/perf-fp.data" "${WORK}/folded-fp.txt"
                    frac="$(date_frac "${WORK}/folded-fp.txt")"
                fi
                stop_server
                save_folded "${WORK}/folded.txt" "${OUT_DIR}/raw/${tag}.folded.txt.gz"
                [ ! -f "${WORK}/folded-fp.txt" ] || save_folded "${WORK}/folded-fp.txt" "${OUT_DIR}/raw/${tag}.folded-fp.txt.gz"
                src="$(class_source "${WORK}/folded.txt" "${WORK}/folded-fp.txt")"
                cin="${WORK}/folded.txt"; [ "${src}" = fp ] && cin="${WORK}/folded-fp.txt"
                "${SELF_DIR}/classify-l1.sh" --vdso-date-frac "${frac}" "${cin}" >"${WORK}/class.json"
                jq -n --arg tag "${tag}" --arg server "${server}" --argjson workers "${workers}" --argjson run "${run}" --arg src "${src}" \
                    --argjson u "$((u1 - u0))" --argjson s "$((s1 - s0))" --argjson cnt "${cnt}" --argjson hz "${CLK_TCK}" \
                    --argjson frac "${frac}" --slurpfile c "${WORK}/class.json" '
                    { tag: $tag, valid: true, server: $server, workers: $workers, run: $run, requests: $cnt,
                      user_us_per_req: ($u / $hz * 1e6 / $cnt), sys_us_per_req: ($s / $hz * 1e6 / $cnt),
                      vdso_date_frac: $frac, classified_from: $src, samples_total: $c[0].total_period,
                      vdso_unresolved_share: ($c[0].vdso_unresolved_period / $c[0].total_period),
                      buckets: $c[0].buckets }' >"${OUT_DIR}/raw/${tag}.json"
                RUN_FILES+=("${OUT_DIR}/raw/${tag}.json")
                echo "完了: ${tag}" >&2
            done
        done
    done
fi

if [ "${SUMMARIZE_ONLY}" = "1" ]; then
    # 再集計では計測時の environment を使う（再集計した時点の環境・変数で証跡を上書きしない）。
    [ -f "${OUT_DIR}/raw/environment.json" ] || die "raw/environment.json がありません（計測時の環境を再現できないため再集計できません）"
    ENV_JSON="$(cat "${OUT_DIR}/raw/environment.json")"
else
LSCPU_MODEL="$(lscpu 2>/dev/null | awk -F: '/Model name/ {gsub(/^ +/, "", $2); print $2; exit}')"
{ [ -n "${LSCPU_MODEL}" ] && [ "${LSCPU_MODEL}" != "-" ]; } || LSCPU_MODEL="$(awk -F: '/model name/ {gsub(/^ +/, "", $2); print $2; exit}' /proc/cpuinfo 2>/dev/null || true)"
ENV_JSON="$(jq -n --arg kernel "$(uname -r)" --arg arch "$(uname -m)" --arg cpu "${LSCPU_MODEL:-unknown}" \
    --argjson ncpu "${NCPU}" --arg perf "$(perf --version | awk '{print $NF}')" --arg event "${PERF_EVENT}" \
    --arg paranoid "$(cat /proc/sys/kernel/perf_event_paranoid 2>/dev/null || echo ?)" \
    --arg clock "$(cat /sys/devices/system/clocksource/clocksource0/current_clocksource 2>/dev/null || echo ?)" \
    --arg oha "$(oha --version | awk '{print $NF}')" --arg rustc "$(rustc --version 2>/dev/null | awk '{print $2}')" \
    --arg sha "${HEAD_SHA}" --argjson dirty "${DIRTY}" --arg workers "${WORKERS_LIST}" \
    --argjson conns "${CONNS}" --argjson runs "${RUNS}" --argjson dur "${DURATION}" --argjson pdur "${PERF_DURATION}" \
    --argjson freq "${PERF_FREQ}" --arg fp "$([ -n "${FANDHE_FP_BIN}" ] && echo yes || echo no)" \
    --arg server_cpus "${CPU_BASE}+workers" --arg oha_cpus "${OHA_CPUS}" \
    '{kernel: $kernel, arch: $arch, cpu: $cpu, logical_cpus: $ncpu, perf: $perf, perf_event: $event,
      perf_event_paranoid: $paranoid, clocksource: $clock, oha: $oha, rustc: $rustc, commit: $sha,
      tracked_files_dirty: $dirty, workers: $workers, connections: $conns, runs: $runs,
      duration_s: $dur, perf_duration_s: $pdur, perf_freq_hz: $freq, fp_split: $fp,
      call_graph: (if $fp == "yes" then "dwarf (+ fp for vDSO split)" else "dwarf" end),
      server_cpus: $server_cpus, oha_cpus: $oha_cpus}')"
printf '%s\n' "${ENV_JSON}" >"${OUT_DIR}/raw/environment.json"
fi

# 分類をやり直さない再集計（SUMMARIZE_ONLY）の buckets は計測時の規則で分類済みのため、今の規則の sha256 は付けず null にする
RULES_SHA=""
if [ "${SUMMARIZE_ONLY}" != "1" ] || [ "${RECLASSIFY}" = "1" ]; then
    RULES_SHA="$({ sha256sum "${SELF_DIR}/l1-buckets.tsv" 2>/dev/null || shasum -a 256 "${SELF_DIR}/l1-buckets.tsv"; } | awk '{print $1}')"
fi
jq -s --argjson env "${ENV_JSON}" --arg rules "${RULES_SHA}" --argjson recl "$([ "${RECLASSIFY}" = "1" ] && echo true || echo false)" '
  def median: sort | if length == 0 then null elif length % 2 == 1 then .[(length / 2) | floor]
              else (.[length / 2 - 1] + .[length / 2]) / 2 end;
  . as $all
  | ($all | map(select(.valid))) as $ok
  # fp_classify は現在の環境変数ではなく、各 run が実際に分類に使った入力（classified_from）から導く。
  # fandhe の run 間で食い違えば混在なのでエラー、分類元が記録されていなければ null。
  | ([$ok[] | select(.server == "fandhe") | .classified_from] | unique) as $fsrc
  | (if ($fsrc | length) > 1 then error("fandhe の run 間で classified_from が食い違います: \($fsrc)")
     elif ($fsrc | length) == 0 or $fsrc[0] == null then null else ($fsrc[0] == "fp") end) as $fpc
  | {
      schema: "probe-null-l1-profile/v1",
      runs: ($ok | map({tag, requests, user_us_per_req, sys_us_per_req, vdso_date_frac, classified_from, samples_total})),
      environment: $env,
      classification: {rules_sha256: (if $rules == "" then null else $rules end), reclassified: $recl,
                       fp_classify: $fpc},
      invalid_runs: ($all | map(select(.valid | not) | .tag)),
      cells: (
        $ok | group_by([.server, .workers]) | map(
          . as $g | {
            server: $g[0].server, workers: $g[0].workers, valid_runs: ($g | length),
            user_us_per_req: ($g | map(.user_us_per_req) | median),
            sys_us_per_req: ($g | map(.sys_us_per_req) | median),
            vdso_unresolved_share: ($g | map(.vdso_unresolved_share) | median),
            buckets: (
              [$g[].buckets | keys[]] | unique | map(. as $b | {key: $b, value: {
                share: ($g | map(.buckets[$b].share // 0) | median),
                top: ($g[0].buckets[$b].top // [])}}) | from_entries)
          } | .buckets |= with_entries(.value.us_per_req = (.value.share * ($g | map(.user_us_per_req) | median)))
        ))
    }' "${RUN_FILES[@]}" >"${OUT_DIR}/summary.json"

jq -r '
  "# L1 プロファイル（user 時間の項目別内訳）", "",
  "| server | workers | 有効 run | user µs/req | sys µs/req | 項目 | 比率 | µs/req |", "|---|---|---|---|---|---|---|---|",
  (.cells[] | . as $c | ($c.buckets | to_entries | sort_by(-.value.share))[]
    | "| \($c.server) | \($c.workers) | \($c.valid_runs) | \($c.user_us_per_req * 100 | round / 100) | \($c.sys_us_per_req * 100 | round / 100) | \(.key) | \(.value.share * 1000 | round / 10)% | \(.value.us_per_req * 1000 | round / 1000) |")
' "${OUT_DIR}/summary.json" >"${OUT_DIR}/summary.md"
echo "出力: summary.json / summary.md（OUT_DIR 配下）" >&2

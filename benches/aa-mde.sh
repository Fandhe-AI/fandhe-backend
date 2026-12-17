#!/usr/bin/env bash
# aa-mde.sh: 同一バイナリ 2 系統（A/B）の独立セッションを交互に測り、A/A の MDE を求める。
# - サブコマンド: run | resume | extend | analyze | render | --dry-run | --help
#   2 台構成（A/A2/B の 3 系統・別ビルド・開ループ/pipelining。解析は aa-mde/v2）:
#   build-arms --out-dir D --layout-seeds SA,SB   （A=seed SA / A2=A のコピー / B=seed SB。配置 shuffle、lld 必須）
#   build-arms-commits --out-dir D --base SHA --cur SHA [--prev SHA]   （A=base / A2=A のコピー / B=cur / C=prev を各 commit からビルド。
#                                            cur が base と同一バイナリなら exit 3。prev が base と同じ SHA なら C は作らない）
#   serve  ... サーバ VM。制御エージェントを起動（lib/aa_remote.py serve の引数をそのまま渡す）
#   drive  ... 生成機 VM（aa_remote.py drive の引数。結果は標準出力の AAR-* 行）
#   assemble --client-out F --server-log F --run-dir D [--server-boot-id H]  （手元で run-dir を組み立て、続けて analyze）
#   run     --run-dir D --sessions-per-arm N --seed S [--max-sessions K]
#   resume  --run-dir D [--max-sessions K]
#   extend  --run-dir D --sessions-per-arm N （既存の予定表を保ったまま N へ延長。続きは resume）
#   analyze --run-dir D --out FILE     （JSON 正本を作る）
#   render  --input JSON               （md を標準出力）
#   --dry-run --sessions-per-arm N --seed S （予定表と子への環境変数を表示。サーバは起動しない）
# - 前提: Linux・oha・jq・python3・ビルド済み core-bench（FANDHE_BIN）・run-probe.sh
# - 静穏確認は毎セッション直前に必ず通す。未達は BLOCKED（exit 2）で、resume で続きから再開する
# - 終了コード: 0 成功 / 1 失敗 / 2 BLOCKED・前提エラー・使い方の誤り
# - 環境変数: AA_WORKERS_LIST AA_CONNS_LIST AA_RUN_PROBE AA_EXCLUSIVE_LIB（後ろ 2 つはテスト用差し替え）
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PY="${BENCH_DIR}/lib/aa_mde.py"
RUN_PROBE="${AA_RUN_PROBE:-${BENCH_DIR}/spikes/probe-null/run-probe.sh}"
WORKERS_LIST="${AA_WORKERS_LIST:-1 2}"
CONNS_LIST="${AA_CONNS_LIST:-256}"
SEED_BOOT_DEFAULT_SEED="${AA_SEED:-}"

die() {
    echo "エラー: $*" >&2
    exit "${2:-2}"
}
py() { python3 -E "${PY}" "$@"; }
PY2="${BENCH_DIR}/lib/aa_mde_v2.py"
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }

# run-dir は ".." と、親を含む全要素の symlink を拒否する（任意の場所への書き込み防止）。
# root 所有の symlink（/var 等の OS 由来）だけは許可する。
reject_symlink_components() {
    local p="$1" acc="" c
    local IFS=/
    [ "${p#/}" = "${p}" ] || acc="/"
    for c in ${p}; do
        [ -n "${c}" ] || continue
        acc="${acc}${c}"
        # shellcheck disable=SC2012
        if [ -L "${acc}" ] && [ "$(ls -ld "${acc}" | awk '{print $3}')" != root ]; then
            die "$2 の経路に symlink がある（${c}）"
        fi
        acc="${acc}/"
    done
}

check_run_dir() {
    local p="$1"
    case "${p}" in
        "" | *..*) die "--run-dir が不正（空または .. を含む）" ;;
    esac
    reject_symlink_components "${p}" "--run-dir"
}

# run-dir 内の書き込み対象が symlink でないことを確かめる。
check_run_files() {
    local f
    for f in bin bin/arm-A bin/arm-B sessions sessions.jsonl schedule.json meta.json meta.json.tmp \
        meta.merged.json blocked.jsonl sessions/last.log; do
        [ ! -L "${RUN_DIR}/${f}" ] || die "run-dir 内の ${f} が symlink"
    done
    # 子（run-probe.sh）が書く sessions/ 配下（セッション dir・raw・result.json）に symlink を許さない。
    if [ -d "${RUN_DIR}/sessions" ] && [ -n "$(find "${RUN_DIR}/sessions" -type l -print -quit 2>/dev/null)" ]; then
        die "sessions/ 配下に symlink がある"
    fi
}

# 出力ファイルは ".." と、親を含む経路・本体・一時ファイルの symlink を拒否する。
check_out_path() {
    case "$1" in
        "" | *..* | */) die "--out が不正（空・.. を含む・末尾 /）" ;;
    esac
    reject_symlink_components "$1" "--out"
    [ ! -L "$1" ] && [ ! -L "$1.tmp" ] || die "--out または ${1##*/}.tmp が symlink"
}

int_arg() {
    [[ "$2" =~ ^[0-9]+$ ]] || die "$1 は 0 以上の整数にしてください（現在: $2）"
}

# build-arms: 配置 seed だけが異なる 2 ビルド（A/B）と A のコピー（A2）を作る。条件を満たさなければ止める。
# - リンカは lld 必須（--shuffle-sections を受理しなければ BLOCKED）。黙って同一ビルドへ戻さない
# - A と B の sha256 一致、関数並びのハッシュ一致はいずれも exit 1（配置が変わっていない）
build_arms() {
    local out="" seeds="" a
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --out-dir | --layout-seeds)
                [ "$#" -ge 2 ] || die "$1 には値が必要"
                if [ "$1" = --out-dir ]; then out="$2"; else seeds="$2"; fi
                shift 2
                ;;
            *) die "不明な引数 $1" ;;
        esac
    done
    [ -n "${out}" ] && [[ "${seeds}" =~ ^[0-9]+,[0-9]+$ ]] || die "--out-dir と --layout-seeds（整数,整数）が必要"
    check_run_dir "${out}"
    # 出力先は新規または空の専用ディレクトリに限る（既存内容の symlink 経由で別ファイルを切り詰めさせない）
    [ ! -L "${out}" ] || die "--out-dir が symlink"
    if [ -e "${out}" ]; then
        [ -d "${out}" ] || die "--out-dir がディレクトリでない"
        [ -z "$(find "${out}" -mindepth 1 -print -quit)" ] || die "--out-dir は存在しないか空のディレクトリに限る"
    fi
    local sa="${seeds%,*}" sb="${seeds#*,}" cargo="${AA_CARGO:-cargo}" nm="${AA_NM:-nm}"
    [ "${sa}" != "${sb}" ] || die "配置 seed が同じ"
    mkdir -p "${out}/bin"
    [ ! -L "${out}/bin" ] || die "${out}/bin が symlink"
    for a in A B; do
        local seed="${sa}"
        [ "${a}" = A ] || seed="${sb}"
        if ! RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-Wl,--shuffle-sections=.text*=${seed}" \
            CARGO_TARGET_DIR="${out}/target-${a}" "${cargo}" build --release --example core-bench -p fandhe-backend-core >"${out}/build-${a}.log" 2>&1; then
            die "配置 shuffle ビルドに失敗（lld 未導入または --shuffle-sections 非対応の可能性。BLOCKED）"
        fi
        cp "${out}/target-${a}/release/examples/core-bench" "${out}/bin/arm-${a}"
    done
    cp "${out}/bin/arm-A" "${out}/bin/arm-A2"
    chmod +x "${out}"/bin/arm-*
    local sha_a sha_b ord_a ord_b
    sha_a="$(sha_of "${out}/bin/arm-A")"
    sha_b="$(sha_of "${out}/bin/arm-B")"
    [ "${sha_a}" != "${sha_b}" ] || die "A と B の sha256 が一致（配置が変わっていない）" 1
    ord_a="$("${nm}" -n --defined-only "${out}/bin/arm-A" | awk '{print $3}' | cksum)"
    ord_b="$("${nm}" -n --defined-only "${out}/bin/arm-B" | awk '{print $3}' | cksum)"
    [ "${ord_a}" != "${ord_b}" ] || die "関数の並びが A と B で同一（配置が変わっていない）" 1
    jq -n --arg a "${sha_a}" --arg b "${sha_b}" --arg sa "${sa}" --arg sb "${sb}" --arg oa "${ord_a%% *}" --arg ob "${ord_b%% *}" \
        '{method: "lld --shuffle-sections=.text*", seeds: {A: $sa, B: $sb}, sha256: {A: $a, A2: $a, B: $b}, symbol_order_cksum: {A: $oa, B: $ob}}' \
        >"${out}/build-variant.json"
    echo "build-arms: ${out}/bin/arm-{A,A2,B} を作成" >&2
}

# build-arms-commits: commit ごとにビルドして系統を作る（層 3 の退行判定用。注意: B・C は別 commit なので配置 shuffle はしない）。
# - SHA は 40 桁の小文字 16 進のみ。リポジトリに存在する commit に限る
# - B が A と同一バイナリなら計測しても意味がないため exit 3（呼び出し側が INCONCLUSIVE として記録する）
# shellcheck disable=SC2317,SC2329
abc_cleanup() {
    local l
    for l in A B C; do
        "${ABC_GIT}" -C "${ABC_REPO}" worktree remove --force "${ABC_OUT}/wt-${l}" >/dev/null 2>&1 || true
    done
    "${ABC_GIT}" -C "${ABC_REPO}" worktree prune >/dev/null 2>&1 || true
}
build_arms_commits() {
    local out="" base="" cur="" prev=""
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --out-dir | --base | --cur | --prev)
                [ "$#" -ge 2 ] || die "$1 には値が必要"
                case "$1" in --out-dir) out="$2" ;; --base) base="$2" ;; --cur) cur="$2" ;; --prev) prev="$2" ;; esac
                shift 2
                ;;
            *) die "不明な引数 $1" ;;
        esac
    done
    local s
    for s in "${base}" "${cur}" "${prev}"; do
        [ -z "${s}" ] || [[ "${s}" =~ ^[0-9a-f]{40}$ ]] || die "SHA は 40 桁の小文字 16 進"
    done
    [ -n "${out}" ] && [ -n "${base}" ] && [ -n "${cur}" ] || die "--out-dir・--base・--cur が必要"
    check_run_dir "${out}"
    [ ! -L "${out}" ] || die "--out-dir が symlink"
    if [ -e "${out}" ]; then
        [ -d "${out}" ] && [ -z "$(find "${out}" -mindepth 1 -print -quit)" ] || die "--out-dir は存在しないか空のディレクトリに限る"
    fi
    local repo cargo="${AA_CARGO:-cargo}" git_bin="${AA_GIT:-git}"
    repo="$("${git_bin}" -C "${BENCH_DIR}" rev-parse --show-toplevel)" || die "リポジトリを特定できない"
    mkdir -p "${out}/bin"
    # worktree へ cd してからビルドするため、相対パスの出力先は呼び出し時の場所を基準に絶対パスへ直す
    out="$(cd "${out}" && pwd -P)" || die "--out-dir を解決できない"
    local label sha wt
    local -a labels=(A:"${base}" B:"${cur}")
    [ -z "${prev}" ] || [ "${prev}" = "${base}" ] || labels+=(C:"${prev}")
    ABC_REPO="${repo}" ABC_OUT="${out}" ABC_GIT="${git_bin}"
    trap abc_cleanup EXIT
    for sha in "${labels[@]}"; do
        label="${sha%%:*}"
        sha="${sha#*:}"
        "${git_bin}" -C "${repo}" cat-file -e "${sha}^{commit}" 2>/dev/null || die "commit ${sha} がリポジトリに無い"
        wt="${out}/wt-${label}"
        "${git_bin}" -C "${repo}" worktree add --detach "${wt}" "${sha}" >/dev/null 2>&1 || die "worktree を作れない（${label}）"
        if ! (cd "${wt}" && CARGO_TARGET_DIR="${out}/target" "${cargo}" build --release --example core-bench -p fandhe-backend-core >"${out}/build-${label}.log" 2>&1); then
            die "ビルドに失敗（${label}。BLOCKED build_failed）" 4
        fi
        cp "${out}/target/release/examples/core-bench" "${out}/bin/arm-${label}"
    done
    cp "${out}/bin/arm-A" "${out}/bin/arm-A2"
    chmod +x "${out}"/bin/arm-*
    local sha_a sha_b
    sha_a="$(sha_of "${out}/bin/arm-A")"
    sha_b="$(sha_of "${out}/bin/arm-B")"
    jq -n --arg b "${base}" --arg c "${cur}" --arg p "${prev}" --arg a "${sha_a}" --arg bb "${sha_b}" \
        '{commits: {base: $b, cur: $c, prev: (if $p == "" then null else $p end)}, sha256: {A: $a, A2: $a, B: $bb}}' >"${out}/build-commits.json"
    [ "${sha_a}" != "${sha_b}" ] || die "cur が base と同一バイナリ（計測しない）" 3
    echo "build-arms-commits: ${out}/bin/arm-* を作成" >&2
}

MODE="${1:-}"
[ "$#" -gt 0 ] && shift
REMOTE_PY="${BENCH_DIR}/lib/aa_remote.py"
case "${MODE}" in
    serve | drive | assemble)
        if [ "${MODE}" = "assemble" ]; then
            # run-dir は symlink 経路を拒否する（新規ディレクトリのみの検査は aa_remote.py assemble が行う）
            prev=""
            for a in "$@"; do
                if [ "${prev}" = "--run-dir" ]; then check_run_dir "${a}"; fi
                prev="${a}"
            done
        fi
        exec python3 -I "${REMOTE_PY}" "${MODE}" "$@"
        ;;
    build-arms)
        build_arms "$@"
        exit $?
        ;;
    build-arms-commits)
        build_arms_commits "$@"
        exit $?
        ;;
esac
RUN_DIR="" PAIRS="" SEED="${SEED_BOOT_DEFAULT_SEED}" MAXS=16 OUT="" INPUT=""
if [ "${MODE}" = "--dry-run" ]; then
    MODE="dry-run"
fi
while [ "$#" -gt 0 ]; do
    case "$1" in
        --run-dir | --sessions-per-arm | --seed | --max-sessions | --out | --input)
            [ "$#" -ge 2 ] || die "$1 には値が必要" ;;
    esac
    case "$1" in
        --run-dir) RUN_DIR="${2:-}"; shift ;;
        --sessions-per-arm) PAIRS="${2:-}"; shift ;;
        --seed) SEED="${2:-}"; shift ;;
        --max-sessions) MAXS="${2:-}"; shift ;;
        --out) OUT="${2:-}"; shift ;;
        --input) INPUT="${2:-}"; shift ;;
        *) die "不明な引数 $1（--help 参照）" ;;
    esac
    shift
done

case "${MODE}" in
    -h | --help | help) usage; exit 0 ;;
    dry-run)
        int_arg "--sessions-per-arm" "${PAIRS:-x}"
        [ -n "${SEED}" ] || die "--seed が必要"
        [ "${PAIRS}" -ge 2 ] || die "--sessions-per-arm は 2 以上にしてください"
        py schedule --seed "${SEED}" --pairs "${PAIRS}"
        echo "子（run-probe.sh）へ渡す環境変数: SERVERS=fandhe WORKERS_LIST=\"${WORKERS_LIST}\" CONNS_LIST=\"${CONNS_LIST}\" PROBE_RUNS=1 EXCLUSIVE=0 FANDHE_BIN=<run-dir>/bin/arm-{A,B} OUT_DIR=<run-dir>/sessions/<連番>-<arm>"
        exit 0
        ;;
    render)
        [ -n "${INPUT}" ] || die "--input が必要"
        if [ "$(jq -r '.schema // empty' "${INPUT}" 2>/dev/null)" = "aa-mde/v2" ]; then
            python3 -E "${PY2}" render --input "${INPUT}"
        else
            py render --input "${INPUT}"
        fi
        exit $?
        ;;
    analyze)
        check_run_dir "${RUN_DIR}"
        check_run_files
        check_out_path "${OUT}"
        jq -e . "${RUN_DIR}/meta.json" >/dev/null || die "meta.json が不正"
        [ -n "${SEED}" ] || SEED="$(jq -r '.harness.seed' "${RUN_DIR}/meta.json")"
        blocked_events=0
        [ ! -f "${RUN_DIR}/blocked.jsonl" ] || blocked_events="$(grep -c . "${RUN_DIR}/blocked.jsonl" || true)"
        jq --slurpfile s "${RUN_DIR}/schedule.json" --argjson b "${blocked_events:-0}" \
            '.schedule = $s[0] | .harness.blocked_events = $b' "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.merged.json"
        if [ "$(jq -r '.harness.topology // empty' "${RUN_DIR}/meta.json")" = "two-host" ]; then
            cmp_args=(--compare A:A2)
            if jq -e '.harness.arms | index("B")' "${RUN_DIR}/meta.json" >/dev/null; then cmp_args+=(--compare A:B); fi
            # shellcheck disable=SC2086
            python3 -E "${PY2}" analyze --sessions "${RUN_DIR}/sessions.jsonl" --meta "${RUN_DIR}/meta.merged.json" --seed "${SEED}" "${cmp_args[@]}" ${AA_ANALYZE_ARGS:-} >"${OUT}.tmp"
            mv "${OUT}.tmp" "${OUT}"
            rm -f "${RUN_DIR}/meta.merged.json"
            exit 0
        fi
        # shellcheck disable=SC2086
        py analyze --sessions "${RUN_DIR}/sessions.jsonl" --meta "${RUN_DIR}/meta.merged.json" --seed "${SEED}" ${AA_ANALYZE_ARGS:-} >"${OUT}.tmp"
        mv "${OUT}.tmp" "${OUT}"
        rm -f "${RUN_DIR}/meta.merged.json"
        exit 0
        ;;
    run | resume | extend) ;;
    *) usage >&2; exit 2 ;;
esac

# --- run / resume ---------------------------------------------------------------------------

check_run_dir "${RUN_DIR}"
check_run_files
if [ "${MODE}" = "extend" ]; then
    int_arg "--sessions-per-arm" "${PAIRS:-x}"
    command -v jq >/dev/null 2>&1 || die "jq が必要"
    [ -f "${RUN_DIR}/schedule.json" ] && [ -f "${RUN_DIR}/meta.json" ] || die "schedule.json / meta.json が無い（先に run）"
    seed="$(jq -r '.harness.seed // empty' "${RUN_DIR}/meta.json")"
    py check-schedule --file "${RUN_DIR}/schedule.json" || die "schedule.json が不正"
    cur="$(jq -r '.sessions_per_arm' "${RUN_DIR}/schedule.json")"
    [ -n "${seed}" ] || die "meta.json に seed が無い"
    [ "${PAIRS}" -gt "${cur}" ] || die "--sessions-per-arm は現在の ${cur} より大きくしてください"
    ext="${RUN_DIR}/schedule.json.ext"
    [ ! -L "${ext}" ] || die "schedule.json.ext が symlink"
    py schedule --seed "${seed}" --pairs "${PAIRS}" >"${ext}"
    # 既存の順序が先頭にそのまま残ることを確かめてから差し替える。
    jq -e --slurpfile o "${RUN_DIR}/schedule.json" '.order[0:($o[0].order | length)] == $o[0].order' "${ext}" >/dev/null \
        || { rm -f "${ext}"; die "延長後の予定表の先頭が既存と一致しない" 1; }
    mv "${ext}" "${RUN_DIR}/schedule.json"
    jq --argjson n "${PAIRS}" '.harness.sessions_per_arm = $n' "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.json.tmp"
    mv "${RUN_DIR}/meta.json.tmp" "${RUN_DIR}/meta.json"
    echo "予定表を系統あたり ${PAIRS} 件へ延長した。resume で続きを実行する" >&2
    exit 0
fi
int_arg "--max-sessions" "${MAXS}"
DURATION_S="${PROBE_DURATION:-10}"
WARMUP_S="${PROBE_WARMUP:-2}"
if [ "${MODE}" = "resume" ]; then
    # 計測条件は run 時に meta.json へ保存した値へ固定する（環境変数では上書きしない）。
    [ -f "${RUN_DIR}/meta.json" ] || die "meta.json が無い（先に run）"
    WORKERS_LIST="$(jq -r '.harness.workers_list // empty' "${RUN_DIR}/meta.json")"
    CONNS_LIST="$(jq -r '.harness.conns_list // empty' "${RUN_DIR}/meta.json")"
    DURATION_S="$(jq -r '.harness.duration_s // empty' "${RUN_DIR}/meta.json")"
    WARMUP_S="$(jq -r '.harness.warmup_s // empty' "${RUN_DIR}/meta.json")"
    [ -n "${WORKERS_LIST}" ] && [ -n "${CONNS_LIST}" ] && [ -n "${DURATION_S}" ] && [ -n "${WARMUP_S}" ] || die "meta.json に計測条件が無い"
fi
for v in ${WORKERS_LIST} ${CONNS_LIST} "${DURATION_S}" "${WARMUP_S}"; do int_arg "計測条件（workers/conns/duration/warmup）の要素" "${v}"; done
command -v jq >/dev/null 2>&1 || die "jq が必要"
[ -x "${RUN_PROBE}" ] || [ -f "${RUN_PROBE}" ] || die "run-probe.sh が見つからない"

if [ "${MODE}" = "resume" ]; then
    # 静穏閾値は run 時の値へ固定する。現在の LOAD1_MAX と異なれば拒否する。
    saved_load="$(jq -r '.environment.quiesce_load1_max // empty' "${RUN_DIR}/meta.json")"
    [ -n "${saved_load}" ] || die "meta.json に quiesce_load1_max が無い"
    [ -z "${LOAD1_MAX:-}" ] || [ "${LOAD1_MAX}" = "${saved_load}" ] || die "LOAD1_MAX（${LOAD1_MAX}）が run 時の ${saved_load} と異なる"
    export LOAD1_MAX="${saved_load}"
fi
# shellcheck source=lib/exclusive.sh
source "${AA_EXCLUSIVE_LIB:-${BENCH_DIR}/lib/exclusive.sh}"
set -euo pipefail

# run-dir がリポジトリ内でも dirty 判定に自分の成果物が混ざらないよう、作成より前に取る。
harness_dirty=false
[ -z "$(git -C "${BENCH_DIR}" status --porcelain 2>/dev/null || true)" ] || harness_dirty=true

if [ "${MODE}" = "run" ]; then
    # run は新規の専用ディレクトリだけを受け付ける（既存の中身・symlink を引き継がない）。
    if [ -e "${RUN_DIR}" ]; then
        [ -d "${RUN_DIR}" ] && [ -z "$(ls -A "${RUN_DIR}")" ] || die "--run-dir は存在しないか空のディレクトリにしてください（run 済みなら resume）"
    fi
fi
mkdir -p "${RUN_DIR}/sessions" "${RUN_DIR}/bin"

if [ "${MODE}" = "run" ]; then
    int_arg "--sessions-per-arm" "${PAIRS:-x}"
    [ "${PAIRS}" -ge 2 ] || die "--sessions-per-arm は 2 以上にしてください"
    [ -n "${SEED}" ] || die "--seed が必要"
    SRC_BIN="${FANDHE_BIN:-}"
    if [ -z "${SRC_BIN}" ]; then
        # common.sh は TARGET_URL 等を export するため、子へ伝播しないようサブシェルで取る。
        # shellcheck source=lib/common.sh
        SRC_BIN="$(source "${BENCH_DIR}/lib/common.sh" >/dev/null 2>&1; echo "${BENCH_TARGET_DIR}/release/examples/core-bench")"
    fi
    [ -x "${SRC_BIN}" ] || die "core-bench が無い。先に cargo build --release --example core-bench -p fandhe-backend-core"
    cp "${SRC_BIN}" "${RUN_DIR}/bin/arm-A"
    cp "${SRC_BIN}" "${RUN_DIR}/bin/arm-B"
    chmod +x "${RUN_DIR}/bin/arm-A" "${RUN_DIR}/bin/arm-B"
    SHA_A="$(sha_of "${RUN_DIR}/bin/arm-A")"
    SHA_B="$(sha_of "${RUN_DIR}/bin/arm-B")"
    [ "${SHA_A}" = "${SHA_B}" ] || die "arm-A と arm-B の sha256 が一致しない" 1
    py schedule --seed "${SEED}" --pairs "${PAIRS}" >"${RUN_DIR}/schedule.json"
    harness_commit="$(git -C "${BENCH_DIR}" rev-parse HEAD 2>/dev/null || echo unknown)"
    jq -n --arg sha "${SHA_A}" --arg commit "${harness_commit}" --argjson dirty "${harness_dirty}" \
        --arg seed "${SEED}" --argjson pairs "${PAIRS}" \
        --arg wl "${WORKERS_LIST}" --arg cl "${CONNS_LIST}" --arg load "${LOAD1_MAX}" \
        --arg dur "${DURATION_S}" --arg warm "${WARMUP_S}" \
        '{harness: {commit: $commit, dirty: $dirty, seed: $seed, sessions_per_arm: $pairs, workers_list: $wl, conns_list: $cl,
                    duration_s: $dur, warmup_s: $warm},
          environment: {binary_sha256: $sha, quiesce_load1_max: $load},
          schedule: {}}' >"${RUN_DIR}/meta.json"
else
    [ -f "${RUN_DIR}/schedule.json" ] || die "schedule.json が無い（先に run）"
    py check-schedule --file "${RUN_DIR}/schedule.json" || die "schedule.json が不正（index/arm の検証に失敗）"
    # 計測に使う 2 系統のバイナリが run 時と同一であることを確かめる（差し替え検知）。
    want_sha="$(jq -r '.environment.binary_sha256 // empty' "${RUN_DIR}/meta.json")"
    [ -n "${want_sha}" ] || die "meta.json に binary_sha256 が無い"
    for arm in A B; do
        [ -f "${RUN_DIR}/bin/arm-${arm}" ] && [ -x "${RUN_DIR}/bin/arm-${arm}" ] || die "bin/arm-${arm} が無い（resume 不可）" 1
        have_sha="$(sha_of "${RUN_DIR}/bin/arm-${arm}")"
        [ "${have_sha}" = "${want_sha}" ] || die "bin/arm-${arm} の sha256 が meta.json と一致しない" 1
    done
fi
touch "${RUN_DIR}/sessions.jsonl"

acquire_exclusive_lock || die "専有ロックを取得できない（BLOCKED）"

done_count=0
total="$(jq '.order | length' "${RUN_DIR}/schedule.json")"
while IFS=$'\t' read -r idx arm; do
    # 多重防御: 予定表の値はパスへ連結する前に再検査する。
    [[ "${idx}" =~ ^[0-9]+$ ]] && [[ "${arm}" =~ ^[AB]$ ]] || die "schedule.json の index/arm が不正"
    found="$(jq -c --argjson i "${idx}" 'select(.session == $i)' "${RUN_DIR}/sessions.jsonl" 2>/dev/null || true)"
    if [ -n "${found}" ]; then
        continue
    fi
    [ "${done_count}" -lt "${MAXS}" ] || break
    if ! wait_for_quiescence; then
        echo "BLOCKED: セッション ${idx} の直前に静穏を確認できない。resume で続きから再開できる" >&2
        printf '{"session":%s,"arm":"%s","blocked":true,"points":[]}\n' "${idx}" "${arm}" >>"${RUN_DIR}/blocked.jsonl"
        exit 2
    fi
    sdir="${RUN_DIR}/sessions/$(printf '%04d' "${idx}")-${arm}"
    check_run_files  # 子の起動直前にも再検査（計測中の差し込みを拒否）
    [ ! -L "${sdir}" ] || die "${sdir##*/} が symlink"
    echo "セッション ${idx}/${total} arm=${arm}" >&2
    if ! SERVERS=fandhe WORKERS_LIST="${WORKERS_LIST}" CONNS_LIST="${CONNS_LIST}" PROBE_RUNS=1 EXCLUSIVE=0 \
        PROBE_DURATION="${DURATION_S}" PROBE_WARMUP="${WARMUP_S}" FANDHE_BIN="${RUN_DIR}/bin/arm-${arm}" OUT_DIR="${sdir}" bash "${RUN_PROBE}" >"${RUN_DIR}/sessions/last.log" 2>&1; then
        echo "エラー: run-probe.sh が失敗（${RUN_DIR}/sessions/last.log）" >&2
        exit 1
    fi
    load="$(awk -F= '$1 == "snapshot_loadavg1" { print $2 }' "${sdir}/raw/env-before.txt" 2>/dev/null || true)"
    [[ "${load}" =~ ^[0-9.]+$ ]] || load=""
    jq -c --argjson i "${idx}" --arg arm "${arm}" --arg load "${load}" '
      def clean: if . == null then null else (tostring | gsub("[/~]"; "_") | gsub("\\.\\."; "_") | .[0:80]) end;
      {session: $i, arm: $arm, order_index: $i,
       loadavg_before: (if $load == "" then null else ($load | tonumber) end),
       points: [.points[] | {
         workers, conns, valid, invalid_reason: (.invalid_reason | clean),
         worker_util, oha_cores, server_cpu_us_per_req, rps, machine_cpu_us_per_req, p99_ms,
         pinned_busy_pct, pinned_topn_min_busy_pct,
         machine: {busy_pct: .machine.busy_pct, softirq_pct: .machine.softirq_pct,
                   steal_pct: (if (.machine.window_jiffies // 0) > 0 then 100 * .machine.delta_jiffies.steal / .machine.window_jiffies else null end)}
       } | del(..|nulls)]}' "${sdir}/result.json" >>"${RUN_DIR}/sessions.jsonl"
    # 環境は許可リストの項目だけを meta へ写す（ホスト名・IP・パスは含めない）。
    jq --slurpfile r "${sdir}/result.json" '
      .environment += ($r[0].environment | {commit, dirty, kernel, arch, cpu_model, ncpu, virtualization, governor, oha, jq, rustc, tokio, ulimit_n, somaxconn})
      | .schedule = {file: "schedule.json"}' "${RUN_DIR}/meta.json" >"${RUN_DIR}/meta.json.tmp"
    mv "${RUN_DIR}/meta.json.tmp" "${RUN_DIR}/meta.json"
    done_count=$((done_count + 1))
done < <(jq -r '.order[] | [.index, .arm] | @tsv' "${RUN_DIR}/schedule.json")

release_exclusive_lock
remaining=$((total - $(grep -c . "${RUN_DIR}/sessions.jsonl" || true)))
echo "今回 ${done_count} 件を実行。残り ${remaining} 件" >&2
exit 0

#!/usr/bin/env bash
# s3-vm.sh: 使い捨て VM 上で S3 の 1 回ぶん（実行）を進める。benches/infra/run.sh の detach から呼ぶ（手元では実行しない）。
# - サブコマンド:
#   first --rounds N --m5-rounds M --seed S [--run-sessions K] [--server-cpus C --loadgen-cpus C] [--install-oha]
#       実行 1。腕をビルドして検査し、s3-measure.sh run で計測を始める（run-dir は ~/s3-run）
#   next --tar T --manifest M --expect-tar-sha256 H [--run-sessions K] [--install-oha]    （T・M は ~/fandhe-backend からの相対パス。例 ../s3-carry/s3-run-1.tar）
#       実行 2 以降。持ち越した tar を s3-carry.sh unpack で照合・展開し、s3-measure.sh resume --next-run で続きを測る。
#       照合に失敗したら計測しない（fail-closed）
#   again [--run-sessions K]
#       同じ VM での続き（BLOCKED で止まった後など）。実行番号は進めない。--run-sessions は first / next と同じ値を渡す（この実行の記録済みぶんは数えない）
#   pack      計測の終了後に run-dir を ~/s3-out/s3-run-<N>.{tar,manifest} へ梱包し、要約 JSON を標準出力に 1 行出す
#   status    run-dir の実行ごとの件数を JSON で標準出力に出す（短い ssh で呼ぶ）
# - 計測の件数は --run-sessions（この実行で記録する件数の合計）で決める。M1/M3 の 1 ラウンドは腕の数（5）で、ラウンドの途中で分けない
# - 環境変数（テスト用）: S3_VM_BUILD_ARMS（腕のビルドを置き換えるコマンド。引数は書き出し先）
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUN_DIR="${HOME}/s3-run"
ARMS_DIR="${HOME}/s3-arms"
OUT_DIR="${HOME}/s3-out"
ARMS="base derived-flags sync-direct s3-time"

die() { echo "s3-vm.sh: $1" >&2; exit "${2:-1}"; }

# oha 1.15.0 の確認と導入。bootstrap.sh（run.sh prepare）は oha を入れないため、新しい VM で測る first・next の両方が通す。
# 版が違う・無い場合は、--install-oha があれば cargo で導入し、導入後に版を確かめ直す。無ければ止まる（計測を始めない）。
ensure_oha() {
    local want="oha 1.15.0"
    [ "$(oha --version 2>/dev/null || true)" != "${want}" ] || return 0
    [ "${INSTALL_OHA}" = 1 ] || die "${want} が要る（--install-oha で導入する）" 2
    cargo install --locked oha --version 1.15.0 >&2 || die "oha の導入に失敗"
    [ "$(oha --version 2>/dev/null || true)" = "${want}" ] || die "oha の導入後も ${want} にならない"
}

CMD="${1:-}"
[ "$#" -gt 0 ] && shift
ROUNDS="" ROUNDS5="" SEED="" RUN_SESSIONS="" SCPU="" LCPU="" INSTALL_OHA=0 TAR="" MANI="" EXPECT=""
while [ "$#" -gt 0 ]; do
    if [ "$1" = --install-oha ]; then INSTALL_OHA=1; shift; continue; fi
    [ "$#" -ge 2 ] || die "$1 には値が必要" 2
    case "$1" in
        --rounds) ROUNDS="$2" ;;
        --m5-rounds) ROUNDS5="$2" ;;
        --seed) SEED="$2" ;;
        --run-sessions) RUN_SESSIONS="$2" ;;
        --server-cpus) SCPU="$2" ;;
        --loadgen-cpus) LCPU="$2" ;;
        --tar) TAR="$2" ;;
        --manifest) MANI="$2" ;;
        --expect-tar-sha256) EXPECT="$2" ;;
        *) die "不明な引数 $1" 2 ;;
    esac
    shift 2
done

sess_args=()
[ -z "${RUN_SESSIONS}" ] || { [[ "${RUN_SESSIONS}" =~ ^[0-9]+$ ]] || die "--run-sessions は整数" 2; sess_args=(--run-sessions "${RUN_SESSIONS}"); }
# 1 回の呼び出しの上限は --run-sessions に任せる（--max-sessions の既定 16 で打ち切られないよう十分大きくする）
sess_args+=(--max-sessions 100000)

case "${CMD}" in
    first)
        [[ "${ROUNDS}" =~ ^[0-9]+$ ]] && [[ "${ROUNDS5}" =~ ^[0-9]+$ ]] && [ -n "${SEED}" ] || die "--rounds / --m5-rounds / --seed が必要" 2
        [ ! -e "${RUN_DIR}" ] || die "${RUN_DIR} が既にある（実行 1 は空の VM で行う。続きは next）" 2
        [ ! -e "${ARMS_DIR}" ] || die "${ARMS_DIR} が既にある（空の VM で行う）" 2
        ensure_oha
        if [ -n "${S3_VM_BUILD_ARMS:-}" ]; then
            "${S3_VM_BUILD_ARMS}" "${ARMS_DIR}"
        else
            base="$(tr -d '[:space:]' <"${HERE}/../derived-flags/BASE")"
            git -C "${HERE}" fetch --quiet origin "${base}" 2>/dev/null || true
            mkdir -p "${ARMS_DIR}"
            for a in ${ARMS}; do bash "${HERE}/build-arms.sh" arm "${a}" --out "${ARMS_DIR}"; done
            bash "${HERE}/build-arms.sh" finalize --out "${ARMS_DIR}"
        fi
        S3_SERVER_CPUS="${SCPU}" S3_LOADGEN_CPUS="${LCPU}" bash "${HERE}/s3-measure.sh" run --run-dir "${RUN_DIR}" --arms-dir "${ARMS_DIR}" \
            --rounds "${ROUNDS}" --m5-rounds "${ROUNDS5}" --seed "${SEED}" "${sess_args[@]}"
        ;;
    next)
        [ -n "${TAR}" ] && [ -n "${MANI}" ] && [ -n "${EXPECT}" ] || die "--tar / --manifest / --expect-tar-sha256 が必要" 2
        [ ! -e "${RUN_DIR}" ] || die "${RUN_DIR} が既にある（持ち越しの展開先は空の VM）" 2
        ensure_oha
        bash "${HERE}/s3-carry.sh" unpack --tar "${TAR}" --manifest "${MANI}" --expect-tar-sha256 "${EXPECT}" --run-dir "${RUN_DIR}" \
            || die "持ち越しの照合に失敗したため再開しない"
        bash "${HERE}/s3-measure.sh" resume --run-dir "${RUN_DIR}" --next-run "${sess_args[@]}"
        ;;
    again)
        # 同じ VM での続き（BLOCKED = rc 2 の後など）。実行番号は進めない。別の VM では拒否される（--next-run が要る）
        [ -f "${RUN_DIR}/meta.json" ] || die "${RUN_DIR} が無い（先に first / next）" 2
        bash "${HERE}/s3-measure.sh" resume --run-dir "${RUN_DIR}" "${sess_args[@]}"
        ;;
    pack)
        bash "${HERE}/s3-carry.sh" pack --run-dir "${RUN_DIR}" --out-dir "${OUT_DIR}"
        ;;
    status)
        [ -f "${RUN_DIR}/meta.json" ] || { echo '{"run_dir":false}'; exit 0; }
        n13="$(grep -c . "${RUN_DIR}/sessions.jsonl" 2>/dev/null || true)"; n5="$(grep -c . "${RUN_DIR}/m5.jsonl" 2>/dev/null || true)"
        jq -c --argjson m13 "${n13:-0}" --argjson m5 "${n5:-0}" \
            '{run_dir: true, current_run: .runs[-1].run, m13: $m13, m5: $m5}' "${RUN_DIR}/meta.json"
        ;;
    *) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac

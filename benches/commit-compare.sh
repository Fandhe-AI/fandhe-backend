#!/usr/bin/env bash
# commit-compare.sh: 2 つの commit の fandhe を同一 VM 組・同一セッション内で actix と交互に測り、RPS 比の食い違いを切り分ける（イシュー #1263）。手動専用（CI には配線しない）。
# 腕: fandhe-a（commit A）・fandhe-b（commit B）・fandhe-bb（fandhe-b の byte 同一コピー = A/A 番兵）・actix。--extra で fandhe- の腕を足せる（commit 分解用）。
# - build --a SHA --b SHA [--extra 名前=SHA]...: サーバ VM。commit ごとに git worktree を作り、bench-compare プロファイルで core-bench をビルドする。
#            actix-ref は B の木から 1 本（A の木からも参考に 1 本）。各実行ファイルの sha256 を build-ref.json に残す
# - pack / unpack: サーバ VM。ビルド成果物を tar.gz に固める / 展開して sha256 を照合し、番兵を作り直す（別の VM 組へ使い回すため。run.sh get / put で運ぶ）
# - verify-build: サーバ VM。来歴と実バイナリの sha256 を照合する
# - perf-setup: サーバ VM。perf を準備し、serve と同じ条件で試し採りする。採れなければ（perf なし・権限不足・サンプル 0 件）非 0。run --profile が計測の前に呼ぶ
# - serve:   サーバ VM。全腕を CPU 固定（既定 1,2）で起動する制御エージェント（baseline_2host.py serve。RESTART 対応）
# - drive-sessions:      負荷生成 VM。large-ka・c=256 を 1 窓 10 秒（warmup 2 秒）で、毎回サーバを再起動し腕の順序を回転・反転して N セッション（CC_SESSIONS、既定 24）
# - drive-slice "<腕...>": 負荷生成 VM。#1091 方式（--sessions なし、腕ごとに 3 窓の中央値）。スライス 1 = fandhe の腕、スライス 2 = actix と分けて呼ぶ
# - run <run-id> --out-dir D --a SHA --b SHA [--extra ...] [--bins-tar F] [--slices] [--sessions N] [--profile on|ab] [--dry-run]: 作成済みの VM 組に対し
#            ビルド（または --bins-tar の展開）→ 来歴の照合 → セッション → （--slices なら）スライス → 回収 → 集計。VM・NAT の作成と削除は呼び出し側（benches/infra/README.md）。
#            --profile on|ab: セッションの窓ごとに perf と VM の指標を採り、${out}/profile/sessions.tar.gz へ回収する（診断用、#1311）。
#            計測の前に perf-setup を行い、採取できなければ計測を始めずに非 0 で止まる（#1330）。
#            --bins-tar が無ければビルド後にそこへ回収し、あれば put して展開する（2 組目以降の使い回し。sha256 を照合する）
# - refs-check --a SHA --b SHA: 手元。両 commit 間で actix-ref のビルドに効く差が無いかを git の中身から確かめる（終了コード 1 = 差あり）
# - arms: 検証済みの腕の並び（CC_ARMS または既定）を表示する
# - analyze --pair <セッション dir>[,<スライス dir>]...: 手元。比のセッション中央値・組間のばらつき・A/A 幅を出す（lib/commit_compare.py）
# - 手順・結果: benches/reports/issue1263-commit-compare.md
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
PY="${BENCH_DIR}/lib/commit_compare.py"
BASELINE="${BENCH_DIR}/baseline-2host.sh"
WORK="${COMMIT_COMPARE_DIR:-${HOME}/commit-compare}"
TAR_NAME="commit-compare-bins.tar.gz"
case "${WORK}" in /*) ;; *) echo "エラー: COMMIT_COMPARE_DIR は絶対パス" >&2; exit 2 ;; esac
case "${WORK}" in *..* | */) echo "エラー: COMMIT_COMPARE_DIR に .. や末尾の / は使えない" >&2; exit 2 ;; esac
SESSIONS="${CC_SESSIONS:-24}"
CELL="large-ka"
CONNS=256
BASE_ARMS="fandhe-a fandhe-b fandhe-bb actix"
# サーバを固定する CPU。serve の採取（perf record -C）と perf-setup の試し採りは同じ CPU を使う
SERVER_CPUS="${BASELINE_SERVER_CPUS:-1,2}"

die_usage() { echo "エラー: $*" >&2; exit 2; }
# shellcheck source=lib/profile-collect.sh
source "${BENCH_DIR}/lib/profile-collect.sh"
# shellcheck source=lib/perf-setup.sh
source "${BENCH_DIR}/lib/perf-setup.sh"
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
# shellcheck disable=SC1091
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }
[[ "${SESSIONS}" =~ ^[1-9][0-9]{0,3}$ ]] || die_usage "CC_SESSIONS は正の整数"

arm_ok() { [[ "$1" =~ ^[a-z][a-z0-9-]{2,13}$ ]]; }
# 腕の並び（空白区切り）。CC_ARMS（カンマ区切り）があればそれ、無ければ既定。ポートはこの並び順で割り当たるため、サーバと負荷生成機で一致させる
arms_list() {
    local a
    if [ -n "${CC_ARMS:-}" ]; then
        IFS=',' read -r -a _arms <<<"${CC_ARMS}"
    else
        read -r -a _arms <<<"${BASE_ARMS}"
    fi
    [ "${#_arms[@]}" -ge 3 ] || die_usage "腕は 3 本以上（fandhe-b・actix と比べる腕）"
    for a in "${_arms[@]}"; do arm_ok "${a}" || die_usage "腕の名前が不正: ${a}"; done
    # 配列の置換は要素ごとにかかるため、文字列にせず各要素との完全一致で必須の腕を探す
    local need found
    for need in fandhe-b actix; do
        found=0
        for a in "${_arms[@]}"; do [ "${a}" != "${need}" ] || found=1; done
        [ "${found}" = 1 ] || die_usage "CC_ARMS に ${need} が無い"
    done
    [ "$(printf '%s\n' "${_arms[@]}" | sort -u | wc -l | tr -d ' ')" = "${#_arms[@]}" ] || die_usage "CC_ARMS に重複がある"
    printf '%s\n' "${_arms[*]}"
}

# --- build（サーバ VM） --------------------------------------------------------------------------

resolve_commit() { # <rev> -> 40 桁。無ければ origin から取る
    local rev="$1" full
    [[ "${rev}" =~ ^[0-9a-f]{7,40}$ ]] || die_usage "commit は 16 進数の SHA（7〜40 桁）: ${rev}"
    full="$(git -C "${REPO_ROOT}" rev-parse --verify --quiet "${rev}^{commit}" || true)"
    if [ -z "${full}" ]; then
        git -C "${REPO_ROOT}" fetch --quiet origin "${rev}" 2>/dev/null || git -C "${REPO_ROOT}" fetch --quiet origin
        full="$(git -C "${REPO_ROOT}" rev-parse --verify --quiet "${rev}^{commit}" || true)"
    fi
    [[ "${full}" =~ ^[0-9a-f]{40}$ ]] || die_usage "commit を解決できない: ${rev}"
    printf '%s\n' "${full}"
}

worktree_clean() { # <dir> <名前>
    local st
    st="$(git -C "$1" status --porcelain --untracked-files=all)" || { echo "エラー: $2 の git status に失敗" >&2; return 1; }
    [ -z "${st}" ] || { echo "エラー: worktree $2 に未コミット変更か未追跡ファイルがある。削除して作り直す（${WORK}/src/$2）" >&2; return 1; }
}

# worktree を作り、その木のビルド設定の検査・ビルドをする。標準出力はビルドした実行ファイルのパス。
# コマンド置換の中では errexit が効かないため、各段で明示的に失敗を返す（成功したときだけパスを出す）。呼び出し側も `|| die` で受ける
build_tree() { # <名前> <commit> <core|actix>
    local name="$1" commit="$2" kind="$3" dir="${WORK}/src/$1" tdir="${WORK}/t-$1-$3"
    if [ ! -d "${dir}" ]; then
        git -C "${REPO_ROOT}" worktree add --detach "${dir}" "${commit}" >&2 || return 1
    fi
    [ "$(git -C "${dir}" rev-parse HEAD)" = "${commit}" ] || { echo "エラー: worktree ${name} が ${commit} でない" >&2; return 1; }
    # 再利用する worktree に未コミット変更・未追跡ファイルがあると、その内容を commit の成果物として来歴に残してしまう。ビルド前後で拒否する
    worktree_clean "${dir}" "${name}" || return 1
    (
        cd "${dir}" || exit 1
        # shellcheck disable=SC2030 # build-profile.sh は REPO_ROOT をその木に向ける前提。サブシェル内だけの変更で足りる
        export REPO_ROOT="${dir}"
        # shellcheck source=lib/build-profile.sh
        # shellcheck disable=SC1091
        source "${dir}/benches/lib/build-profile.sh" || exit 1
        bp_check >/dev/null || { echo "エラー: ${name} のビルド設定の検査に失敗" >&2; exit 1; }
        export CARGO_TARGET_DIR="${tdir}"
        if [ "${kind}" = core ]; then
            cargo build --profile "${BP_PROFILE_NAME}" --locked -p fandhe-backend-core --example core-bench >&2 || exit 1
            [ -x "${tdir}/${BP_PROFILE_NAME}/examples/core-bench" ] || exit 1
            worktree_clean "${dir}" "${name}" || exit 1
            echo "${tdir}/${BP_PROFILE_NAME}/examples/core-bench"
        else
            cargo build --profile "${BP_PROFILE_NAME}" --locked --manifest-path benches/refs/Cargo.toml -p actix-ref >&2 || exit 1
            [ -x "${tdir}/${BP_PROFILE_NAME}/actix-ref" ] || exit 1
            worktree_clean "${dir}" "${name}" || exit 1
            echo "${tdir}/${BP_PROFILE_NAME}/actix-ref"
        fi
    )
}

cmd_build() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build は Linux のサーバ VM で実行する"
    local a="" b="" extras=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --a) a="${2:-}"; shift 2 ;;
            --b) b="${2:-}"; shift 2 ;;
            --extra) extras+=("${2:-}"); shift 2 ;;
            *) die_usage "build: 未知の引数 $1" ;;
        esac
    done
    [ -n "${a}" ] && [ -n "${b}" ] || die_usage "build: --a と --b が必要"
    # 長いビルドの前に --extra の名前（形式・予約・重複）を検査する
    local pre pre_seen=""
    for pre in ${extras[@]+"${extras[@]}"}; do
        if [[ "${pre%%=*}" != fandhe-* ]] || ! arm_ok "${pre%%=*}"; then die_usage "--extra の名前が不正: ${pre%%=*}"; fi
        case "${pre%%=*}" in fandhe-a | fandhe-b | fandhe-bb) die_usage "--extra の名前が予約済み: ${pre%%=*}" ;; esac
        case " ${pre_seen} " in *" ${pre%%=*} "*) die_usage "--extra の名前が重複: ${pre%%=*}" ;; esac
        pre_seen="${pre_seen} ${pre%%=*}"
    done
    a="$(resolve_commit "${a}")"
    b="$(resolve_commit "${b}")"
    mkdir -p "${WORK}/bin"
    rm -f "${WORK}/bin/"* "${WORK}/build-ref.json" "${WORK}/bins-compare"
    local arms=() p
    p="$(build_tree a "${a}" core)" || die_usage "A のビルドに失敗"; cp "${p}" "${WORK}/bin/fandhe-a"; arms+=("fandhe-a=${a}=${WORK}/bin/fandhe-a")
    p="$(build_tree b "${b}" core)" || die_usage "B のビルドに失敗"; cp "${p}" "${WORK}/bin/fandhe-b"; arms+=("fandhe-b=${b}=${WORK}/bin/fandhe-b")
    cp "${WORK}/bin/fandhe-b" "${WORK}/bin/fandhe-bb"
    cmp -s "${WORK}/bin/fandhe-b" "${WORK}/bin/fandhe-bb" || die_usage "番兵が fandhe-b と byte 同一でない"
    arms+=("fandhe-bb=${b}=${WORK}/bin/fandhe-bb")
    local x xn xs seen_extra=""
    for x in ${extras[@]+"${extras[@]}"}; do
        xn="${x%%=*}"; xs="${x#*=}"
        case " ${seen_extra} " in *" ${xn} "*) die_usage "--extra の名前が重複: ${xn}" ;; esac
        seen_extra="${seen_extra} ${xn}"
        [[ "${xn}" == fandhe-* ]] && arm_ok "${xn}" && [ "${xn}" != fandhe-a ] && [ "${xn}" != fandhe-b ] && [ "${xn}" != fandhe-bb ] || die_usage "--extra の名前が不正: ${xn}"
        xs="$(resolve_commit "${xs}")"
        p="$(build_tree "x-${xn}" "${xs}" core)" || die_usage "${xn} のビルドに失敗"; cp "${p}" "${WORK}/bin/${xn}"; arms+=("${xn}=${xs}=${WORK}/bin/${xn}")
    done
    p="$(build_tree b "${b}" actix)" || die_usage "actix-ref のビルドに失敗"; cp "${p}" "${WORK}/bin/actix"; arms+=("actix=${b}=${WORK}/bin/actix")
    # 参考: A の木の actix-ref。パスが埋め込まれるため byte 一致しないのが普通で、一致しなくても異常ではない（記録だけ）
    local actix_a=""
    p="$(build_tree a "${a}" actix)" && actix_a="$(sha256_of "${p}")" || actix_a="build-failed"
    local metas=("rustc_a=$(cd "${WORK}/src/a" && rustc -vV | tr '\n' ';')" "rustc_b=$(cd "${WORK}/src/b" && rustc -vV | tr '\n' ';')"
        "actix_ref_built_at_a_sha256=${actix_a}" "actix_ref_source=B" "built_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)")
    local m=() i
    for i in "${metas[@]}"; do m+=(--meta "${i}"); done
    local args=() s
    for s in "${arms[@]}"; do args+=(--arm "${s}"); done
    python3 -I "${PY}" write-ref "${args[@]}" "${m[@]}" --out "${WORK}/build-ref.json"
    write_bins
    echo "build 完了: $(python3 -I "${PY}" verify-ref --ref "${WORK}/build-ref.json" --bins "$(cat "${WORK}/bins-compare")")"
}

sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

# 来歴の腕の並びで bins-compare（名前=パス,...）を作る。actix は最後
write_bins() {
    python3 -I "${PY}" bins-line --ref "${WORK}/build-ref.json" --dir "${WORK}" >"${WORK}/bins-compare" || { rm -f "${WORK}/bins-compare"; die_usage "来歴の腕名が不正"; }
}

cmd_verify_build() {
    [ -r "${WORK}/build-ref.json" ] && [ -r "${WORK}/bins-compare" ] || die_usage "先に build か unpack を実行する"
    python3 -I "${PY}" verify-ref --ref "${WORK}/build-ref.json" --bins "$(cat "${WORK}/bins-compare")"
}

cmd_pack() {
    [ -r "${WORK}/build-ref.json" ] || die_usage "先に build を実行する"
    cmd_verify_build >/dev/null || die_usage "pack: 来歴の照合に失敗"
    local names
    names="$(python3 -I "${PY}" bins-line --ref "${WORK}/build-ref.json" --dir "${WORK}" --format pack)" || die_usage "来歴の腕名が不正"
    # shellcheck disable=SC2086 # 名前は検証済みの英数字・- のみ
    tar -C "${WORK}" -czf "${HOME}/${TAR_NAME}" build-ref.json ${names}
    echo "pack 完了: ${HOME}/${TAR_NAME}（sha256 $(sha256_of "${HOME}/${TAR_NAME}")）"
}

cmd_unpack() {
    local tar_path="${HOME}/${TAR_NAME}" listing names bad
    [ -f "${tar_path}" ] && [ ! -L "${tar_path}" ] || die_usage "unpack: ${TAR_NAME} がホームに無い（run.sh put で送る）"
    listing="$(tar -tvzf "${tar_path}")" || die_usage "unpack: tar を読めない"
    ! grep -qv '^-' <<<"${listing}" || die_usage "unpack: 通常ファイル以外が含まれる"
    names="$(tar -tzf "${tar_path}")"
    bad="$(printf '%s\n' "${names}" | grep -Ev '^(build-ref\.json|bin/[a-z][a-z0-9-]{2,13})$' || true)"
    [ -z "${bad}" ] || die_usage "unpack: 許可外のパスが含まれる"
    rm -rf "${WORK:?}/bin" "${WORK}/build-ref.json" "${WORK}/bins-compare"
    mkdir -p "${WORK}"
    tar -xzf "${tar_path}" -C "${WORK}" --no-same-owner
    chmod +x "${WORK}"/bin/*
    cp "${WORK}/bin/fandhe-b" "${WORK}/bin/fandhe-bb"
    write_bins
    local verified
    verified="$(cmd_verify_build)" || die_usage "unpack: 来歴の sha256 照合に失敗した（破損した成果物）"
    echo "unpack 完了: ${verified}"
}

# --- serve / drive -------------------------------------------------------------------------------

# serve --profile の採取は sudo なしの perf なので、試し採りも sudo なしで行い権限不足を見つける
cmd_perf_setup() {
    [ "$(uname -s)" = Linux ] || die_usage "perf-setup は Linux のサーバ VM で実行する"
    perf_setup
    perf_probe "${SERVER_CPUS}" || die_usage "perf で採取できない（未導入・権限不足・イベント不可・サンプル 0 件）"
}

cmd_serve() {
    local ip topo
    ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
    [ -n "${ip}" ] || die_usage "自分の内部 IP を取得できない"
    [ -r "${WORK}/bins-compare" ] || die_usage "先に build か unpack を実行する"
    topo="$(lscpu -p=CPU,CORE,SOCKET 2>/dev/null | grep -v '^#' | tr '\n' ' ' || true)"
    ulimit -n 65536 2>/dev/null || true
    local names
    names="$(sed 's/=[^,]*//g' "${WORK}/bins-compare")"
    BL_IMPLS="${names}" exec python3 -I "${BENCH_DIR}/lib/baseline_2host.py" serve --bind "${ip}" --cpus "${SERVER_CPUS}" \
        --bins "$(cat "${WORK}/bins-compare")" --topology "${topo}" --pidfile "${HOME}/commit-compare-serve.pid" "$@"
}

cmd_drive_sessions() {
    local arms csv
    arms="$(arms_list)"; csv="${arms// /,}"
    BL_IMPLS="${csv}" exec bash "${BASELINE}" drive --impls "${arms}" --cells "${CELL}" --conns "${CONNS}" --duration 10 --warmup 2 \
        --sessions "${SESSIONS}" --runs 1 --open-runs 0 --perf-secs 0 "$@"
}

cmd_drive_slice() {
    local sel="${1:-}" arms csv x
    [ -n "${sel}" ] || die_usage "drive-slice: 測る腕を 1 つの引数（空白区切り）で渡す"
    shift
    arms="$(arms_list)"; csv="${arms// /,}"
    for x in ${sel}; do
        case " ${arms} " in *" ${x} "*) ;; *) die_usage "drive-slice: 腕 ${x} は CC_ARMS に無い" ;; esac
    done
    BL_IMPLS="${csv}" exec bash "${BASELINE}" drive --impls "${sel}" --cells "${CELL}" --conns "${CONNS}" --duration 10 --warmup 2 \
        --runs 3 --rounds 1 --open-runs 0 --perf-secs 0 "$@"
}

# --- 手元 ----------------------------------------------------------------------------------------

cmd_refs_check() {
    local a="" b=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --a) a="${2:-}"; shift 2 ;;
            --b) b="${2:-}"; shift 2 ;;
            *) die_usage "refs-check: 未知の引数 $1" ;;
        esac
    done
    [ -n "${a}" ] && [ -n "${b}" ] || die_usage "refs-check: --a と --b が必要"
    # shellcheck disable=SC2031 # 上の REPO_ROOT の変更はサブシェル内だけ
    exec python3 -I "${PY}" refs-check --repo "${REPO_ROOT}" --a "${a}" --b "${b}"
}

cmd_analyze() { python3 -I "${PY}" analyze "$@"; }

# --- run: 作成済みの VM 組で回す ------------------------------------------------------------------

# 回収したログが完了している（client・server の両方が空でなく、client が完了 META を持つ）
slice_ok() { [ -s "$1" ] && [ -s "$2" ] && grep -q '"client_done"' "$1"; }

cmd_run() {
    local id="" out="" a="" b="" tarf="" slices=0 dry=0 n="${SESSIONS}" prof="" extras=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --out-dir) out="${2:-}"; shift 2 ;;
            --a) a="${2:-}"; shift 2 ;;
            --b) b="${2:-}"; shift 2 ;;
            --extra) extras+=("${2:-}"); shift 2 ;;
            --bins-tar) tarf="${2:-}"; shift 2 ;;
            --sessions) n="${2:-}"; shift 2 ;;
            --slices) slices=1; shift ;;
            --profile) prof="${2:-}"; shift 2 ;;
            --dry-run) dry=1; shift ;;
            -*) die_usage "run: 未知の引数 $1" ;;
            *) [ -z "${id}" ] || die_usage "run: run-id は 1 つだけ"; id="$1"; shift ;;
        esac
    done
    [[ "${id}" =~ ^[A-Za-z0-9-]{1,40}$ ]] || die_usage "run: run-id が不正"
    [[ "${n}" =~ ^[1-9][0-9]{0,3}$ ]] || die_usage "run: --sessions は正の整数"
    case "${prof}" in "" | on | ab) ;; *) die_usage "run: --profile は on か ab" ;; esac
    [[ "${a}" =~ ^[0-9a-f]{40}$ && "${b}" =~ ^[0-9a-f]{40}$ ]] || die_usage "run: --a・--b は 40 桁の commit SHA"
    local x xs
    local seen_extra=""
    for x in ${extras[@]+"${extras[@]}"}; do
        case " ${seen_extra} " in *" ${x%%=*} "*) die_usage "run: --extra の名前が重複: ${x%%=*}" ;; esac
        seen_extra="${seen_extra} ${x%%=*}"
        [[ "${x}" =~ ^fandhe-[a-z0-9-]{1,7}=[0-9a-f]{40}$ ]] || die_usage "run: --extra は 名前=40 桁 SHA（名前は fandhe- で始まる、14 文字以内）"
        case "${x%%=*}" in fandhe-a | fandhe-b | fandhe-bb) die_usage "run: --extra の名前が予約済み" ;; esac
    done
    for p in "${out}" "${tarf}"; do
        case "${p}" in "") ;; *..*) die_usage "run: パスに .. を含められない" ;; /*) ;; *) die_usage "run: パスは絶対パス" ;; esac
    done
    [ -n "${out}" ] || die_usage "run: --out-dir が必要"
    if [ -n "${tarf}" ] && [ -e "${tarf}" ] && { [ -L "${tarf}" ] || [ ! -f "${tarf}" ]; }; then die_usage "run: --bins-tar は通常ファイル（symlink 不可）"; fi
    # 腕の並び: 既定 4 本の fandhe-bb と actix の間に追加の腕を入れる（サーバの bins-compare の並びと一致させる）
    local arms="fandhe-a,fandhe-b,fandhe-bb" xn
    for x in ${extras[@]+"${extras[@]}"}; do xn="${x%%=*}"; arms="${arms},${xn}"; done
    arms="${arms},actix"
    local k est
    k="$(awk -F, '{print NF}' <<<"${arms}")"
    # 順序の回転・反転は 2k セッションで 1 周する。端数があると腕の位置が偏るので警告する（偏りは位置効果として比に混ざりうる）
    [ $((n % (2 * k))) -eq 0 ] || echo "警告: --sessions ${n} は 2 x 腕数（${k}）= $((2 * k)) の倍数でない。腕の測定位置が偏る" >&2
    est=$((n * k * 18 + 600))
    [ -z "${prof}" ] || est=$((est + 20 * n * k))
    [ "${est}" -le 14400 ] || est=14400
    local runsh="${BENCH_DIR}/infra/run.sh" base="${BENCH_INFRA_OUT_BASE:-${BENCH_DIR}/out/infra}"
    local build_args=(--a "${a}" --b "${b}")
    for x in ${extras[@]+"${extras[@]}"}; do build_args+=(--extra "${x}"); done
    local plan=("prepare ${id}")
    if [ -n "${tarf}" ] && [ -e "${tarf}" ]; then
        plan+=("put ${id} ${tarf} -> ~/${TAR_NAME}" "exec ${id} -- bash benches/commit-compare.sh unpack（sha256 を来歴と照合）")
    else
        plan+=("detach ${id} build -- bash benches/commit-compare.sh build ${build_args[*]}")
        [ -z "${tarf}" ] || plan+=("exec ${id} -- pack; get ${id} ~/${TAR_NAME} -> ${tarf}（2 組目以降で --bins-tar に使い回す）")
    fi
    [ -z "${prof}" ] || plan+=("exec ${id} -- bash benches/commit-compare.sh perf-setup（linux-tools・perf 用の sysctl・試し採り。採れなければ計測せずに止まる）")
    plan+=("measure(sessions x${n}, arms=${arms}, ${CELL}, c=${CONNS}) -> ${out}/sessions")
    [ "${slices}" = 0 ] || plan+=("measure(slice 1: fandhe の腕) -> ${out}/slices/client-1.out" "measure(slice 2: actix) -> ${out}/slices/client-2.out")
    [ -z "${prof}" ] || plan+=("profile(${prof}): profile-fold → profile-pack → get -> ${out}/profile/sessions.tar.gz（sha256 を照合）→ profile-summary")
    plan+=("collect build-ref.json・env-manifest -> ${out}" "analyze -> ${out}/commit-compare.json")
    if [ "${dry}" = 1 ]; then
        printf '計画: %s\n' "${plan[@]}"
        return 0
    fi
    [ ! -e "${out}" ] || [ -z "$(ls -A "${out}")" ] || die_usage "run: --out-dir は空か未作成にする（既存の生データを上書きしない）"
    mkdir -p "${out}/sessions" "${out}/slices"
    bash "${runsh}" prepare "${id}"
    if [ -n "${tarf}" ] && [ -e "${tarf}" ]; then
        bash "${runsh}" put "${id}" "${tarf}" "${TAR_NAME}"
        bash "${runsh}" exec "${id}" -- bash benches/commit-compare.sh unpack
    else
        local job rc
        job="ccbuild-$(date +%s)"
        bash "${runsh}" detach "${id}" "${job}" -- bash benches/commit-compare.sh build "${build_args[@]}"
        while :; do
            rc=0
            bash "${runsh}" status "${id}" "${job}" || rc=$?
            [ "${rc}" -ne 3 ] && break
            sleep 20
        done
        [ "${rc}" -eq 0 ] || { bash "${runsh}" exec "${id}" -- bash -lc 'tail -30 "$HOME/detached/'"${job}"'/out.log"' || true; die_usage "ビルドが失敗した"; }
        if [ -n "${tarf}" ]; then
            bash "${runsh}" exec "${id}" -- bash benches/commit-compare.sh pack
            bash "${runsh}" get "${id}" "${TAR_NAME}" "${tarf}"
        fi
    fi
    bash "${runsh}" exec "${id}" -- bash benches/commit-compare.sh verify-build
    bash "${runsh}" exec "${id}" -- bash -lc 'cat "$HOME/commit-compare/build-ref.json"' >"${out}/build-ref.json"
    # 使い回した成果物でも、来歴の腕の並びと各腕の commit が今回の要求と完全一致することを計測前に確かめる（別の比較のアーカイブを測らない）
    local expect=(--arm "fandhe-a=${a}" --arm "fandhe-b=${b}" --arm "fandhe-bb=${b}")
    for x in ${extras[@]+"${extras[@]}"}; do expect+=(--arm "${x}"); done
    expect+=(--arm "actix=${b}")
    python3 -I "${PY}" check-ref --ref "${out}/build-ref.json" "${expect[@]}" || die_usage "来歴が今回の --a・--b・--extra と一致しない（別の比較の成果物か。--bins-tar を作り直す）"
    local serve="bash benches/commit-compare.sh serve --max-seconds ${est}" prof_drive=()
    if [ -n "${prof}" ]; then
        # 採取なしのまま計測時間（VM の費用）を使わないよう、計測の前に止める（#1330）
        bash "${runsh}" exec "${id}" -- bash benches/commit-compare.sh perf-setup || die_usage "サーバ VM で perf の準備か試し採りに失敗した。計測を始めない"
        serve="${serve} --profile"; prof_drive=(--profile "${prof}"); mkdir -p "${out}/profile"
    fi
    BENCH_SERVER_CMD="${serve}" bash "${runsh}" measure "${id}" -- env "CC_ARMS=${arms}" "CC_SESSIONS=${n}" bash benches/commit-compare.sh drive-sessions --install-oha ${prof_drive[@]+"${prof_drive[@]}"}
    cp "${base}/${id}/client.out" "${out}/sessions/client-1.out"
    cp "${base}/${id}/server.log" "${out}/sessions/server-1.log"
    cp "${base}/${id}/"env-manifest-*.json "${out}/" 2>/dev/null || true
    slice_ok "${out}/sessions/client-1.out" "${out}/sessions/server-1.log" || die_usage "セッションのログが完了していない"
    if [ -n "${prof}" ]; then
        collect_profile "${runsh}" "${id}" "${out}" sessions
        bash "${BASELINE}" profile-summary --out "${out}/profile/summary.json" --server-log "${out}/sessions/server-1.log" \
            --client-out "${out}/sessions/client-1.out" >/dev/null || echo "警告: profile-summary に失敗した" >&2
    fi
    local pairspec="${out}/sessions" fa
    if [ "${slices}" = 1 ]; then
        fa="${arms%,actix}"
        BENCH_SERVER_CMD="bash benches/commit-compare.sh serve --max-seconds 3000" bash "${runsh}" measure "${id}" -- env "CC_ARMS=${arms}" bash benches/commit-compare.sh drive-slice "${fa//,/ }"
        cp "${base}/${id}/client.out" "${out}/slices/client-1.out"
        cp "${base}/${id}/server.log" "${out}/slices/server-1.log"
        slice_ok "${out}/slices/client-1.out" "${out}/slices/server-1.log" || die_usage "スライス 1 のログが完了していない"
        BENCH_SERVER_CMD="bash benches/commit-compare.sh serve --max-seconds 3000" bash "${runsh}" measure "${id}" -- env "CC_ARMS=${arms}" bash benches/commit-compare.sh drive-slice "actix"
        cp "${base}/${id}/client.out" "${out}/slices/client-2.out"
        cp "${base}/${id}/server.log" "${out}/slices/server-2.log"
        slice_ok "${out}/slices/client-2.out" "${out}/slices/server-2.log" || die_usage "スライス 2 のログが完了していない"
        pairspec="${out}/sessions,${out}/slices"
    fi
    cmd_analyze --pair "${pairspec}" --cell "${CELL}" --out "${out}/commit-compare.json"
}

case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    pack) shift; cmd_pack "$@" ;;
    unpack) shift; cmd_unpack "$@" ;;
    verify-build) shift; cmd_verify_build "$@" ;;
    perf-setup) shift; cmd_perf_setup "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive-sessions) shift; cmd_drive_sessions "$@" ;;
    drive-slice) shift; cmd_drive_slice "$@" ;;
    run) shift; cmd_run "$@" ;;
    refs-check) shift; cmd_refs_check "$@" ;;
    analyze) shift; cmd_analyze "$@" ;;
    arms) arms_list ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは build / pack / unpack / verify-build / perf-setup / serve / drive-sessions / drive-slice / run / refs-check / analyze / arms" ;;
esac

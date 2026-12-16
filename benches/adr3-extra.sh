#!/usr/bin/env bash
# adr3-extra.sh: ADR-3（docs/design/per-core-runtime-v2.md 10 章）を判断し直すための追加計測（イシュー #1238）。手動専用（CI には配線しない）。
# - build:      サーバ VM。S1 のスパイク（benches/spikes/per-core）をビルドし、スライスごとの起動ラッパーを作る
# - serve:      サーバ VM。指定スライスを順に起動する（`run.sh measure` の BENCH_SERVER_CMD から）。スライスごとに ctl ポート・実装ポートを分ける
# - drive:      負荷生成 VM。指定スライスを順に計測する（`run.sh measure` のクライアントコマンド）。出力は `BL-*` 行（oha）と `SK-RESULT` 行（偏り）
# - slices:     スライスの一覧
# - 使い方・手順・スライスの定義: benches/reports/issue1238-adr3-extra.md の「再現手順」
# - 終了コード: 0 成功 / 1 実行失敗 / 2 使い方・前提の誤り
# 実装名（`tokio` `arm-a` 等）は baseline_2host.py の `BL_IMPLS` でスライスごとに差し替える（ポートは並び順で割り当てる）。
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${BENCH_DIR}/.." && pwd)"
B2H="${BENCH_DIR}/baseline-2host.sh"
BUILD_ROOT="${ADR3_BUILD_ROOT:-${HOME}/adr3-build}"
SPIKE_BIN="${REPO_ROOT}/benches/spikes/per-core/target/release/per-core-spike"
SKEW_BIN="${REPO_ROOT}/benches/spikes/skew-client/target/release/skew-client"

die_usage() { echo "エラー: $*" >&2; exit 2; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; }
load_cargo_env() { [ ! -r "${HOME}/.cargo/env" ] || . "${HOME}/.cargo/env"; }

ALL_SLICES="aa ctrl ws blk mc scale1 scale3 scale6 thr skew"

# --- スライスの定義 ----------------------------------------------------------------------------
# 実装の書式: 名前:腕:ワーカ数:pin:blocking-threads:max-connections:cpu-quota（- は未指定）。
# 腕は a / b / baseline、pin は 1 / 0、cpu-quota は cgroup v2 の cpu.max の割合（200 = 2 コア分）。
# サーバ CPU の一覧は slice_cpus がワーカ数から導く（cpu0 とその SMT の相方は OS・割り込み用に空ける）。

# 物理コアごとに 1 スレッドずつ、続けて SMT の相方を並べた CPU 番号。W=3 までは別コア、W=6 は SMT を含む。
topo_cpus() { # <ワーカ数>
    local w="$1" out
    out="$(lscpu -p=CPU,CORE | grep -v '^#' | awk -F, -v w="${w}" '
        NR == 1 { skip = $2 }
        { cpu[NR] = $1; core[NR] = $2; n = NR }
        END {
            for (i = 1; i <= n; i++) {
                if (core[i] == skip) continue
                if (!(core[i] in seen)) { seen[core[i]] = 1; first = first (first == "" ? "" : ",") cpu[i] }
                else { second = second (second == "" ? "" : ",") cpu[i] }
            }
            all = first (second == "" ? "" : "," second)
            m = split(all, a, ",")
            o = ""
            for (i = 1; i <= w && i <= m; i++) o = o (o == "" ? "" : ",") a[i]
            print o
        }')"
    [ "$(tr ',' '\n' <<<"${out}" | grep -c .)" = "${w}" ] || die_usage "サーバの CPU が足りない（ワーカ ${w} 本分）: ${out}"
    echo "${out}"
}

# S1（#1100）と同じ CPU 1,2 の固定（T = 2.5% が成り立つ条件）を 2 ワーカのスライスで保つ。3 ワーカ以上は 1,2,3、6 ワーカは
# SMT の相方を含む導出（topo_cpus。物理 4 コアのうち cpu0 のコアを OS 用に空け、残り 3 コアの両スレッドを使う）。
slice_cpus() { # <スライス>
    case "$1" in
        aa | ctrl | ws | blk | mc | skew) echo "1,2" ;;
        scale1) echo "1" ;;
        scale3 | thr) echo "1,2,3" ;;
        scale6) topo_cpus 6 ;;
        *) die_usage "未知のスライス: $1" ;;
    esac
}

slice_impls() { # <スライス>
    case "$1" in
        aa | ctrl | ws)
            echo "tokio:baseline:2:0:-:-:- tokio-aa:baseline:2:0:-:-:- arm-a:a:2:1:-:-:- arm-a-aa:a:2:1:-:-:- arm-b:b:2:1:-:-:- arm-b-aa:b:2:1:-:-:-"
            ;;
        blk)
            echo "tokio:baseline:2:0:-:-:- tokio-aa:baseline:2:0:-:-:- tokio-bt2:baseline:2:0:2:-:- arm-a:a:2:1:-:-:- a-nopin:a:2:0:-:-:- a-bt2:a:2:1:2:-:- arm-b:b:2:1:-:-:- b-nopin:b:2:0:-:-:- b-bt2:b:2:1:2:-:-"
            ;;
        mc)
            echo "tokio:baseline:2:0:-:-:- arm-a:a:2:1:-:-:- arm-b:b:2:1:-:-:- tokio-mc:baseline:2:0:-:40000:- a-mc:a:2:1:-:40000:- b-mc:b:2:1:-:40000:-"
            ;;
        scale1) echo "tokio:baseline:1:0:-:-:- arm-a:a:1:1:-:-:- arm-b:b:1:1:-:-:-" ;;
        scale3) echo "tokio:baseline:3:0:-:-:- arm-a:a:3:1:-:-:- arm-b:b:3:1:-:-:-" ;;
        scale6) echo "tokio:baseline:6:0:-:-:- arm-a:a:6:1:-:-:- arm-b:b:6:1:-:-:-" ;;
        thr)
            echo "tokio-w3:baseline:3:0:-:-:200 tokio-w3-aa:baseline:3:0:-:-:200 arm-a-w3:a:3:1:-:-:200 arm-b-w3:b:3:1:-:-:200 tokio-w2:baseline:2:0:-:-:200 arm-a-w2:a:2:1:-:-:200 arm-b-w2:b:2:1:-:-:200"
            ;;
        skew) echo "tokio:baseline:2:0:-:-:- arm-a:a:2:1:-:-:- arm-b:b:2:1:-:-:-" ;;
        *) die_usage "未知のスライス: $1" ;;
    esac
}

# drive の引数（スライスごと）。--impls は呼び出し側が付ける。
slice_drive_args() {
    local common="--open-runs 0 --perf-secs 0"
    case "$1" in
        aa) echo "--cells small-ka\ small-rc\ spawn-ka\ spawn4-ka --conns 128 --duration 8 --runs 3 --rounds 3 ${common}" ;;
        ctrl) echo "--cells small-ka --conns 128\ 256 --duration 8 --runs 4 ${common}" ;;
        ws) echo "--cells small-ka --conns 128\ 256 --duration 8 --runs 4 --ws-hold 2000 ${common}" ;;
        blk) echo "--cells compress-ka --conns 256 --duration 10 --runs 3 ${common}" ;;
        mc) echo "--cells small-ka --conns 16384 --duration 10 --runs 2 ${common}" ;;
        scale1) echo "--cells small-ka\ small-rc --conns 128 --duration 8 --runs 4 ${common}" ;;
        scale3) echo "--cells small-ka\ small-rc --conns 256\ 512 --duration 8 --runs 4 ${common}" ;;
        scale6) echo "--cells small-ka\ small-rc --conns 512\ 1024 --duration 8 --runs 4 ${common}" ;;
        thr) echo "--cells small-ka --conns 128 --duration 8 --runs 3 --rounds 4 --open-runs 2 --open-conns 128 --perf-secs 0" ;;
        *) die_usage "未知のスライス: $1" ;;
    esac
}

slice_names() { # <スライス> -> 実装名を空白区切りで
    local spec out=""
    for spec in $(slice_impls "$1"); do out="${out:+${out} }${spec%%:*}"; done
    echo "${out}"
}

slice_index() { # <スライス> -> ALL_SLICES の中の番号（ポートの割り当てに使う）
    local i=0 s
    for s in ${ALL_SLICES}; do
        [ "${s}" = "$1" ] && { echo "${i}"; return; }
        i=$((i + 1))
    done
    die_usage "未知のスライス: $1"
}
slice_port_base() { echo $((3200 + 20 * $(slice_index "$1"))); }
slice_ctl_port() { echo $((3500 + $(slice_index "$1"))); }

# --- build ---------------------------------------------------------------------------------

# 起動ラッパー。バイナリのパスは %q でエスケープし、数値は検証してから埋め込む（環境変数をそのままシェルへ埋め込まない）。
write_wrapper() { # <ラッパーのパス> <名前> <spec> <スライス>
    local wrap="$1" name="$2" spec="$3" slice="$4" arm workers pin bt mc quota rest
    IFS=: read -r _ arm workers pin bt mc quota <<<"${spec}"
    rest=""
    case "${arm}" in a | b | baseline) ;; *) die_usage "腕が不正: ${arm}" ;; esac
    [[ "${slice}" =~ ^[a-z][a-z0-9]{1,9}$ ]] || die_usage "スライス名が不正: ${slice}"
    [[ "${workers}" =~ ^[1-9][0-9]{0,2}$ ]] || die_usage "ワーカ数が不正: ${workers}"
    [[ "${name}" =~ ^[a-z][a-z0-9-]{2,13}$ ]] || die_usage "実装名が不正: ${name}"
    { [ "${bt}" = - ] || [[ "${bt}" =~ ^[1-9][0-9]{0,3}$ ]]; } || die_usage "blocking-threads が不正: ${bt}"
    { [ "${mc}" = - ] || [[ "${mc}" =~ ^[1-9][0-9]{0,6}$ ]]; } || die_usage "max-connections が不正: ${mc}"
    { [ "${quota}" = - ] || [[ "${quota}" =~ ^[1-9][0-9]{1,4}$ ]]; } || die_usage "cpu-quota が不正: ${quota}"
    [ "${pin}" = 1 ] && rest="${rest} --pin"
    [ "${bt}" != - ] && rest="${rest} --blocking-threads ${bt}"
    [ "${mc}" != - ] && rest="${rest} --max-connections ${mc}"
    {
        printf '#!/usr/bin/env bash\n'
        if [ "${quota}" != - ]; then
            # CPU limit（cgroup v2 の cpu.max）。自分自身を専用 cgroup へ入れてから exec するため、子（blocking スレッド含む）も同じ上限に入る。
            printf 'CG=/sys/fs/cgroup/adr3-%s\n' "${name}"
            printf 'sudo mkdir -p "${CG}" && echo "%d 100000" | sudo tee "${CG}/cpu.max" >/dev/null && echo $$ | sudo tee "${CG}/cgroup.procs" >/dev/null || { echo "cgroup を設定できない" >&2; exit 1; }\n' $((quota * 1000))
        fi
        printf 'exec %q --arm %s --workers %s --ac13%s' "${SPIKE_BIN}" "${arm}" "${workers}" "${rest}"
        # shellcheck disable=SC2016 # ラッパー側で展開させるため単一引用符で書く
        printf ' --count-requests "${S1_COUNT:-off}" --stats-file "${HOME}/adr3-stats-%s-%s.json" --stats-interval-secs 1 --bind "${BIND_ADDR}"\n' "${slice}" "${name}"
    } >"${wrap}"
    chmod +x "${wrap}"
}

cmd_build() {
    load_cargo_env
    [ "$(uname -s)" = Linux ] || die_usage "build は Linux のサーバ VM で実行する"
    sudo apt-get install -y -qq util-linux >&2 || true
    # cgroup v2 で cpu コントローラを子へ委譲する（thr スライス）。失敗しても他のスライスは動く。
    echo +cpu | sudo tee /sys/fs/cgroup/cgroup.subtree_control >/dev/null 2>&1 || echo "警告: cgroup の cpu コントローラを有効にできない（thr は失敗する）" >&2
    (cd "${REPO_ROOT}/benches/spikes/per-core" && cargo build --release --locked >&2)
    [ -x "${SPIKE_BIN}" ] || die_usage "per-core-spike が無い"
    local s spec name bins
    for s in ${ALL_SLICES}; do
        mkdir -p "${BUILD_ROOT}/${s}"
        bins=""
        for spec in $(slice_impls "${s}"); do
            name="${spec%%:*}"
            write_wrapper "${BUILD_ROOT}/${s}/${name}" "${name}" "${spec}" "${s}"
            bins="${bins:+${bins},}${name}=${BUILD_ROOT}/${s}/${name}"
        done
        echo "${bins}" >"${BUILD_ROOT}/${s}/bins"
    done
    lscpu -p=CPU,CORE,SOCKET | grep -v '^#' | tr '\n' ' ' >"${BUILD_ROOT}/topology.txt"
    echo "{\"spike_bin_sha256\":\"$(sha256sum "${SPIKE_BIN}" | cut -d' ' -f1)\",\"commit\":\"$(git -C "${REPO_ROOT}" rev-parse HEAD)\",\"cargo\":\"$(cargo --version)\",\"rustc\":\"$(rustc --version)\"}" >"${BUILD_ROOT}/build.json"
    echo "build 完了"
}

# --- serve ---------------------------------------------------------------------------------

# CPU limit の cgroup（スライスの quota 付き実装）。前回の計数が残らないよう起動前に消し、終了後に cpu.stat を `CGSTAT` 行で server.log へ残す。
cg_reset() { # <スライス>
    local spec name quota
    for spec in $(slice_impls "$1"); do
        IFS=: read -r name _ _ _ _ _ quota <<<"${spec}"
        [ "${quota}" = - ] || sudo rmdir "/sys/fs/cgroup/adr3-${name}" 2>/dev/null || true
    done
}
cg_report() { # <スライス>
    local spec name quota f np nt tu
    for spec in $(slice_impls "$1"); do
        IFS=: read -r name _ _ _ _ _ quota <<<"${spec}"
        [ "${quota}" != - ] || continue
        f="/sys/fs/cgroup/adr3-${name}/cpu.stat"
        [ -r "${f}" ] || { echo "CGSTAT $1 ${name} unavailable"; continue; }
        np="$(awk '$1=="nr_periods"{print $2}' "${f}")"
        nt="$(awk '$1=="nr_throttled"{print $2}' "${f}")"
        tu="$(awk '$1=="throttled_usec"{print $2}' "${f}")"
        echo "CGSTAT $1 ${name} quota_pct=${quota} nr_periods=${np:-0} nr_throttled=${nt:-0} throttled_usec=${tu:-0}"
    done
}

cmd_serve() {
    [ $# -ge 1 ] || die_usage "serve: スライスを 1 つ以上"
    local s cpus rc=0
    for s in "$@"; do
        cpus="$(slice_cpus "${s}")"
        echo "[serve ${s} cpus=${cpus}]" >&2
        # 失敗しても次のスライスへ進む（クライアントは BYE を送るか、drive 側の待機上限で諦める）
        cg_reset "${s}"
        (
            export BL_IMPLS
            BL_IMPLS="$(slice_names "${s}" | tr ' ' ',')"
            export BASELINE_BUILD_DIR="${BUILD_ROOT}/${s}" BASELINE_SERVER_CPUS="${cpus}"
            bash "${B2H}" serve --max-seconds 3000 --port-base "$(slice_port_base "${s}")" --ctl-port "$(slice_ctl_port "${s}")"
        ) || { echo "警告: serve ${s} が失敗（rc=$?）" >&2; rc=1; }
        cg_report "${s}"
    done
    return "${rc}"
}

# --- drive ---------------------------------------------------------------------------------

send_bye() { # <ip> <ctl-port>
    python3 -I - "$1" "$2" <<'PY' 2>/dev/null || true
import socket, sys
try:
    s = socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=5)
    s.sendall(b"BYE\n")
    s.close()
except OSError:
    pass
PY
}

# サーバの制御ポートが応答するまで待つ（最大 5 分）。
wait_ctl() { # <ip> <ctl-port>
    local i
    for i in $(seq 1 60); do
        if python3 -I -c "import socket,sys; c=socket.create_connection((sys.argv[1],int(sys.argv[2])),timeout=3); c.sendall(b'STATUS\n'); sys.exit(0 if c.recv(8).startswith(b'OK') else 1)" "$1" "$2" 2>/dev/null; then return 0; fi
        sleep 5
    done
    return 1
}

# ADR3_FAST=1 は動作確認用（秒数・回数を最小にする。結果は計測として使わない）
fast_args() { # <drive 引数の文字列> -> 縮めた文字列
    if [ "${ADR3_FAST:-0}" = 1 ]; then
        sed -E 's/--duration [0-9]+/--duration 2/; s/--runs [0-9]+/--runs 1/; s/--rounds [0-9]+/--rounds 1/; s/--open-runs [1-9][0-9]*/--open-runs 1/; s/--ws-hold [0-9]+/--ws-hold 20/' <<<"$1"
    else
        echo "$1"
    fi
}

skew_run() { # <ip> <ポート基準> <実装名の並び>  偏り（AC-L3-2）。サーバへは ctl の STATUS だけ送る
    local SK_SECS=10
    [ "${ADR3_FAST:-0}" = 1 ] && SK_SECS=2
    local ip="$1" base="$2" names="$3" idx=0 n port rep label args t0 t1 out sk_rc sk_fail=0
    local -a labels=(
        "sat-spread|--mode spread --conns 64 --path /health"
        "sat-skew|--mode skew --conns 64 --path /health"
        "r40-spread|--mode spread --conns 32 --rate 40000 --path /health"
        "r40-skew|--mode skew --conns 32 --rate 40000 --path /health"
        "r80-spread|--mode spread --conns 32 --rate 80000 --path /health"
        "r80-skew|--mode skew --conns 32 --rate 80000 --path /health"
        "cmp-spread|--mode spread --conns 16 --path /compress --gzip"
        "cmp-skew|--mode skew --conns 16 --path /compress --gzip"
    )
    for n in ${names}; do
        port=$((base + idx))
        idx=$((idx + 1))
        for rep in 1 2; do
            for l in "${labels[@]}"; do
                label="${l%%|*}"
                args="${l#*|}"
                # 基準（multi-thread）はワーカ名が揃わず寄せられないため spread のみ
                [ "${n}" = tokio ] && [[ "${label}" == *-skew ]] && continue
                t0="$(date +%s%3N)"
                # 失敗は結果行（error）に残して続行し、最後に非 0 で返す（全計測が失敗しても drive が 0 で終わらない）
                # 標準エラー（診断）は結果の取得に混ぜない（最終行を結果の JSON として取るため）。診断は drive の標準エラーへそのまま出る
                sk_rc=0
                out="$("${SKEW_BIN}" --addr "${ip}:${port}" --secs "${SK_SECS}" --warmup 2 ${args} | tail -n 1)" || sk_rc=$?
                if [ "${sk_rc}" -ne 0 ]; then
                    sk_fail=1
                    # 結果の JSON が出ていれば（エラー付きの完走）残し、無ければ error 行にする
                    case "${out}" in '{'*'}') ;; *) out='{"error":"skew-client failed"}' ;; esac
                fi
                t1="$(date +%s%3N)"
                printf 'SK-RESULT {"impl":"%s","rep":%s,"label":"%s","t0_ms":%s,"t1_ms":%s,"result":%s}\n' "${n}" "${rep}" "${label}" "${t0}" "${t1}" "${out}"
            done
        done
    done
    return "${sk_fail}"
}

cmd_drive() {
    local install_oha=0 slices=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --install-oha) install_oha=1; shift ;;
            *) slices+=("$1"); shift ;;
        esac
    done
    [ ${#slices[@]} -ge 1 ] || die_usage "drive: スライスを 1 つ以上"
    load_cargo_env
    ulimit -n 65536 2>/dev/null || true
    local ip="${BENCH_SERVER_IP:-}" s rc=0 names ctl base
    [ -n "${ip}" ] || die_usage "BENCH_SERVER_IP が未設定"
    for s in "${slices[@]}"; do
        [ "${s}" = skew ] && { (cd "${REPO_ROOT}/benches/spikes/skew-client" && cargo build --release --locked >&2) || die_usage "skew-client をビルドできない"; }
    done
    for s in "${slices[@]}"; do
        names="$(slice_names "${s}")"
        ctl="$(slice_ctl_port "${s}")"
        base="$(slice_port_base "${s}")"
        echo "SLICE-BEGIN ${s} $(date +%s%3N)"
        if [ "${s}" = skew ]; then
            # サーバの起動を待ってから、偏りの計測を実行する
            wait_ctl "${ip}" "${ctl}" || { echo "警告: ${s} のサーバに接続できない" >&2; rc=1; echo "SLICE-END ${s} $(date +%s%3N)"; continue; }
            skew_run "${ip}" "${base}" "${names}" || rc=1
            send_bye "${ip}" "${ctl}"
        else
            local -a extra=()
            [ "${install_oha}" = 1 ] && extra+=(--install-oha) && install_oha=0
            # スライスの drive 引数は `\ ` で値内の空白を保護した文字列。`read -a`（-r なし）が `\ ` を解いて配列に戻す（eval は使わない）。
            local dargs
            local -a darr=()
            dargs="$(fast_args "$(slice_drive_args "${s}")")"
            # shellcheck disable=SC2162 # -r を付けると `\ ` が解けない
            IFS=' ' read -a darr <<<"${dargs}"
            if [ "${s}" = blk ]; then
                # spawn_blocking スレッドの許可 CPU 一覧（ワーカの固定が継承されるか）。計測の前に各実装から 1 回取る
                if wait_ctl "${ip}" "${ctl}"; then
                    local bi=0 bn
                    for bn in ${names}; do
                        echo "BAFF ${bn} $(curl -s --max-time 5 "http://${ip}:$((base + bi))/baff" || echo error)"
                        bi=$((bi + 1))
                    done
                fi
            fi
            (
                export BL_IMPLS
                BL_IMPLS="$(echo "${names}" | tr ' ' ',')"
                bash "${B2H}" drive ${extra[@]+"${extra[@]}"} --impls "${names}" --port-base "${base}" --ctl-port "${ctl}" --wait-server 300 "${darr[@]}"
            ) || { echo "警告: drive ${s} が失敗（rc=$?）" >&2; rc=1; send_bye "${ip}" "${ctl}"; }
        fi
        echo "SLICE-END ${s} $(date +%s%3N)"
    done
    return "${rc}"
}

# 直接実行のときだけ振り分ける（セルフテストは source して関数を呼ぶ）
if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi
case "${1:-}" in
    build) shift; cmd_build "$@" ;;
    serve) shift; cmd_serve "$@" ;;
    drive) shift; cmd_drive "$@" ;;
    slices) for s in ${ALL_SLICES}; do echo "${s}: $(slice_names "${s}")"; done ;;
    -h | --help) usage ;;
    *) die_usage "サブコマンドは build / serve / drive / slices" ;;
esac

#!/usr/bin/env bash
# fuzz 実行スクリプト（TASK-15.3-1、#87、docs/spec/05-tasks.md）。
#
# `FUZZ_DIRS` 配列の各 fuzz クレート（cargo-fuzz / libFuzzer、いずれも root
# Cargo.toml の workspace から exclude 済みの独立 workspace）の全 fuzz target を、
# pinned nightly ツールチェーンで実行する。dir どうしは並列に、dir の中の target は
# 順に実行する（ログは dir ごとにファイルへ受け、全 dir の終了後に FUZZ_DIRS の順で
# まとめて出す）。対象は次のとおり。
#   - `crates/http/fuzz`: `crates/http/src` の sans-IO パーサ群（`request.rs` の doc
#     コメント「I/O なしでそのまま fuzz（TASK-15.3 / #51）に供せる」を実現する CI 側の受け皿）
#   - `crates/plugin-jwt/fuzz`: JWT 検証プラグインの解析部（JWKS・トークン、イシュー #818。
#                           DPoP proof、イシュー #902）
#
# 本スクリプトは CI（ci.yml の fuzz-smoke ジョブ）から短時間実行（既定 60 秒/target）
# される「smoke」用途と、ローカルでの長時間スクリーニング（#88 のスコープ）の両方に
# 使う `--max-total-time` で秒数を切り替える。
#
# `LOCKED_FUZZ_DIRS` の Cargo.lock が Cargo.toml と一致しなければ、fuzz を始めずに失敗する。
#
# nightly バージョンは本スクリプトの定数を単一真実源とする
# （rust-toolchain.toml はリポジトリ既定 = stable を維持し変更しない。
# .claude/rules/coding-rust.md「fuzz / サニタイザは nightly を明示的に使う」）。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
# fuzz クレートのディレクトリ（REPO_ROOT からの相対パス）。追加時はここに足し、
# CI（ci.yml fuzz-smoke）のキャッシュ path・slim 対象も同じ dir に揃える。
FUZZ_DIRS=("crates/http/fuzz" "crates/plugin-jwt/fuzz")
# 比較対象の版を固定するため Cargo.lock をコミットしている fuzz クレート
# （理由と更新手順: docs/design/fuzzing.md「Cargo.lock の扱い」）。
LOCKED_FUZZ_DIRS=("crates/http/fuzz")

# fuzz / サニタイザ計装専用の nightly pin（単一真実源）。更新する場合は本行のみ
# 変更し、CI 側（ci.yml fuzz-smoke ジョブ）は `rustup toolchain install` で
# この値をそのまま使うため追随不要。
PINNED_NIGHTLY="nightly-2026-07-15"

# バージョン固定インストール（scripts/dep-audit.sh 等の既存方針に合わせる）。
CARGO_FUZZ_VERSION="0.13.2"

MAX_TOTAL_TIME=60
LIST_ONLY=0
DISCARD_NEW_INPUTS=0
# --target で指定された target 名（空なら全 target）。
SELECTED_TARGETS=()

usage() {
    cat <<EOF
使い方: bash scripts/fuzz.sh [--max-total-time SECONDS] [--target NAME]... [--discard-new-inputs] [--list]

  --max-total-time SECONDS  各 fuzz target あたりの実行秒数（既定: 60。smoke 用途）。
                             長時間スクリーニング（#88）ではより大きい値を指定する。
  --target NAME             指定した target だけを実行する（繰り返し可。未知の名前は
                             終了コード 2 で拒否する。既定: 全 target）。
  --discard-new-inputs      コーパスは読むだけにし、新しく見つけた入力はリポジトリの外の
                             一時ディレクトリへ書いて終了時に消す（既定: コーパスへ追記する）。
                             クラッシュの再現入力は既定と同じ artifacts/ に残る。
  --list                    fuzz target 名を列挙して終了する（実行しない）。
                             全 fuzz クレート（FUZZ_DIRS）の target を対象にする。
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --max-total-time)
            MAX_TOTAL_TIME="$2"
            shift 2
            ;;
        --target)
            if [ $# -lt 2 ]; then
                echo "エラー: --target には target 名が必要です" >&2
                exit 2
            fi
            SELECTED_TARGETS+=("$2")
            shift 2
            ;;
        --discard-new-inputs)
            DISCARD_NEW_INPUTS=1
            shift
            ;;
        --list)
            LIST_ONLY=1
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            echo "エラー: 不明な引数です: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

# --------------------------------------------------
# 前提ツールの存在検査（自動インストールしない。.claude/rules/security.md・
# scripts/README.md の既存規約に準拠）
# --------------------------------------------------
if ! rustup toolchain list | grep -qF "${PINNED_NIGHTLY}"; then
    echo "エラー: nightly ツールチェーン ${PINNED_NIGHTLY} が見つかりません。次のコマンドで導入してください:" >&2
    echo "  rustup toolchain install ${PINNED_NIGHTLY} --profile minimal" >&2
    exit 1
fi

if ! command -v cargo-fuzz >/dev/null 2>&1; then
    echo "エラー: cargo-fuzz が見つかりません。次のコマンドで導入してください:" >&2
    echo "  cargo install --locked cargo-fuzz@${CARGO_FUZZ_VERSION}" >&2
    exit 1
fi

if ! cargo "+${PINNED_NIGHTLY}" -V >/dev/null 2>&1; then
    echo "エラー: cargo +${PINNED_NIGHTLY} を実行できません（ツールチェーンの破損の可能性）。" >&2
    exit 1
fi

# libFuzzer のサニタイザ計装ビルドには C コンパイラが必要（libfuzzer-sys の
# C++ ランタイムのビルドに使う）。
check_c_compiler() {
    if command -v cc >/dev/null 2>&1; then
        return 0
    fi
    if command -v clang >/dev/null 2>&1; then
        return 0
    fi
    return 1
}

if ! check_c_compiler; then
    echo "エラー: C コンパイラ（cc / clang）が見つかりません。次のいずれかで導入してください:" >&2
    echo "  apt install build-essential  # または clang" >&2
    echo "  （self-hosted runner で C ツールチェーンが欠如する場合、afl.rs へのフォールバックを検討する。" >&2
    echo "   docs/design/fuzzing.md 参照）" >&2
    exit 1
fi

# --------------------------------------------------
# fuzz target の列挙（各 dir の fuzz_targets/*.rs のファイル名 = target 名という
# cargo-fuzz の慣習）。target が 0 件の dir、および dir をまたいだ target 名の重複は
# 実行対象の取り違え（別 dir の同名 target の上書き）を招くためエラー終了する。
# --------------------------------------------------
# 並行配列: target_names[i] は target_dirs[i]（REPO_ROOT 相対）に属する。
target_names=()
target_dirs=()

for dir in "${FUZZ_DIRS[@]}"; do
    # macOS 既定の bash 3.2 には mapfile が無いため read のループで受ける。
    found=()
    while IFS= read -r name; do
        found+=("${name}")
    done < <(
        find "${REPO_ROOT}/${dir}/fuzz_targets" -maxdepth 1 -name '*.rs' -exec basename {} .rs \; | sort
    )
    if [ "${#found[@]}" -eq 0 ]; then
        echo "エラー: ${dir}/fuzz_targets/ に fuzz target が見つかりません" >&2
        exit 1
    fi
    for name in "${found[@]}"; do
        for existing in "${target_names[@]+"${target_names[@]}"}"; do
            if [ "${existing}" = "${name}" ]; then
                echo "エラー: fuzz target 名 ${name} が複数の fuzz クレートで重複しています" >&2
                exit 1
            fi
        done
        target_names+=("${name}")
        target_dirs+=("${dir}")
    done
done

# --target の検証（フェイルクローズ: 未知の名前は実行せず拒否する）。
for want in "${SELECTED_TARGETS[@]+"${SELECTED_TARGETS[@]}"}"; do
    known=0
    for name in "${target_names[@]}"; do
        if [ "${name}" = "${want}" ]; then
            known=1
        fi
    done
    if [ "${known}" -eq 0 ]; then
        echo "エラー: 未知の fuzz target です: ${want}" >&2
        exit 2
    fi
done

# 実行対象かどうか（--target 未指定なら常に真）。
is_selected() {
    local want
    if [ "${#SELECTED_TARGETS[@]}" -eq 0 ]; then
        return 0
    fi
    for want in "${SELECTED_TARGETS[@]}"; do
        if [ "${want}" = "$1" ]; then
            return 0
        fi
    done
    return 1
}

if [ "${LIST_ONLY}" -eq 1 ]; then
    printf '%s\n' "${target_names[@]}"
    exit 0
fi

# 固定した Cargo.lock の検査（欠落・ずれ・取得失敗のどれでも止める）。cargo fuzz run には
# --locked が無く、ずれた lock を黙って書き換えるため先に確かめる。
for dir in "${LOCKED_FUZZ_DIRS[@]}"; do
    manifest="${dir}/Cargo.toml"
    if ! cargo "+${PINNED_NIGHTLY}" metadata --locked --format-version 1 \
        --manifest-path "${REPO_ROOT}/${manifest}" >/dev/null; then
        echo "エラー: ${dir}/Cargo.lock が Cargo.toml と一致しないか、依存を取得できません（上の cargo の出力を参照）。" >&2
        echo "  内部クレートの版や依存の変更に追随する場合:" >&2
        echo "    cargo +${PINNED_NIGHTLY} update --workspace --manifest-path ${manifest}" >&2
        echo "  比較対象（hyper・httparse 等）の版が変わる場合: docs/design/fuzzing.md「Cargo.lock の扱い」の手順に従う" >&2
        exit 1
    fi
done

echo "==> pinned nightly: ${PINNED_NIGHTLY} / max-total-time: ${MAX_TOTAL_TIME}s / targets: ${target_names[*]}"

# --------------------------------------------------
# FUZZ_DIRS の dir ごとにバックグラウンドで実行し、dir の中の target は順に実行する
# （dir は独立 workspace で target dir も別のため、並列にしてもビルドが衝突しない）。
# crash を検出した場合は非 0 終了し artifacts のパスを表示する（フェイルクローズ、
# .claude/rules/security.md）。どれか 1 つの dir でも非 0・中断（シグナルによる終了）・
# 起動失敗なら全体を非 0 にする。成功は「wait の終了コードが 0 の dir の数 = FUZZ_DIRS
# の数」で積極的に判定する。無期限占有を避けるため `-max_total_time` に加え
# `-rss_limit_mb` でメモリも制限する（いずれも 1 target あたりの値で、並列化しても変えない）。
# cargo-fuzz は実行 dir の独立 workspace 内でビルドするため target ごとにサブシェルで cd する。
# 並列実行の出力が混ざらないよう、各 dir の stdout/stderr は dir ごとのログファイルに受け、
# 全 dir の終了後に FUZZ_DIRS の順でまとめて出す（中断時は、各 dir の cargo / libFuzzer を
# プロセスグループごと止めて回収してから、そこまでのログを出す）。
# --------------------------------------------------
log_dir="$(mktemp -d "${TMPDIR:-/tmp}/fuzz-logs.XXXXXX")"
# 実行継続の目印。中断時に消し、各 dir は次の target に進む前にこれを確かめる
# （バックグラウンドのジョブは Ctrl-C の SIGINT を受けないため。実行中の target は
# stop_jobs が止める。目印は、止める前に次の target へ進むのを防ぐ二重の備え）。
run_marker="${log_dir}/running"
: >"${run_marker}"
pids=()
# 全ジョブを wait で回収し終えたら 1。以後 stop_jobs は何もしない（回収済みの pid が
# 別のプロセスに再利用されていても、そこへ信号を送らない）。
jobs_reaped=0

# 各 dir のジョブは自分のプロセスグループ（pgid = ジョブの pid）で動かす（下の set -m）。
# 止めるときはグループごと TERM を送り、子孫（cargo・libFuzzer）まで止める。グループへ
# 送れなければジョブ本体へ送る。30 秒以内に終わらないものには KILL を送り、最後に全ジョブを
# wait で回収する。対象は pids と、起動直後でまだ pids に入っていないジョブ（jobs -p）。
# 数値でないもの・1 以下は対象にしない（kill -- -0 / -1 を送らない）。
stop_jobs() {
    local pid waited alive job_list
    local targets=()
    if [ "${jobs_reaped}" -eq 1 ]; then
        return 0
    fi
    job_list="$(jobs -p 2>/dev/null || true)"
    while IFS= read -r pid; do
        case "${pid}" in
            '' | *[!0-9]*) continue ;;
        esac
        if [ "${pid}" -gt 1 ]; then
            targets+=("${pid}")
        fi
    done <<EOF_PIDS
$(printf '%s\n' "${pids[@]+"${pids[@]}"}")
${job_list}
EOF_PIDS
    for pid in "${targets[@]+"${targets[@]}"}"; do
        kill -TERM -- "-${pid}" 2>/dev/null || kill -TERM "${pid}" 2>/dev/null || true
    done
    waited=0
    while [ "${waited}" -lt 30 ]; do
        alive=0
        for pid in "${targets[@]+"${targets[@]}"}"; do
            if kill -0 -- "-${pid}" 2>/dev/null || kill -0 "${pid}" 2>/dev/null; then
                alive=1
            fi
        done
        if [ "${alive}" -eq 0 ]; then
            break
        fi
        sleep 1
        waited=$((waited + 1))
    done
    for pid in "${targets[@]+"${targets[@]}"}"; do
        if kill -0 -- "-${pid}" 2>/dev/null; then
            kill -KILL -- "-${pid}" 2>/dev/null || true
        fi
        if kill -0 "${pid}" 2>/dev/null; then
            kill -KILL "${pid}" 2>/dev/null || true
        fi
    done
    for pid in "${targets[@]+"${targets[@]}"}"; do
        wait "${pid}" 2>/dev/null || true
    done
    jobs_reaped=1
}

# 想定外の終了（set -e など）でもジョブを残さない。ジョブを止めてからログ dir を消す。
cleanup() {
    stop_jobs
    rm -rf -- "${log_dir}"
}
trap cleanup EXIT

# dir ごとのログを FUZZ_DIRS の順に出す。
dump_logs() {
    local i
    # 起動した dir（dir_started の添字）だけを FUZZ_DIRS の順に出す。--target で外れた dir は出さない。
    for i in ${dir_started[@]+"${dir_started[@]}"}; do
        echo "==> ---- (${FUZZ_DIRS[$i]}) のログ ----"
        if [ -f "${log_dir}/${i}.log" ]; then
            cat "${log_dir}/${i}.log"
        else
            echo "（ログがありません）"
        fi
    done
}

on_signal() {
    # 止めている間に 2 回目の信号が来ても中断しない（止める・回収・ログ表示を終えてから終了する）。
    trap '' INT TERM
    rm -f -- "${run_marker}"
    echo "エラー: fuzz.sh が中断されました。各 dir の実行中の cargo / libFuzzer を止めます" >&2
    stop_jobs
    dump_logs
    exit "$1"
}
trap 'on_signal 130' INT
trap 'on_signal 143' TERM

# 1 つの dir の target を順に実行する（バックグラウンドのサブシェルで呼ぶ）。
# いずれかの target が失敗しても残りの target は実行し、最後に非 0 を返す。
run_dir() {
    local dir="$1"
    local status=0
    local i target seed_dir
    local corpus_args=()
    for i in "${!target_names[@]}"; do
        if [ "${target_dirs[$i]}" != "${dir}" ]; then
            continue
        fi
        target="${target_names[$i]}"
        if ! is_selected "${target}"; then
            continue
        fi
        if [ ! -e "${run_marker}" ]; then
            echo "エラー: 中断されたため (${dir}) の残りの target（${target} 以降）を実行しません" >&2
            return 1
        fi
        if [ "${DISCARD_NEW_INPUTS}" -eq 1 ]; then
            # libFuzzer は先頭のディレクトリにだけ新しい入力を書き、残りは読むだけにする。
            # 一時ディレクトリは log_dir の中に置き、cleanup が消す。
            corpus_args=("${log_dir}/new-inputs/${target}")
            mkdir -p "${corpus_args[0]}" || return 1
            seed_dir="${REPO_ROOT}/${dir}/corpus/${target}"
            if [ -d "${seed_dir}" ]; then
                corpus_args+=("${seed_dir}")
            fi
        fi
        echo "==> (${dir}) cargo +${PINNED_NIGHTLY} fuzz run ${target}"
        if ! (
            cd "${REPO_ROOT}/${dir}" &&
                cargo "+${PINNED_NIGHTLY}" fuzz run "${target}" ${corpus_args[@]+"${corpus_args[@]}"} -- \
                    "-max_total_time=${MAX_TOTAL_TIME}" \
                    "-rss_limit_mb=2048"
        ); then
            echo "エラー: fuzz target ${target} でクラッシュ/ハングを検出しました。" >&2
            echo "  再現入力: ${dir}/artifacts/${target}/" >&2
            status=1
        fi
    done
    return "${status}"
}

# ジョブ制御を有効にして起動し、各 dir のジョブを別のプロセスグループに置く（stop_jobs が
# グループごと止めるため）。起動し終えたら戻す（グループは起動時に決まり、戻しても変わらない）。
# 標準入力は /dev/null にする（ジョブ制御下のバックグラウンドジョブは端末を読むと止まるため）。
set -m
dir_started=()
for i in "${!FUZZ_DIRS[@]}"; do
    dir_has_target=0
    for j in "${!target_names[@]}"; do
        if [ "${target_dirs[$j]}" = "${FUZZ_DIRS[$i]}" ] && is_selected "${target_names[$j]}"; then
            dir_has_target=1
        fi
    done
    if [ "${dir_has_target}" -eq 0 ]; then
        continue
    fi
    dir_started+=("${i}")
    echo "==> (${FUZZ_DIRS[$i]}) をバックグラウンドで開始します（ログは全 dir の終了後に表示）"
    run_dir "${FUZZ_DIRS[$i]}" </dev/null >"${log_dir}/${i}.log" 2>&1 &
    pid="$!"
    # 起動失敗の検出: $! が 1 より大きい数値で、直前の dir と異なる（新しいジョブ）こと。
    case "${pid}" in
        '' | *[!0-9]*)
            echo "エラー: (${FUZZ_DIRS[$i]}) の起動に失敗しました" >&2
            stop_jobs
            exit 1
            ;;
    esac
    if [ "${pid}" -le 1 ]; then
        echo "エラー: (${FUZZ_DIRS[$i]}) の起動に失敗しました" >&2
        stop_jobs
        exit 1
    fi
    for existing in "${pids[@]+"${pids[@]}"}"; do
        if [ "${existing}" = "${pid}" ]; then
            echo "エラー: (${FUZZ_DIRS[$i]}) の起動に失敗しました" >&2
            stop_jobs
            exit 1
        fi
    done
    pids+=("${pid}")
done
set +m

overall_status=0
ok_dirs=0

for k in "${!pids[@]}"; do
    i="${dir_started[$k]}"
    rc=0
    wait "${pids[$k]}" || rc=$?
    if [ "${rc}" -eq 0 ]; then
        ok_dirs=$((ok_dirs + 1))
    else
        echo "エラー: (${FUZZ_DIRS[$i]}) が終了コード ${rc} で終了しました" >&2
        overall_status=1
    fi
done
jobs_reaped=1

dump_logs

if [ "${overall_status}" -ne 0 ] || [ "${ok_dirs}" -ne "${#pids[@]}" ]; then
    echo "==> fuzz.sh: 1 件以上の target でクラッシュ/ハングを検出したか、dir の実行が異常終了しました" >&2
    exit 1
fi

echo "==> fuzz.sh: 全 target が正常終了しました（クラッシュなし）"

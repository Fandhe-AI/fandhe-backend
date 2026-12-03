#!/usr/bin/env bash
# REQ-2（docs/spec/04-requirements.md）基準 5「両 feature（webrtc-proxy・graphql）
# 無効時のコア性能が REQ-1 の性能基準を維持する」の専有計測 wrapper。
#
# 役割: `benches/lib/exclusive.sh` の専有実行枠（flock 相互排他・静穏確認・環境スナップショット）を
#   取得してから `benches/bench-accept.sh`（axum-ref 比 REQ-1・NFR-1・NFR-2 判定）を 1 回実行する。
#   host contention で RPS 比が振れるため単体では判定が確定せず、判定ロジックは bench-accept.sh に委譲する。
#   `CORE_BIN`（既定 target/release/examples/core-bench）は core の `default = []` 構成でビルドされ、
#   両 feature 無効の状態が計測対象になる。
# 順序: lock → build → wait_for_quiescence → `SKIP_BUILD=1` で measure（ロック取得前のビルドは、
#   他の専有計測中にホスト負荷を急増させ flock の相互排他保証を崩す）。
# 呼び出し元: 週次 schedule（`.github/workflows/bench-schedule.yml`）が `MAJORITY_TRIALS=3` 付きで呼ぶ。
#   手動実行は FAIL_RETRIES・MAJORITY_TRIALS とも既定 0。PR/push の常設ゲートにはしない
#   （self-hosted runner 負荷抑制方針、.claude/rules/ci.md）。
# FAIL_RETRIES（既定 0）: 終了コード 1（FAIL）のときだけ、同一ロック保持中に静穏確認をやり直して指定回数まで
#   再計測する（`nfr6_run_with_fail_retry`、規約は `benches/README.md` の再試行規約節）。BLOCKED（2）は再試行しない。
# 終了コード: bench-accept.sh（MAJORITY_TRIALS=3 では多数決結果）の終了コードを透過する。0 = 全 PASS / 1 = FAIL /
#   2 = BLOCKED（baseline・CORE_BIN 未整備、ロック取得不能、ビルド失敗、静穏未達。値は
#   `FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE` を共用）/ 3 = INCONCLUSIVE（MAJORITY_TRIALS=3 のみ。
#   bench-schedule.yml が bench-pair.sh の二次判定へ接続する）。
# REPORT_MD 指定時は BLOCKED でも「## 結論」を追記し、古い PASS/FAIL が残る（stale）のを防ぐ。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
# shellcheck source=lib/exclusive.sh
source "${SCRIPT_DIR}/lib/exclusive.sh"
# lib/common.sh を source して BENCH_TARGET_DIR（実効 target ディレクトリ導出、
# イシュー #480）を取得する。本スクリプトはサーバ起動等は行わないため
# TARGET_BIN 等の他の変数は使わないが、common.sh は関数定義 + 変数代入のみで
# 副作用を持たないため source してよい（doc comment 参照）。
# shellcheck source=lib/common.sh
source "${SCRIPT_DIR}/lib/common.sh"

REPORT_MD="${REPORT_MD:-}"
# 単発 FAIL の限定再試行回数（既定 0 = 再試行なし、従来挙動と同一）。
# `MAJORITY_TRIALS` 指定時（下記）は本 env は未使用のまま（多数決経路へ切り替わる）。
FAIL_RETRIES="${FAIL_RETRIES:-0}"
if ! [[ "${FAIL_RETRIES}" =~ ^[0-9]+$ ]]; then
    echo "エラー: FAIL_RETRIES は 0 以上の整数である必要があります（現在: ${FAIL_RETRIES}）" >&2
    exit 1
fi

# `MAJORITY_TRIALS=3`（既定 0、opt-in、イシュー #614）: `FAIL_RETRIES` 経路
# （`nfr6_run_with_fail_retry`、PASS/FAIL/BLOCKED の 3 値のみ）に代えて、
# `lib/exclusive.sh` の `nfr6_run_with_majority`（最大 3 試行の多数決、
# PASS/FAIL/BLOCKED/INCONCLUSIVE の 4 値対応）経由で `bench-accept.sh` を
# `P95_BAND=1` 付きで実行する。既定 0 のままなら本節は一切関与せず、下の
# `FAIL_RETRIES` 経路（既存挙動）がそのまま動く（後方互換）。現在 `3` 固定
# 以外の値は未サポート（`docs/design/bench-p95-criteria.md` 5.1 節の
# 「最大 3 試行」設計に対応する値のみを受け付ける、フェイルクローズ）。
MAJORITY_TRIALS="${MAJORITY_TRIALS:-0}"
if [ "${MAJORITY_TRIALS}" != "0" ] && [ "${MAJORITY_TRIALS}" != "3" ]; then
    echo "エラー: MAJORITY_TRIALS は 0 または 3 である必要があります（現在: ${MAJORITY_TRIALS}）" >&2
    exit 1
fi

# `bench-accept.sh` の `write_report_conclusion` と同形式の「## 結論」セクションを
# REPORT_MD に追記する（stale PASS/FAIL 防止。既定ラベルは BLOCKED、
# イシュー #614 で INCONCLUSIVE にも流用できるよう第 2 引数を追加）。
write_blocked_conclusion() {
    local reason="$1" label="${2:-BLOCKED}"
    if [ -n "${REPORT_MD}" ]; then
        {
            echo
            echo "## 結論（自動記録: bench-accept-exclusive.sh 再計測、$(date -u '+%Y-%m-%dT%H:%M:%SZ')）"
            echo
            echo "**総合判定: ${label}（${reason}。既存の古い判定は無効）**"
        } >>"${REPORT_MD}"
    fi
}

release_exclusive_lock_on_exit() {
    release_exclusive_lock
}
trap release_exclusive_lock_on_exit EXIT

echo "=== REQ-2 基準 5 専有計測 wrapper（bench-accept.sh） ===" >&2

echo "--- 専有ロック取得を試行（${FANDHE_BACKEND_NFR6_LOCK}） ---" >&2
if ! acquire_exclusive_lock; then
    echo "BLOCKED: 専有ロックを取得できませんでした。他の計測プロセスが実行中の可能性があります" >&2
    write_blocked_conclusion "専有ロック取得不能のため判定不能"
    exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
fi
echo "専有ロック取得済み" >&2

echo "--- ビルド（専有ロック取得後。ロック保持中に行い、他の専有計測との同時ビルドを防ぐ） ---" >&2
if ! cargo build --release --manifest-path "${WORKSPACE_ROOT}/Cargo.toml" >&2 \
    || ! cargo build --release --example core-bench -p fandhe-backend-core --manifest-path "${WORKSPACE_ROOT}/Cargo.toml" >&2; then
    echo "BLOCKED: ビルドに失敗しました" >&2
    write_blocked_conclusion "ビルド失敗のため判定不能"
    exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
fi
echo "ビルド完了" >&2

# ビルド直後・静穏確認前に baseline/CORE バイナリの実在を検査する（イシュー #480 fail-fast）。
#
# 背景: 週次ベンチで「`cargo build --release` 成功直後に
# `${WORKSPACE_ROOT}/target/release/axum-ref` が見つからない」事象が発生した
# （self-hosted runner のホスト共有 `CARGO_TARGET_DIR=/cargo-target` 注入が濃厚な原因、
# benches/reports/issue480-target-dir-investigation.md）。この欠如は静穏確認
# （最大 30 分）を待っても解消しないため、ここで即座に検出して BLOCKED 終了する。
# 待機を浪費せず、かつ `bench-accept.sh` 側の判定（FAIL=退行確定）と混同しない
# （フェイルクローズ、#478 の FAIL/BLOCKED 誤分類とは別観点の対処）。
# パス導出は `bench-accept.sh` と同一（lib/common.sh の BENCH_TARGET_DIR）を
# BASELINE_BIN/CORE_BIN の env で共有する。
_ACCEPT_BASELINE_BIN="${BASELINE_BIN:-${BENCH_TARGET_DIR}/release/axum-ref}"
_ACCEPT_CORE_BIN="${CORE_BIN:-${BENCH_TARGET_DIR}/release/examples/core-bench}"
if [ ! -x "${_ACCEPT_BASELINE_BIN}" ] || [ ! -x "${_ACCEPT_CORE_BIN}" ]; then
    echo "BLOCKED: ビルド成功直後にもかかわらず計測対象バイナリが見つかりません" >&2
    echo "         baseline: ${_ACCEPT_BASELINE_BIN}（存在: $([ -x "${_ACCEPT_BASELINE_BIN}" ] && echo yes || echo no)）" >&2
    echo "         core    : ${_ACCEPT_CORE_BIN}（存在: $([ -x "${_ACCEPT_CORE_BIN}" ] && echo yes || echo no)）" >&2
    echo "         実効 target dir（BENCH_TARGET_DIR=${BENCH_TARGET_DIR}）が cargo の実際の" >&2
    echo "         ビルド出力先と一致しているか確認してください（CARGO_TARGET_DIR env・" >&2
    echo "         .cargo/config.toml の build.target-dir が原因で食い違うことがあります。" >&2
    echo "         イシュー #480、benches/reports/issue480-target-dir-investigation.md 参照）" >&2
    write_blocked_conclusion "ビルド直後のバイナリ未検出（実効 target dir 不一致の疑い、イシュー #480）のため判定不能"
    exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
fi

echo "--- 静穏確認（LOAD1_MAX=${LOAD1_MAX} QUIESCE_WAIT_SECS=${QUIESCE_WAIT_SECS}） ---" >&2
if ! wait_for_quiescence; then
    echo "BLOCKED: ${QUIESCE_WAIT_SECS}s 待っても静穏（loadavg <= ${LOAD1_MAX}・cargo/rustc/oha 不在）が得られませんでした" >&2
    snapshot_environment blocked >&2
    write_blocked_conclusion "静穏未達のため判定不能"
    exit "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
fi
echo "静穏確認 OK" >&2
snapshot_environment before >&2

echo "" >&2
set +e
if [ "${MAJORITY_TRIALS}" = "3" ]; then
    echo "### bench-accept.sh 実行開始（SKIP_BUILD=1、事前ビルド済みのため。MAJORITY_TRIALS=3、P95_BAND=1） ###" >&2
    nfr6_run_with_majority env SKIP_BUILD=1 P95_BAND=1 REPORT_MD="${REPORT_MD}" bash "${SCRIPT_DIR}/bench-accept.sh"
else
    echo "### bench-accept.sh 実行開始（SKIP_BUILD=1、事前ビルド済みのため。FAIL_RETRIES=${FAIL_RETRIES}） ###" >&2
    nfr6_run_with_fail_retry "${FAIL_RETRIES}" env SKIP_BUILD=1 REPORT_MD="${REPORT_MD}" bash "${SCRIPT_DIR}/bench-accept.sh"
fi
accept_status=$?
set -e

snapshot_environment after >&2

echo "" >&2
if [ "${accept_status}" -eq 0 ]; then
    echo "=== 総合: PASS（bench-accept.sh 終了コード 0） ===" >&2
elif [ "${accept_status}" -eq 2 ]; then
    echo "=== 総合: BLOCKED（終了コード 2。bench-accept.sh 側の baseline / CORE_BIN 未整備、または再試行前の静穏確認未達のいずれか） ===" >&2
    # `nfr6_run_with_fail_retry` が再試行前の静穏未達で BLOCKED（終了コード 2）を返すと、
    # 直前の FAIL 実行が REPORT_MD に書いた「## 結論: FAIL」が stale のまま残る。他の
    # BLOCKED 経路と同様に `write_blocked_conclusion` で最新の「## 結論」を追記し直す。
    #
    # reason は上の echo と同じ二択のまま特定しない汎用文言にする。ここで観測できるのは
    # `accept_status == 2` だけで、bench-accept.sh 自身の BLOCKED（正しい理由を
    # `write_report_conclusion` で記録済み）と再試行前の静穏未達を区別できず、片方に決め打つと
    # 正しい理由を誤った理由で上書きしてしまうため。
    # （`nfr6_run_with_fail_retry` 由来）かをこの時点の終了コードだけからは判別
    # できない。前者ケースで「再試行前の静穏未達」と誤指定すると、`bench-accept.sh`
    # が書いた正しい理由を誤った理由で上書きしてしまうため、両方の可能性を含む
    # 文言にする（イシュー #478）。
    write_blocked_conclusion "再計測不能（bench-accept.sh 側の BLOCKED、または再試行前の静穏未達のいずれか）のため判定不能"
elif [ "${accept_status}" -eq 3 ]; then
    # INCONCLUSIVE（イシュー #614、MAJORITY_TRIALS=3 経路専用。`nfr6_run_with_majority`
    # の多数決不成立、または `bench-accept.sh` の p95 帯域判定がそのまま INCONCLUSIVE
    # で確定した場合に到達する）。PASS/FAIL いずれへも丸めず、そのまま透過する
    # （fail-closed。`.github/workflows/bench-schedule.yml` 側で確定手段
    # （bench-pair.sh 二次判定）へ接続する）。
    echo "=== 総合: INCONCLUSIVE（終了コード 3。MAJORITY_TRIALS=${MAJORITY_TRIALS} の多数決不成立、または p95 判定不能帯で確定できず。二次判定（bench-pair.sh）で確定させること） ===" >&2
    write_blocked_conclusion "判定不能帯・多数決不成立のため確定できず。二次判定（bench-pair.sh）が必要" "INCONCLUSIVE"
else
    echo "=== 総合: FAIL（bench-accept.sh 終了コード ${accept_status}。判定は丸めない） ===" >&2
fi

# bench-accept.sh（または多数決経由）の終了コードをそのまま透過する
# （0=PASS/1=FAIL/2=BLOCKED/3=INCONCLUSIVE。イシュー #614 で 3 を追加、
# 意味は各スクリプトの doc comment を参照。本 wrapper 独自の丸め込みは行わない）。
exit "${accept_status}"

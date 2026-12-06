#!/usr/bin/env bash
# NFR-6（docs/spec/archive/04-requirements.pre-behavior.md）専有計測用の共通関数。
#
# 役割: `benches/{webrtc,graphql,hub}-nfr6-bench.sh` 単体は同一マシン上の他負荷を考慮せず、host contention で
#   RPS 比が大きく振れる（`benches/reports/task-9.5-hub-wiring-performance.md` 診断: 同一バイナリ・同一マシンでも
#   計測タイミングだけで RPS が約 4.4 倍変動）。本ライブラリは (1) flock によるホストグローバル相互排他、
#   (2) 静穏（quiescence）確認、(3) 環境スナップショット出力で、`benches/nfr6-exclusive.sh` ほかの専有実行枠の土台となる。
# ポートは動的採番しない（docs/design/nfr6-exclusive-measurement.md）: 対象 example が
#   `server.bind("127.0.0.1:<port>")` をハードコードして env で上書きできず、`crates/**` は変更しない方針のため。
#   flock による直列化（同時に 1 計測のみ）と静穏確認を専有性の担保とする。
# CI（bench-schedule.yml）は使い捨て VM のホステッドで動くため、共有 self-hosted ホストでの干渉防止という当初の
#   主目的は CI 経路では消えたが、各機構は維持する:
#   - 専有ロック（flock）: ローカル手動計測・並列 worktree の同時計測を直列化する手段。CI では常に即時取得でき無害
#   - 静穏確認（loadavg + cargo/rustc/oha 検知）: ローカルの主手段。ホステッドでも VM 初期化直後のバックグラウンド負荷や
#     共有テナンシー由来の高負荷を BLOCKED としてフェイルクローズに検出する安全網
#   - 環境スナップショット・BLOCKED 終了コード契約・symlink 拒否: 再現性記録・fail-closed・セキュリティは runner 非依存
#   - 単発 FAIL 限定再試行: ホステッドは noisy neighbor でノイズが増えうるため重要度が高い
# セルフテスト: `scripts/tests/run-nfr6-exclusive-tests.sh` が本ファイルのみを source し、`get_loadavg1` /
# `list_busy_process_names` をモックして判定ロジックを検証する。単体では実行しない（関数定義のみ、副作用なし）。

# NOTE: `set -e` は付けない。本ファイルは source される前提であり、`-e` を
# 有効化すると呼び出し元スクリプトの独自エラーハンドリング（trap・戻り値判定）を
# 壊す可能性があるため（`benches/lib/common.sh` は独立実行される前提のスクリプトの
# 冒頭で `set -euo pipefail` するが、本ファイルは source 専用のライブラリとして
# 挙動を分ける）。
set -uo pipefail

# 専有ロックファイルの既定パス。env で上書き可能（並列 worktree でロック対象を
# 分離したい場合や、`/tmp` 以外の専有ディレクトリを使いたい場合に指定する）。
FANDHE_BACKEND_NFR6_LOCK="${FANDHE_BACKEND_NFR6_LOCK:-/tmp/fandhe-backend-nfr6-bench.lock}"
# 静穏とみなす 1 分 loadavg の上限（nproc に対する絶対値ではなく固定閾値。
# 既定 1.0 は「ほぼアイドル」を意味する保守的な値。env で上書き可能）。
LOAD1_MAX="${LOAD1_MAX:-1.0}"
# 静穏待機の上限秒数。超過時は BLOCKED（フェイルクローズ、PASS へ丸めない）。
QUIESCE_WAIT_SECS="${QUIESCE_WAIT_SECS:-1800}"
# 静穏ポーリング間隔秒数。
QUIESCE_POLL_INTERVAL_SECS="${QUIESCE_POLL_INTERVAL_SECS:-30}"

# `wait_for_quiescence` / `acquire_exclusive_lock` が静穏未達・ロック取得不能で
# 諦めた場合に呼び出し元が使うべき終了コード（BLOCKED、PASS/FAIL とは別区分）。
FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE=2

# 数値検証（`benches/lib/common.sh` の `validate_numeric` と同型・独立実装）。
# exclusive.sh は常に common.sh と同時に source される前提を置かないため、
# 依存を増やさず単体で完結させる。
_nfr6_validate_numeric() {
    local value="$1" name="$2"
    if ! [[ "${value}" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
        echo "エラー: ${name} は数値である必要があります（現在: ${value}）" >&2
        return 1
    fi
    return 0
}

# 1 分 loadavg を取得する。`/proc/loadavg`（Linux）優先、フォールバックで `uptime`。
# テストから差し替え可能にするため独立関数に切り出す
# （セルフテストは本関数を再定義して固定値を返させ、静穏判定の境界値を検証する）。
#
# `uptime` の末尾表記は Linux が「load average: 0.1, 0.2, 0.3」、macOS が
# 「load averages: 0.1 0.2 0.3」と異なる（複数形 + カンマなし）。`-F'load average'` で分割して
# 第 2 フィールドの先頭語を取ると macOS では非数値（「s:」）になり、`check_quiescence_once` が
# フェイルクローズで永遠に BUSY と判定して静穏確認が成立しない。区切りを「load averages?:」の
# 正規表現にして両表記から 1 分値だけを取り出す。
#
# `FANDHE_BACKEND_PROC_LOADAVG` は `/proc/loadavg` の参照先を差し替えるテスト専用フック（既定は
# `/proc/loadavg`）。Linux runner では常に `/proc/loadavg` が読めて `uptime` 分岐へ到達しないため、
# `scripts/tests/run-nfr6-exclusive-tests.sh` は本フックで存在しないパスを指定して `uptime` 分岐を通し、
# 上記の表記差分の解析ロジック本体を直接検証する。
get_loadavg1() {
    local proc_loadavg="${FANDHE_BACKEND_PROC_LOADAVG:-/proc/loadavg}"
    if [ -r "${proc_loadavg}" ]; then
        cut -d' ' -f1 "${proc_loadavg}"
    else
        uptime | awk '{ sub(/.*load averages?: */, ""); sub(/,/, ""); print $1 }'
    fi
}

# 自プロセス以外で稼働中の cargo/rustc/oha プロセス名を検出する（計測に影響しうる
# 他ジョブのビルド・負荷生成の検出）。
# 標準出力: 検出したプロセス名を改行区切りで返す（検出なしなら空）。
# コマンドライン引数は記録しない（.claude/rules/security.md「情報漏えい」対策。
# argv にトークン等が混入していてもここには一切現れない）。
# テストから差し替え可能にするため独立関数に切り出す。
list_busy_process_names() {
    local self_pid=$$
    local name pid
    for name in cargo rustc oha; do
        # pgrep -x: 完全一致のみ（部分一致による過検知を避ける）。
        # 見つからない場合 pgrep は非 0 を返すため || true で握りつぶす
        # （`set -e` 相当の途中終了を避ける。本関数は source 先で -e が
        # 有効化されていても安全に動くよう明示的に握りつぶす）。
        while read -r pid; do
            [ -z "${pid}" ] && continue
            [ "${pid}" = "${self_pid}" ] && continue
            echo "${name}"
        done < <(pgrep -x "${name}" 2>/dev/null || true)
    done
}

# 現時点の静穏可否を判定する。
# 標準出力: "QUIESCENT" | "BUSY"（人間可読な理由ログは呼び出し元が出す）
check_quiescence_once() {
    local load1
    load1="$(get_loadavg1)"
    if ! _nfr6_validate_numeric "${load1}" "loadavg"; then
        # loadavg が数値として取得できない = 前提が壊れているとみなし BUSY 扱い
        # （フェイルクローズ。QUIESCENT へ丸めない）。
        echo "BUSY"
        return 0
    fi
    if ! LC_NUMERIC=C awk -v v="${load1}" -v max="${LOAD1_MAX}" 'BEGIN { exit !(v <= max) }'; then
        echo "BUSY"
        return 0
    fi
    local busy
    busy="$(list_busy_process_names)"
    if [ -n "${busy}" ]; then
        echo "BUSY"
    else
        echo "QUIESCENT"
    fi
    return 0
}

# 静穏が得られるまで `QUIESCE_WAIT_SECS` を上限にポーリングする。
# 戻り値: 0 = 静穏取得済み、1 = BLOCKED（呼び出し元は
# `FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE` で終了し、試行記録を正直に残すこと。
# 待機を無限にしない・強制バイパスのフラグは設けない）。
#
# `QUIESCE_POLL_INTERVAL_SECS` が `0`（または不正な非数値）だと `sleep 0` を
# 繰り返して待機が進まず、ループが無限に BLOCKED を返せなくなる（有界待機の
# 契約に反する）。ポーリング間隔は 1 秒にクランプする。
#
# 有界性・待機時間は経過時間（bash 組み込み変数 `SECONDS`）そのもので判定する。ループ回数で終了判定すると、
# 実際の壁時計待機時間が `QUIESCE_WAIT_SECS` より約 1 ポーリング間隔分短くなり（間隔がそれ未満だと
# 即座に BLOCKED になりうる）、「秒単位で待つ」契約に反する。起点からの経過秒数が `QUIESCE_WAIT_SECS`
# に達するまでは BLOCKED と判定せず、残り時間を超えない範囲でだけ sleep することで、有界性を保ったまま
# 実際の待機時間を保証する。
wait_for_quiescence() {
    local effective_interval="${QUIESCE_POLL_INTERVAL_SECS}"
    if ! [[ "${effective_interval}" =~ ^[0-9]+$ ]] || [ "${effective_interval}" -lt 1 ]; then
        effective_interval=1
    fi
    local start_seconds="${SECONDS}"
    while true; do
        if [ "$(check_quiescence_once)" = "QUIESCENT" ]; then
            return 0
        fi
        local elapsed=$((SECONDS - start_seconds))
        if [ "${elapsed}" -ge "${QUIESCE_WAIT_SECS}" ]; then
            return 1
        fi
        local remaining=$((QUIESCE_WAIT_SECS - elapsed))
        local sleep_secs="${effective_interval}"
        [ "${sleep_secs}" -gt "${remaining}" ] && sleep_secs="${remaining}"
        sleep "${sleep_secs}"
    done
}

# `_NFR6_LOCK_FD` に紐づけたロックファイル記述子。`acquire_exclusive_lock` /
# `release_exclusive_lock` の対で使う（呼び出し元プロセス内でのみ有効）。
_NFR6_LOCK_FD=9

# ホストグローバルな専有ロックを取得する（並列 worktree の同時計測を防ぐ）。
# 引数: $1 ロックファイルパス（省略時 `FANDHE_BACKEND_NFR6_LOCK`）
# 戻り値: 0 = 取得成功、1 = 取得不能（symlink 拒否 or タイムアウト。BLOCKED 扱い）
#
# セキュリティ: ロックパスが symlink の場合は使用を拒否する（world-writable な
# `/tmp` 配下での symlink squat 対策、.claude/rules/security.md）。ロックファイルへ
# データを書き込むことはない（flock 待ちが発生するのみで情報漏えい・上書き破壊は
# 起きない設計）。
acquire_exclusive_lock() {
    local lockpath="${1:-${FANDHE_BACKEND_NFR6_LOCK}}"
    if [ -L "${lockpath}" ]; then
        echo "エラー: ロックパス ${lockpath} が symlink です。使用を拒否します" >&2
        return 1
    fi
    # shellcheck disable=SC2261 # eval によるファイルディスクリプタの動的オープンは
    # bash の制約上必要（変数化した FD 番号へ `exec N>path` するには eval が要る）。
    eval "exec ${_NFR6_LOCK_FD}>\"${lockpath}\"" 2>/dev/null || {
        echo "エラー: ロックファイル ${lockpath} を開けません" >&2
        return 1
    }
    # 再度 symlink 化されていないか（TOCTOU 対策の限定的な再検証）。
    if [ -L "${lockpath}" ]; then
        echo "エラー: ロックパス ${lockpath} が symlink に置き換えられました。使用を拒否します" >&2
        return 1
    fi
    if flock -n "${_NFR6_LOCK_FD}"; then
        return 0
    fi
    echo "他の計測プロセスがロックを保持中です（${lockpath}）。最大 ${QUIESCE_WAIT_SECS}s 待機します..." >&2
    if flock -w "${QUIESCE_WAIT_SECS}" "${_NFR6_LOCK_FD}"; then
        return 0
    fi
    echo "エラー: ロック取得タイムアウト（${QUIESCE_WAIT_SECS}s）。BLOCKED として扱います" >&2
    return 1
}

# `acquire_exclusive_lock` で取得したロックを解放する。
release_exclusive_lock() {
    # shellcheck disable=SC2261
    eval "exec ${_NFR6_LOCK_FD}>&-" 2>/dev/null || true
}

# 実行環境スナップショットを machine-readable な `key=value` 行で出力する
# （レポート追補への転記・再現性確保が目的）。
# 引数: $1 ラベル（例 "before" / "after"）
# 出力にプロセスのコマンドライン引数は含めない（`list_busy_process_names` と同じ
# 情報漏えい対策）。
snapshot_environment() {
    local label="${1:-snapshot}"
    local commit
    commit="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
    local nproc_value
    nproc_value="$(nproc 2>/dev/null || echo unknown)"
    local load1
    load1="$(get_loadavg1)"
    local busy
    busy="$(list_busy_process_names | tr '\n' ',' | sed 's/,$//')"
    printf 'snapshot_label=%s\n' "${label}"
    printf 'snapshot_time=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    printf 'snapshot_commit=%s\n' "${commit}"
    printf 'snapshot_nproc=%s\n' "${nproc_value}"
    printf 'snapshot_loadavg1=%s\n' "${load1}"
    printf 'snapshot_busy_processes=%s\n' "${busy:-none}"
}

# 単発 FAIL を退行と誤認しないための限定再試行ラッパー。
#
# 初回計測がノイズで FAIL → 再実行 PASS と振れた実績（`benches/reports/task-1.6-1-performance.md`）がある。
# 専有ロック・静穏確認では計測開始直後の一過性ノイズまで吸収できないため、呼び出し元コマンドが終了コード 1（FAIL）を
# 返した場合に限り、同一ロック保持中に静穏確認をやり直して残り再試行回数まで再実行する。0（PASS）・2（BLOCKED）は
# 確定的な結果として再試行しない（0 の再試行は偶然の PASS を過大評価しうる。2 は計測環境自体が壊れている）。
#
# 呼び出し対象の契約: 終了コード 1 は非決定的な計測 FAIL 専用。baseline 欠如・依存ツール欠如等の決定論的な環境失敗を
# exit 1 で返すと、ノイズと誤認して無意味な静穏待機（最大 `QUIESCE_WAIT_SECS`）付きで再試行し、`bench-accept.sh` の
# `write_report_conclusion` が複数回呼ばれて同一文言の「## 結論」が REPORT_MD へ重複追記される。決定論的な環境失敗は
# `FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE`（2、BLOCKED）で返すこと。
#
# 引数: $1 残り再試行回数（0 以上の整数。呼び出し元の `FAIL_RETRIES`。FAIL が続く限り最大 N 回まで再試行する）
#       $2 以降 実行するコマンドとその引数（例: bash bench-accept.sh ...）
# 戻り値: 最終試行のコマンド終了コード。ただし再試行前の静穏確認が `QUIESCE_WAIT_SECS` 待っても得られなかった場合は、
# 直前の FAIL ではなく `FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE` を返す（初回の静穏待機失敗は BLOCKED 扱いなので、
# 混雑しているだけのケースを性能退行と誤検知しないため）。再試行の有無は標準エラーに出す。
# 呼び出し元: `bench-accept-exclusive.sh`（`FAIL_RETRIES` 既定 0 の手動経路）。セルフテスト:
# `scripts/tests/run-nfr6-exclusive-tests.sh` が `wait_for_quiescence` / `snapshot_environment` をモックして検証する。
nfr6_run_with_fail_retry() {
    local retries_left="$1"
    shift
    if ! [[ "${retries_left}" =~ ^[0-9]+$ ]]; then
        echo "エラー: 再試行回数は 0 以上の整数である必要があります（現在: ${retries_left}）" >&2
        return 1
    fi

    "$@"
    local status=$?

    # PASS（0）・BLOCKED（2）は再試行しない。FAIL（1）のみが再試行対象。
    # FAIL が続く限り、残り再試行回数が尽きるまでループする。
    #
    # BLOCKED（2）への到達を検知した直後にここで観測ログを出す想定だったが、
    # 初回呼び出し直後の 1 箇所だけに置くと「1 回目 FAIL → 2 回目以降の再試行で
    # BLOCKED へ遷移する」ケースでログが出ない（ループ内で status が更新されても
    # このチェックを再度通らないため）。BLOCKED は初回・再試行ループ内のどちらでも
    # 発生しうるため、判定はループの後（脱出直後）に一本化する（イシュー #479）。
    while [ "${status}" -eq 1 ] && [ "${retries_left}" -gt 0 ]; do
        echo "FAIL（終了コード 1）を検知。単発ノイズの可能性があるため、静穏確認をやり直して再試行します（残り再試行回数: ${retries_left} → $((retries_left - 1))）" >&2
        retries_left=$((retries_left - 1))

        if ! wait_for_quiescence; then
            echo "エラー: 再試行前の静穏確認が ${QUIESCE_WAIT_SECS}s 待っても得られませんでした。ホスト混雑等で計測不能と判断し BLOCKED として扱います（直前の FAIL 結果は採用しない）" >&2
            return "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
        fi
        snapshot_environment retry >&2

        "$@"
        status=$?
    done

    if [ "${status}" -eq 1 ]; then
        echo "再試行をすべて使い切っても FAIL（終了コード 1）。退行として確定します" >&2
    fi

    # 上記の呼び出し対象コマンド側契約により、決定論的な環境失敗を意味する
    # BLOCKED（2）に到達した場合はここで観測ログを出す（週次 run のログから
    # 「契約どおり再試行がスキップされた／打ち切られた」ことを追跡可能にする。
    # 初回呼び出し直後・再試行ループ内のどちらで BLOCKED へ遷移しても本行を
    # 必ず通るため、両ケースを 1 箇所で観測できる。終了コード・戻り値契約自体は
    # 変えない、イシュー #479）。
    if [ "${status}" -eq "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}" ]; then
        echo "BLOCKED（終了コード ${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}）のため再試行しません（決定論的失敗は再試行対象外）" >&2
    fi

    return "${status}"
}

# 一次判定（axum 比）の最大 3 試行・多数決ラッパー（`docs/design/bench-p95-criteria.md` 5.1 節）。
# `P95_BAND=1` の `bench-accept.sh`（exit 0/1/2/3、3 は INCONCLUSIVE）を呼ぶ場合に、PASS/FAIL/BLOCKED の 3 値だけを
# 扱う `nfr6_run_with_fail_retry` の代わりに使う。
#
# 契約:
#   - 初回 PASS（0）は即確定、初回 BLOCKED（2）は即座に返す（決定論的な環境失敗は再試行が無意味。フェイルクローズ）
#   - 初回が FAIL 候補（1）または INCONCLUSIVE（3）なら、静穏確認をやり直して最大 3 試行まで多数決する
#   - 2 試行以上が同一判定（0/1/3）ならその判定で確定する。ただし FAIL（1）がちょうど 1 回だけ現れた場合は確定しない（次節）
#   - 判定が割れた場合は INCONCLUSIVE（3）を返す（多数決不成立を PASS/FAIL へ丸めない）。2 回目以降の試行が BLOCKED（2）、
#     または再試行前の静穏確認が得られなかった場合は多数決を打ち切って BLOCKED（2）を返す
#
# FAIL 単発票の非上書き: 本関数は終了コードだけで多数決するため、5.1/6.1 節が要求する「分布逸脱条件 (a) のみ該当・
# 外因の証拠 (b) を欠く試行の除外」（指標比・CPU 占有率プローブの照合が必要で、結果は REPORT_MD 側にしか残らない）は
# 厳密に行えない。保守的な近似として、3 試行中ちょうど 1 回だけ FAIL で残り 2 試行が同一の非 FAIL 判定
# （例: 1/0/0・1/3/3）の場合も、その判定で確定せず INCONCLUSIVE（3）を返す。「最初の試行が大幅な性能低下で FAIL、
# 後続が PASS」という断続的な真の退行が 2 対 1 多数決で PASS へ救済される fail-open を防ぐ。FAIL が 0 回・2 回以上の
# 場合は通常の 2/3 多数決。
# `nfr6_run_with_fail_retry` は変更しない: exit 3 は FAIL でも PASS でもないため同関数の再試行対象外の
# 分岐を素通りし、そのまま呼び出し元へ返る。
# 引数: $1 以降 実行するコマンドとその引数（例: env P95_BAND=1 bash bench-accept.sh ...）
# 戻り値: 0（PASS 確定）/ 1（FAIL 確定）/ 2（BLOCKED）/ 3（INCONCLUSIVE、多数決不成立を含む）。
# 呼び出し元: `bench-accept-exclusive.sh`（`MAJORITY_TRIALS=3` 指定時のみ）。
# セルフテスト: `scripts/tests/run-bench-band-majority-tests.sh`。
nfr6_run_with_majority() {
    "$@"
    local first_status=$?

    if [ "${first_status}" -eq 0 ]; then
        echo "初回試行が PASS（終了コード 0）。多数決なしで確定します" >&2
        return 0
    fi
    if [ "${first_status}" -eq "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}" ]; then
        echo "初回試行が BLOCKED（終了コード ${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}）。決定論的失敗のため再試行しません" >&2
        return "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
    fi

    local -a votes=("${first_status}")
    echo "初回試行が判定不能帯/FAIL 候補（終了コード ${first_status}）。多数決のため最大 2 回追加試行します" >&2

    local trial
    for trial in 2 3; do
        if ! wait_for_quiescence; then
            echo "エラー: 試行 ${trial} 回目前の静穏確認が ${QUIESCE_WAIT_SECS}s 待っても得られませんでした。BLOCKED として扱います" >&2
            return "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
        fi
        snapshot_environment "majority-trial-${trial}" >&2

        "$@"
        local status=$?
        if [ "${status}" -eq "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}" ]; then
            echo "試行 ${trial} 回目が BLOCKED（終了コード ${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}）。多数決を打ち切り BLOCKED を返します" >&2
            return "${FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE}"
        fi
        votes+=("${status}")
        echo "試行 ${trial} 回目: 終了コード ${status}" >&2

        # 2 票そろった時点で同一判定なら早期確定する（3 回目を待たない）。
        if [ "${#votes[@]}" -ge 2 ] && [ "${votes[0]}" -eq "${votes[1]}" ] && [ "${#votes[@]}" -eq 2 ]; then
            echo "2 試行連続で同一判定（終了コード ${votes[0]}）。多数決で確定します" >&2
            return "${votes[0]}"
        fi
    done

    # 3 票そろった。多数決（2/3 以上の一致）で確定する。割れた場合は
    # INCONCLUSIVE（3）を返す（fail-closed。多数決不成立を PASS/FAIL に丸めない）。
    local v0="${votes[0]}" v1="${votes[1]}" v2="${votes[2]}"

    if [ "${v0}" -eq "${v1}" ] && [ "${v1}" -eq "${v2}" ]; then
        echo "3 試行すべて同一判定（終了コード ${v0}）。確定します" >&2
        return "${v0}"
    fi

    # FAIL（1）の出現回数を数える（上記 doc comment「FAIL 単発票の非上書き」参照）。
    local fail_count=0 v
    for v in "${v0}" "${v1}" "${v2}"; do
        [ "${v}" -eq 1 ] && fail_count=$((fail_count + 1))
    done
    if [ "${fail_count}" -eq 1 ]; then
        echo "3 試行（${v0}/${v1}/${v2}）中 FAIL（終了コード 1）がちょうど 1 回のみ出現しました。" \
            "他 2 試行が一致していても多数決で上書き確定せず INCONCLUSIVE（終了コード 3）とします" \
            "（分布逸脱の可能性がある FAIL 単発票を非上書きとする fail-closed 近似、" \
            "docs/design/bench-p95-criteria.md 5.1 節・6.1 節）" >&2
        return 3
    fi

    if [ "${v0}" -eq "${v1}" ] || [ "${v0}" -eq "${v2}" ]; then
        echo "3 試行中 2 試行が同一判定（終了コード ${v0}）。多数決で確定します" >&2
        return "${v0}"
    fi
    if [ "${v1}" -eq "${v2}" ]; then
        echo "3 試行中 2 試行が同一判定（終了コード ${v1}）。多数決で確定します" >&2
        return "${v1}"
    fi
    echo "3 試行（${v0}/${v1}/${v2}）がすべて異なる判定に割れました。INCONCLUSIVE（終了コード 3）として扱います" >&2
    return 3
}

export FANDHE_BACKEND_NFR6_LOCK LOAD1_MAX QUIESCE_WAIT_SECS QUIESCE_POLL_INTERVAL_SECS FANDHE_BACKEND_NFR6_BLOCKED_EXIT_CODE

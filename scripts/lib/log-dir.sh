#!/usr/bin/env bash
# 実行ごとの一時ログ置き場（RUN_LOG_DIR）。固定名のログは、並行実行で混ざり、共有の /tmp では先回りされうるため使わない。
# 呼び出し元: scripts/ の検査スクリプトと scripts/accept/lib/common.sh が source する。単体では実行しない。

# 失敗時に表示する末尾の上限。全体では LOG_TAIL_FILES × LOG_TAIL_BYTES（80 KB）に収まる。
LOG_TAIL_LINES=20
LOG_TAIL_BYTES=4000
LOG_TAIL_FILES=20

# RUN_LOG_DIR を作り、終了時の片付けを登録する。
# - 引数: $1 名前の接頭辞、$2 location-only なら失敗時も中身を表示しない（接続先・認証情報・実データが入りうるログ用）
# - 前提: 直接実行の入口で 1 回だけ呼び、後から EXIT trap を設定しない
# - エラー: 置き場を作れない、EXIT trap が既にある、$2 が不正なら終了コード 1 で終了する
init_log_dir() {
    case "${2:-}" in
    "" | location-only) LOG_DIR_MODE="${2:-tail}" ;;
    *)
        echo "エラー: init_log_dir の引数が不正です: $2" >&2
        exit 1
        ;;
    esac
    if [ -n "$(trap -p EXIT)" ]; then
        echo "エラー: EXIT trap が設定済みのため、一時ログの片付けを登録できません" >&2
        exit 1
    fi
    RUN_LOG_DIR=""
    ensure_log_dir "$1"
    trap 'finish_log_dir "$?"' EXIT
}

# RUN_LOG_DIR が無ければ作る。本体を source して検査関数だけを呼ぶ場合のためにある。
# - 引数: $1 名前の接頭辞
# - 片付けは登録しない。init_log_dir を通らない呼び出し元は、TMPDIR を自分の置き場にして消す
ensure_log_dir() {
    [ -z "${RUN_LOG_DIR:-}" ] || return 0
    RUN_LOG_DIR="$(mktemp -d "${TMPDIR:-/tmp}/${1}.XXXXXX")" || {
        echo "エラー: 一時ログの置き場を作れません" >&2
        exit 1
    }
}

# 終了コード（$1）が 0 なら消す。0 以外なら中身のあるログだけを残し、場所と各ログの末尾を標準エラーへ出す。
# 途中の失敗で呼び出し元の終了コードを変えない。
finish_log_dir() {
    if [ "$1" -eq 0 ]; then
        rm -rf -- "${RUN_LOG_DIR}"
        return
    fi
    find "${RUN_LOG_DIR}" -type f -empty -delete || true
    if rmdir "${RUN_LOG_DIR}" 2>/dev/null; then
        return
    fi
    echo "詳細ログ: ${RUN_LOG_DIR}" >&2
    if [ "${LOG_DIR_MODE}" = tail ]; then
        print_log_tails >&2 || true
    fi
}

# 各ログの末尾を、上限の範囲で出す。件数の上限で失敗の原因が隠れないよう、エラーらしい行を含むログを先に出す。
print_log_tails() {
    local file shown=0 omitted=0 pass failed
    for pass in yes no; do
        for file in "${RUN_LOG_DIR}"/*; do
            [ -f "${file}" ] || continue
            failed=no
            if grep -qE '^error|FAIL|panicked|エラー' "${file}"; then failed=yes; fi
            [ "${failed}" = "${pass}" ] || continue
            if [ "${shown}" -ge "${LOG_TAIL_FILES}" ]; then
                omitted=$((omitted + 1))
                continue
            fi
            shown=$((shown + 1))
            print_log_tail "${file}"
        done
    done
    if [ "${omitted}" -gt 0 ]; then
        echo "ほか ${omitted} 件のログは省略"
    fi
}

# ログ 1 件（$1）の末尾を出す。制御文字を除き、行頭に名前を付けて、中身が CI の命令（`::error` 等）と解釈されるのを防ぐ。
print_log_tail() {
    local name="${1##*/}"
    echo "----- ${name} の末尾（最大 ${LOG_TAIL_LINES} 行） -----"
    LC_ALL=C tr -d '\000-\010\013-\037\177' <"$1" | tail -n "${LOG_TAIL_LINES}" | tail -c "${LOG_TAIL_BYTES}" |
        LC_ALL=C awk -v name="${name}" '{ print "[" name "] " $0 }' || true
}

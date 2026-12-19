#!/usr/bin/env bash
# 実行ごとの一時ログ置き場（RUN_LOG_DIR）。固定名のログは、並行実行で混ざり、共有の /tmp では先回りされうるため使わない。
# 呼び出し元: scripts/ の検査スクリプトと scripts/accept/lib/common.sh が source する。単体では実行しない。

# RUN_LOG_DIR を作り、終了時の片付けを登録する。
# - 引数: $1 名前の接頭辞
# - 前提: 直接実行の入口で 1 回だけ呼ぶ（EXIT trap を使うので、独自の EXIT trap と併用しない）
# - エラー: 作れなければ終了コード 1 で終了する
init_log_dir() {
    RUN_LOG_DIR="$(mktemp -d "${TMPDIR:-/tmp}/${1}.XXXXXX")" || {
        echo "エラー: 一時ログの置き場を作れません" >&2
        exit 1
    }
    trap 'finish_log_dir "$?"' EXIT
}

# 終了コード（$1）が 0 なら消す。0 以外なら中身のあるログだけを残し、場所を標準エラーへ出す。
finish_log_dir() {
    if [ "$1" -eq 0 ]; then
        rm -rf -- "${RUN_LOG_DIR}"
        return
    fi
    find "${RUN_LOG_DIR}" -type f -empty -delete
    if ! rmdir "${RUN_LOG_DIR}" 2>/dev/null; then
        echo "詳細ログ: ${RUN_LOG_DIR}" >&2
    fi
}

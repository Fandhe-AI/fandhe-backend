#!/usr/bin/env bash
# lock-check.sh: Cargo.lock の更新が追記のみかを検査する関数（source して使う）。
# - diff は差分があると終了コード 1 を返す（正常）。2 以上はエラー。pipefail / set -e の下でも
#   差分ありを失敗と取り違えないよう、出力と終了コードを分けて扱う。

# lock_is_append_only <元> <更新後>: 追記のみなら 0、削除・置換があれば 1、diff 自体のエラーは 2 を返す。
lock_is_append_only() {
    local out rc=0
    out="$(diff "$1" "$2")" || rc=$?
    case "${rc}" in
        0) return 0 ;;
        1) ;;
        *) echo "diff が失敗した（終了コード ${rc}）" >&2; return 2 ;;
    esac
    # 削除・置換の行は "<" で始まる。grep の終了コード 1（該当なし）は追記のみを意味する。
    if grep -q '^<' <<<"${out}"; then return 1; fi
    return 0
}

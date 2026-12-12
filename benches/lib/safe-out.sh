#!/usr/bin/env bash
# safe-out.sh: 出力先の symlink 脱出を防ぐ共通検査（source して使う。単体では実行しない）。
# - 関数: safe_out_abs / safe_out_path / safe_mkdir / safe_out_tree。失敗は終了コード 1 と stderr のメッセージ。
# - 経路の全要素（書き込み対象そのものを含む）が symlink でないことを要求する。
#   realpath との一致検査と同じ趣旨だが、/tmp や /var のように OS（root）が張った symlink は許可する
#   （macOS の /var -> /private/var など。root 所有 = 利用者が差し替えられない）。
# - 検査と書き込みの間の差し替え（TOCTOU）は防げない。専有実行枠・利用者専用の出力先を前提にする。

# safe_out_abs <path>: ".." を含む・空のパスを拒否し、相対パスを絶対パスにして出力する。
safe_out_abs() {
    case "$1" in
        "" | *..*) echo "出力先が不正（空または .. を含む）" >&2; return 1 ;;
        /*) printf '%s\n' "$1" ;;
        ./*) printf '%s/%s\n' "$(pwd)" "${1#./}" ;;
        *) printf '%s/%s\n' "$(pwd)" "$1" ;;
    esac
}

# safe_out_path <path> <ラベル>: 絶対パス・".." 無し・全要素（対象自身を含む）が symlink でないこと。
safe_out_path() {
    local p="$1" label="${2:-出力先}" acc="" c owner
    case "${p}" in
        "" | *..*) echo "${label} が不正（空または .. を含む）" >&2; return 1 ;;
        /*) ;;
        *) echo "${label} は絶対パスで指定する" >&2; return 1 ;;
    esac
    local IFS=/
    for c in ${p}; do
        [ -n "${c}" ] || continue
        acc="${acc}/${c}"
        if [ -L "${acc}" ]; then
            # shellcheck disable=SC2012
            owner="$(ls -ld "${acc}" | awk '{print $3}')"
            if [ "${owner}" != root ]; then
                echo "${label} の経路に symlink がある（${acc}）" >&2
                return 1
            fi
        fi
    done
}

# safe_mkdir <dir> <ラベル>: 検査してから mkdir -p し、作成後にもう一度検査する。
safe_mkdir() {
    safe_out_path "$1" "${2:-出力先}" || return 1
    mkdir -p "$1" || return 1
    safe_out_path "$1" "${2:-出力先}"
}

# safe_out_tree <dir> <ラベル>: dir 配下に symlink が 1 つも無いこと（既存ディレクトリ・ファイルの差し替え対策）。
safe_out_tree() {
    [ -d "$1" ] || return 0
    if [ -n "$(find "$1" -type l -print -quit 2>/dev/null)" ]; then
        echo "${2:-出力先} 配下に symlink がある" >&2
        return 1
    fi
}

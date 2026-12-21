#!/usr/bin/env bash
# fandhe-backend-core を `--no-default-features` でテストし、feature 無効時の境界テスト
# （ファイル先頭が `#![cfg(not(feature = ...))]` の tests/*.rs）が実際に走ったことを確かめる
# （#1437）。`--all-features` の test ジョブではこれらは cfg で除外され、コンパイルも実行もされない。
#
# 検査は fail-closed:
#   1. 期待リスト（EXPECTED）と tests/ からの自動発見を双方向に突き合わせる
#      （改名・cfg 変更・新規追加はいずれも失敗させ、リストの更新を強制する）。
#   2. `cargo nextest run` が全件成功した後、`cargo nextest list` で各バイナリが 1 件以上あることを確かめる。
#      run と list は同じ package・feature・profile で、run は失敗 0 件で終わっているため、
#      list に出た件数は実行された件数とみなせる。
#
# 使い方: bash scripts/core-no-default-features-test.sh
# セルフテスト用: --tests-dir <dir> --list-file <file>（--list-file 指定時は cargo を呼ばない）。
# 終了コード: 0=成功 / 1=検査失敗 / 2=引数不正 / その他=nextest の終了コード。
set -euo pipefail

EXPECTED=(
    plugin_boundary_disabled
    plugin_compression_boundary_disabled
    plugin_cors_boundary_disabled
    plugin_graphql_boundary_disabled
    plugin_openapi_boundary_disabled
    plugin_static_boundary_disabled
    plugin_tracing_boundary_disabled
    websocket_upgrade_disabled
)
PKG=fandhe-backend-core

usage() {
    echo "usage: $0 [--tests-dir <dir> --list-file <file>]" >&2
}

cd "$(dirname "${BASH_SOURCE[0]}")/.."

tests_dir="crates/core/tests"
list_file=""
while [ $# -gt 0 ]; do
    case "$1" in
        --tests-dir) [ $# -ge 2 ] || { usage; exit 2; }; tests_dir="$2"; shift 2 ;;
        --list-file) [ $# -ge 2 ] || { usage; exit 2; }; list_file="$2"; shift 2 ;;
        *) usage; exit 2 ;;
    esac
done

# 1. 期待リストと自動発見の双方向突き合わせ
discovered=()
for f in "${tests_dir}"/*.rs; do
    [ -e "$f" ] || continue
    if grep -q '^#!\[cfg(not(feature = ' "$f"; then
        discovered+=("$(basename "$f" .rs)")
    fi
done

for name in "${EXPECTED[@]}" ${discovered[@]+"${discovered[@]}"}; do
    if [[ ! "$name" =~ ^[a-z0-9_]+$ ]]; then
        echo "FAIL: 不正なテスト名: ${name}" >&2
        exit 1
    fi
done

status=0
for name in "${EXPECTED[@]}"; do
    if [[ ! " ${discovered[*]-} " == *" ${name} "* ]]; then
        echo "FAIL: 期待するファイルが無い、または先頭が #![cfg(not(feature = ...))] でない: ${name}" >&2
        status=1
    fi
done
for name in ${discovered[@]+"${discovered[@]}"}; do
    if [[ ! " ${EXPECTED[*]} " == *" ${name} "* ]]; then
        echo "FAIL: 期待リストに無い feature 無効テストがある（EXPECTED へ追加する）: ${name}" >&2
        status=1
    fi
done
[ "${#discovered[@]}" -gt 0 ] || { echo "FAIL: feature 無効テストが 1 本も見つからない" >&2; status=1; }
[ "$status" -eq 0 ] || exit 1

# 2. 実行と件数検査
tmp=""
if [ -z "$list_file" ]; then
    cargo nextest run -p "$PKG" --no-default-features --profile ci --color never
    tmp="$(mktemp)"
    trap 'rm -f "$tmp"' EXIT
    cargo nextest list -p "$PKG" --no-default-features --profile ci --color never --message-format oneline >"$tmp"
    list_file="$tmp"
fi

echo "== feature 無効テストの件数（${PKG} --no-default-features）=="
for name in "${EXPECTED[@]}"; do
    count="$(sed $'s/\x1b\\[[0-9;]*m//g' "$list_file" | awk -v id="${PKG}::${name}" '$1 == id { n++ } END { print n + 0 }')"
    printf '%-45s %s\n' "$name" "$count"
    if [ "$count" -lt 1 ]; then
        echo "FAIL: ${name} のテストが 1 件も実行されていない" >&2
        status=1
    fi
done
[ "$status" -eq 0 ] || exit 1
echo "OK: feature 無効テスト ${#EXPECTED[@]} 本がすべて 1 件以上実行された"

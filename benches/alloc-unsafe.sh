#!/usr/bin/env bash
# alloc-unsafe.sh: アロケータ feature を足したときの依存側 unsafe の増分を数える（イシュー #1140）。
# 対象は benches/refs の alloc-ref。「feature あり − なし」の差分パッケージ（normal・build 辺）について、
# scripts/unsafe-triage.sh と同じパターンで Rust ソースの unsafe を数え、同梱 C/C++ の規模と
# cargo geiger の値を併記して Markdown を標準出力へ出す。
# - Rust の unsafe 計数は同梱 C/C++ 本体を数えない。C 側の行数を別に出し、過小に読まれないようにする
# - 前提: cargo（--locked で fetch 済み）・jq・python3。cargo geiger は任意（未導入・取得失敗なら geiger 列と合計を「未導入」にし、0 件と読ませない）
# - 終了コード: 0 成功 / 1 実行失敗 / 2 前提エラー
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="${ROOT}/benches/refs/Cargo.toml"
UNSAFE_PATTERN='\bunsafe[[:space:]]+(fn|impl|trait|extern)\b|\bunsafe[[:space:]]*\{'
FEATURES=("mimalloc" "jemalloc")

for c in cargo jq python3; do command -v "${c}" >/dev/null 2>&1 || { echo "エラー: ${c} が必要" >&2; exit 2; }; done
cd "${ROOT}/benches/refs"
cargo fetch --locked >&2

# 依存パッケージ名の一覧（`名 版`）。feature の指定で解決が変わる。edge は `normal`（リンクされる）か
# `normal,build`（ビルド時のみのものを含む）。
deps() {
    local feat="$1" edge="$2" args=()
    [ -z "${feat}" ] || args=(--features "${feat}")
    cargo tree --locked -p alloc-ref ${args[@]+"${args[@]}"} -e "${edge}" --prefix none 2>/dev/null \
        | sed -E 's/ \(.*$//; s/ \*$//' | grep -v '^alloc-ref ' | grep -v '^fandhe-backend-' | sort -u
}

# パッケージ（名 版）のソースディレクトリ
src_dir() {
    cargo metadata --locked --all-features --format-version 1 --manifest-path "${MANIFEST}" 2>/dev/null \
        | jq -r --arg n "$1" --arg v "${2#v}" '.packages[] | select(.name==$n and .version==$v) | .manifest_path' | head -1 | xargs dirname
}

count_rust() { { grep -rEn --include='*.rs' "${UNSAFE_PATTERN}" "$1" 2>/dev/null || true; } | grep -c . || true; }
count_c() { find "$1" \( -name '*.c' -o -name '*.cc' -o -name '*.cpp' -o -name '*.h' -o -name '*.hpp' \) -type f -print0 2>/dev/null | xargs -0 cat 2>/dev/null | wc -l | tr -d ' '; }

# cargo geiger の used unsafe（パッケージ名 -> 件数）。0.13 は絶対パスの --manifest-path が要る。
# 最終行が JSON。構文が新しくて解析できないファイルは数えられない（過小になりうる）。
geiger_map() {
    local feat="$1" args=()
    [ -z "${feat}" ] || args=(--features "${feat}")
    command -v cargo-geiger >/dev/null 2>&1 || { echo '{}'; return 0; }
    cargo geiger --manifest-path "${ROOT}/benches/refs/alloc-ref/Cargo.toml" ${args[@]+"${args[@]}"} --output-format Json 2>/dev/null | tail -1 \
        | jq -c '[.packages[] | {key: (.package.id.name + " " + .package.id.version), value: (.unsafety.used | (.functions.unsafe_ + .exprs.unsafe_ + .item_impls.unsafe_ + .item_traits.unsafe_ + .methods.unsafe_))}] | from_entries' 2>/dev/null || echo '{}'
}

BASE_N="$(deps "" normal)"
BASE_A="$(deps "" normal,build)"
echo "# アロケータ依存の unsafe 増分（イシュー #1140）"
echo
echo "対象: benches/refs の alloc-ref（feature なしが対照）。Rust の unsafe は scripts/unsafe-triage.sh と同じ正規表現で数えたソース上の箇所数（テスト・例も含む）。"
echo "geiger 列は cargo geiger 0.13 の used unsafe（関数・式・impl・trait・メソッドの合計）。geiger は新しい構文のファイルを解析できず過小になりうる。"
echo "**C/C++ 本体は Rust の unsafe 計数に入らない**ため、同梱の C/C++ の行数（空行・コメント込み）を別に示す。"
echo "区分「リンク」はバイナリに入る依存、「ビルド時」は build.rs の道具で実行バイナリには入らない。"
echo
for f in "${FEATURES[@]}"; do
    echo "## feature \`${f}\`"
    echo
    echo "| 追加パッケージ | 版 | 区分 | Rust の unsafe 箇所 | geiger used | 同梱 C/C++ 行数 |"
    echo "|---|---|---|---|---|---|"
    gm="$(geiger_map "${f}")"
    added_n="$(comm -13 <(printf '%s\n' "${BASE_N}") <(deps "${f}" normal))"
    added_a="$(comm -13 <(printf '%s\n' "${BASE_A}") <(deps "${f}" normal,build))"
    tl_r=0; tl_c=0; tl_g=0; tb_r=0; tb_g=0
    while read -r name ver; do
        [ -n "${name}" ] || continue
        d="$(src_dir "${name}" "${ver}")"
        r="$(count_rust "${d}")"; c="$(count_c "${d}")"
        if [ "${gm}" = '{}' ]; then
            g="未導入"
        else
            g="$(jq -r --arg k "${name} ${ver#v}" '.[$k] // "対象外"' <<<"${gm}")"
        fi
        if printf '%s\n' "${added_n}" | grep -qxF "${name} ${ver}"; then
            kind="リンク"; tl_r=$((tl_r + r)); tl_c=$((tl_c + c)); case "${g}" in ""|*[!0-9]*) ;; *) tl_g=$((tl_g + g)) ;; esac
        else
            kind="ビルド時"; tb_r=$((tb_r + r)); case "${g}" in ""|*[!0-9]*) ;; *) tb_g=$((tb_g + g)) ;; esac
        fi
        echo "| ${name} | ${ver#v} | ${kind} | ${r} | ${g} | ${c} |"
    done <<<"${added_a}"
    if [ "${gm}" = '{}' ]; then tl_g="未導入"; tb_g="未導入"; fi
    echo "| **リンク合計** | | | **${tl_r}** | **${tl_g}** | **${tl_c}** |"
    if [ "${gm}" != '{}' ]; then tb_g="対象外"; fi
    echo "| ビルド時合計 | | | ${tb_r} | ${tb_g} | - |"
    echo
done

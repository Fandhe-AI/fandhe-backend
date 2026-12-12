#!/usr/bin/env bash
# variant.sh: BASE コミットを書き出しパッチを当てて検証・ビルドする（S3 スパイク用）。
# - 使い方: variant.sh <check|test|test-negative|build> <item|base> [--out DIR]
# - 前提: git / tar / cargo。実リポジトリの crates/ は書き換えない
# - 終了コード: 0 成功 / 1 検査・テスト失敗 / 2 使い方・前提の誤り
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(git -C "$here" rev-parse --show-toplevel)"

die() { echo "variant.sh: $1" >&2; exit "${2:-2}"; }

[ $# -ge 2 ] || die "usage: variant.sh <check|test|test-negative|build> <item|base> [--out DIR]"
cmd="$1"; item="$2"; shift 2
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) [ $# -ge 2 ] || die "--out needs a directory"; out="$2"; shift 2 ;;
    *) die "unknown argument: $1" ;;
  esac
done
[[ "$item" =~ ^[a-z0-9-]+$ ]] || die "invalid item name: $item"
# 相対パスは cd 後の CARGO_TARGET_DIR で二重に解決されるため、先に絶対化する。
if [ -n "$out" ] && [[ "$out" != /* ]]; then out="$PWD/$out"; fi

# base は「パッチなし」。BASE は派生元の項目から読む（既定 derived-flags）。
if [ "$item" = base ]; then
  base_src="$here/derived-flags/BASE"
else
  [ -d "$here/$item" ] || die "no such item: $item"
  base_src="$here/$item/BASE"
fi
[ -f "$base_src" ] || die "BASE not found: $base_src"
base="$(tr -d '[:space:]' < "$base_src")"
[[ "$base" =~ ^[0-9a-f]{40}$ ]] || die "BASE is not a full SHA"
git -C "$repo" cat-file -e "${base}^{commit}" 2>/dev/null \
  || die "BASE commit missing locally; run 'git fetch origin'"

export_tree() { # $1=dir $2..=patches
  local dir="$1"; shift
  # 誤指定（--out . や --out ~ 等）で作業ツリーを消さないよう、存在しないか空か、
  # 本スクリプトが作った目印付きのディレクトリだけを作り直す。
  if [ -e "$dir" ] && [ -n "$(ls -A "$dir" 2>/dev/null)" ] && [ ! -f "$dir/.zero-tax-tree" ]; then
    die "refusing to remove non-empty dir not created by this script: $dir" 1
  fi
  rm -rf "$dir"; mkdir -p "$dir"
  : > "$dir/.zero-tax-tree"
  git -C "$repo" archive "$base" | tar -x -C "$dir"
  local p
  for p in "$@"; do
    # 書き出し先は repo 内の可能性があり git apply は cwd 外を黙って無視するため patch を使う。
    patch -p1 -s --dry-run -d "$dir" < "$p" || die "patch does not apply: $p" 1
    patch -p1 -s -d "$dir" < "$p"
  done
}

server_struct() { # $1=tree: Server 構造体の定義区間を出力
  awk '/^pub struct Server \{/{f=1} f{print} f&&/^\}/{exit}' "$1/crates/core/src/server.rs"
}

guard() { # $1=tree
  local tree="$1" ref a b
  ref="$(mktemp -d)"
  # shellcheck disable=SC2064
  trap "rm -rf '$ref'" RETURN
  mkdir -p "$ref/crates/core/src"
  git -C "$repo" show "$base:crates/core/src/server.rs" > "$ref/crates/core/src/server.rs"
  a="$(server_struct "$tree")"; b="$(server_struct "$ref")"
  # 抽出が空だと比較が素通しになる（fail-open）ため、定義が見つからなければ失敗させる。
  [ -n "$a" ] && [ -n "$b" ] || die "Server struct definition not found (awk pattern stale)" 1
  [ "$a" = "$b" ] || die "Server struct changed (flags must be derived, not stored)" 1
}

patch_files_ok() { # $@=patches: 触るファイルが crates/core/src 配下のみか
  local p f
  for p in "$@"; do
    while IFS= read -r f; do
      case "$f" in
        /dev/null) ;;
        *..*) die "patch path contains '..': $f" 1 ;;
        crates/core/src/*) ;;
        *) die "patch touches outside crates/core/src: $f" 1 ;;
      esac
    done < <(grep -E '^(\+\+\+|---) ' "$p" | sed -E 's#^(\+\+\+|---) ##; s#\t.*$##; s#^[ab]/##')
  done
}

tree_for() { # $1=item $2=extra patch(optional)
  local it="$1" extra="${2:-}" short="${base:0:12}" dir patches=()
  dir="${out:-$here/target/tree-$it${extra:+-neg}-$short}"
  if [ "$it" != base ]; then
    patches+=("$here/$it/$it.patch")
    [ -z "$extra" ] || patches+=("$extra")
    patch_files_ok "${patches[@]}"
  fi
  if [ ${#patches[@]} -gt 0 ]; then export_tree "$dir" "${patches[@]}"; else export_tree "$dir"; fi
  [ "$it" = base ] || guard "$dir"
  printf '%s\n' "$dir"
}

pkg=(-p fandhe-backend-core)
# ホスト共有の CARGO_TARGET_DIR 等で base と項目の成果物が混ざらないよう target を木ごとに固定する。
in_tree() { local dir="$1"; shift; (cd "$dir" && CARGO_TARGET_DIR="$dir/target" "$@"); }

case "$cmd" in
  check)
    tree_for "$item" >/dev/null; echo "check OK: $item" ;;
  test)
    dir="$(tree_for "$item")"
    for f in "" cors compression cors,compression; do
      in_tree "$dir" cargo test --locked "${pkg[@]}" --features "$f" --test extension_matrix
    done
    in_tree "$dir" cargo test --locked "${pkg[@]}" --test limits_golden
    for f in "" cors,compression; do
      in_tree "$dir" cargo test --locked "${pkg[@]}" --features "$f"
      in_tree "$dir" cargo clippy --locked "${pkg[@]}" --features "$f" --all-targets -- -D warnings
    done
    echo "test OK: $item" ;;
  test-negative)
    [ "$item" != base ] || die "test-negative needs an item"
    neg="$here/$item/negative-control.patch"
    [ -f "$neg" ] || die "no negative-control.patch for $item"
    patch_files_ok "$neg"
    dir="$(tree_for "$item" "$neg")"
    # コンパイル・依存解決の失敗を「検出成功」と誤認しないよう、先にビルドだけ通す。
    in_tree "$dir" cargo test --locked "${pkg[@]}" --features cors,compression --test extension_matrix --no-run \
      || die "negative-control variant failed to build (not a detection)" 1
    in_tree "$dir" cargo clippy --locked "${pkg[@]}" --features cors,compression --all-targets -- -D warnings \
      || die "negative-control variant failed clippy (not a detection)" 1
    if in_tree "$dir" cargo test --locked "${pkg[@]}" --features cors,compression --test extension_matrix; then
      die "negative control was NOT detected by extension_matrix" 1
    fi
    echo "test-negative OK: broken variant detected" ;;
  build)
    dir="$(tree_for "$item")"
    in_tree "$dir" cargo build --release --locked "${pkg[@]}" --example core-bench
    printf '%s\n' "$dir/target/release/examples/core-bench" ;;
  *) die "unknown subcommand: $cmd" ;;
esac

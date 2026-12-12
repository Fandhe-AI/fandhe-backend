#!/usr/bin/env bash
# #1104 スパイク: patches/1104-sync-direct.patch を一時ツリーへ適用して検証・ビルドする。
# リポジトリの作業ツリー・HEAD は変更しない（git archive で書き出す）。
set -euo pipefail

usage() {
  cat <<'USAGE'
使い方: run-1104.sh [--rev <rev>] [--build-bench <絶対パスの出力先>] [--keep]
  --rev <rev>            patch の適用先（既定 HEAD）。patch はこのリポジトリの作業ツリーから読む
  --build-bench <dir>    core-bench-base / core-bench-1104 をビルドして <dir> へ置く
  --keep                 一時ツリーを残してパスを表示する
USAGE
}

rev=HEAD
out=""
keep=0
while [ $# -gt 0 ]; do
  case "$1" in
    --rev) rev="${2:?}"; shift 2 ;;
    --build-bench) out="${2:?}"; shift 2 ;;
    --keep) keep=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
if [ -n "$out" ]; then
  case "$out" in /*) ;; *) echo "--build-bench は絶対パスで指定する" >&2; exit 2 ;; esac
fi

root=$(git rev-parse --show-toplevel)
sha=$(git -C "$root" rev-parse --verify "$rev^{commit}")
patch_file="$root/benches/spikes/zero-tax/patches/1104-sync-direct.patch"

tmp=$(mktemp -d)
cleanup() { if [ "$keep" -eq 0 ]; then rm -rf "$tmp"; else echo "一時ツリー: $tmp"; fi; }
trap cleanup EXIT

export_tree() { mkdir -p "$1" && git -C "$root" archive --format=tar "$sha" | tar -x -C "$1"; }

echo "適用先: $sha"
export_tree "$tmp/src"
cd "$tmp/src"
git init -q . >/dev/null 2>&1 || true
git apply --check "$patch_file" || { echo "patch が当たらない。patch を作り直すこと（手で直さない）" >&2; exit 1; }
git apply "$patch_file"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$tmp/target}"
run() { echo "+ $*"; "$@"; }

run cargo fmt --all --check
run cargo clippy -p fandhe-backend-routes -p fandhe-backend-core --all-targets -- -D warnings
run cargo clippy -p fandhe-backend-routes -p fandhe-backend-core --all-targets \
  --features fandhe-backend-core/cors,fandhe-backend-core/compression -- -D warnings
run cargo test -p fandhe-backend-routes
run cargo test -p fandhe-backend-core
for f in cors compression cors,compression; do
  run cargo test -p fandhe-backend-core --test extension_matrix --features "$f"
done
echo "--- alloc 差分（旧経路 - 直接経路 = 1 が期待値）"
run cargo test -p fandhe-backend-routes --test alloc_sync_direct -- --nocapture

if [ -n "$out" ]; then
  mkdir -p "$out"
  base="$tmp/base"
  export_tree "$base"
  echo "--- bench ビルド（base）"
  (cd "$base" && CARGO_TARGET_DIR="$tmp/target-base" cargo build --release --example core-bench -p fandhe-backend-core)
  cp "$tmp/target-base/release/examples/core-bench" "$out/core-bench-base"
  echo "--- bench ビルド（#1104）"
  run cargo build --release --example core-bench -p fandhe-backend-core
  cp "$CARGO_TARGET_DIR/release/examples/core-bench" "$out/core-bench-1104"
  echo "$sha" >"$out/SOURCE_SHA"
  echo "出力: $out/core-bench-base $out/core-bench-1104"
fi
echo "OK: #1104 スパイクの検証がすべて通った"

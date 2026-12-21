#!/usr/bin/env bash
# docs/guide・docs/api の Rust のコード例をコンパイルして検査する（イシュー #1444）。
#
# 検査の本体は `tools/doc-examples`（root workspace に入れない独立クレート）。
# 例の登録と除外の理由は tools/doc-examples/src/manifest.rs、仕組みと足し方は
# tools/doc-examples/README.md を参照。
#
# 使い方: bash scripts/doc-examples-check.sh
# 終了コード: 0 = 全例が通った / 非 0 = 整形違反・登録の不整合・コンパイルまたはテストの失敗
set -euo pipefail

if [ "$#" -gt 0 ]; then
  echo "usage: bash scripts/doc-examples-check.sh（引数は取りません）" >&2
  exit 2
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$REPO_ROOT/tools/doc-examples/Cargo.toml"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target/doc-examples}"

cargo fmt --check --manifest-path "$MANIFEST"
if ! cargo test --manifest-path "$MANIFEST" --target-dir "$TARGET_DIR"; then
  echo "doc-examples-check: 失敗。エラーの mod 名（例: guide_tutorial_l34）は docs/guide/tutorial.md の 34 行目の例を指す。" >&2
  echo "doc-examples-check: 登録の不整合は tools/doc-examples/README.md を参照。" >&2
  exit 1
fi

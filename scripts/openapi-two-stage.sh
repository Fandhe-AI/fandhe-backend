#!/usr/bin/env bash
# openapi 2 段階ビルド検証（docs/spec/05-tasks.md）。
#
# OpenAPI 定義（crates/plugin-openapi の ApiDoc）とサーバー本体は「gen-openapi CLI 実行 →
# openapi.json 生成 → openapi.json を静的埋め込みするクレート（fandhe-backend-plugin-openapi）
# を含むサーバー本体ビルド」の 2 段階になる。この順序を CI（ci.yml の openapi-two-stage
# ジョブ）・ローカルから同一コマンドで再現する薄いラッパー。cargo を直列実行するだけで
# パースロジックを持たないため、scripts/tests/ に専用セルフテストは設けない。
#
# - stage 1: gen-openapi CLI をビルド・実行し、コミット済みの openapi.json と openapi.yaml が
#   ApiDoc の最新定義から生成した内容と一致するかを `--check` で検証する（fail-closed。
#   乖離時は非 0 終了、.claude/rules/security.md A08）。json/yaml の両対象化は gen-openapi 側が
#   担うため、本スクリプトの呼び出し引数は変わらない。
# - stage 2: ワークスペース全体を --all-features でビルドする。埋め込み済みの
#   openapi.json / openapi.yaml と、`openapi` feature 配線も自動的にカバーする。
#
# 使い方: bash scripts/openapi-two-stage.sh [--update]
#   --update: stage 1 を --check ではなく in-place 再生成にして stage 2 を実行する（開発者向け）
set -euo pipefail

usage() {
  echo "usage: $0 [--update]" >&2
  echo "  （引数なし）: stage 1 を --check で検証してから stage 2 をビルドする（CI 既定）" >&2
  echo "  --update    : stage 1 で openapi.json を再生成してから stage 2 をビルドする（開発者向け）" >&2
}

gen_openapi_arg="--check"
case "${1:-}" in
  "") ;;
  --update)
    gen_openapi_arg="--update"
    ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    echo "未知の引数: $1" >&2
    usage
    exit 2
    ;;
esac

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${repo_root}"

echo "== stage 1: gen-openapi CLI（${gen_openapi_arg}） =="
cargo run -p fandhe-backend-plugin-openapi --features gen-cli --bin gen-openapi -- "${gen_openapi_arg}"

echo "== stage 2: cargo build --workspace --all-features =="
cargo build --workspace --all-features

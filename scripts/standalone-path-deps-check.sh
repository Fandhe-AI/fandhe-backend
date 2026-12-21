#!/usr/bin/env bash
# templates/*・examples/* を、リポジトリ内のクレート（path 依存）のままビルド・テストする。
#
# standalone-crates-io-check.sh は path を外して crates.io 公開版で検証する（コピーして使う利用者の
# 視点）。本スクリプトはその逆で、crates/ の API 変更でサンプルが壊れたことを PR の段階で検出する。
# 呼び出し元: .github/workflows/ci.yml の standalone-path-deps ジョブ（ローカルでも同一コマンドで再現できる）。
#
# 引数なし: 各 manifest について (a) 解決された fandhe-backend-* がすべて path 依存で crates/ 配下を
#   指すこと、(b) cargo test が通ることを確かめる。対象 0 件・path 依存でない・テスト失敗は exit 1
#   （SKIP は設けない。fail-closed、.claude/rules/security.md）。target は 1 つ共有する。
# 終了コード: 0 成功 / 1 検出・失敗 / 2 使い方の誤り。
set -euo pipefail

usage() {
    echo "usage: $0" >&2
}

case "${1:-}" in
    "") ;;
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
if [ "$#" -gt 0 ]; then usage; exit 2; fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# STANDALONE_PATH_DEPS_ROOT はセルフテスト専用（フィクスチャのルートを差し替える）。
REPO_ROOT="${STANDALONE_PATH_DEPS_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"

for tool in cargo jq; do
    if ! command -v "${tool}" >/dev/null 2>&1; then
        echo "エラー: ${tool} が見つかりません" >&2
        exit 1
    fi
done

manifests=()
for m in "${REPO_ROOT}"/templates/*/Cargo.toml "${REPO_ROOT}"/examples/*/Cargo.toml; do
    [ -f "${m}" ] && manifests+=("${m}")
done
if [ "${#manifests[@]}" -eq 0 ]; then
    echo "エラー: templates/*・examples/* に対象クレートがありません（構成のドリフト）" >&2
    exit 1
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target/standalone-path-deps}"

pass=0
fail=0
for manifest in "${manifests[@]}"; do
    name="${manifest#"${REPO_ROOT}"/}"
    name="${name%/Cargo.toml}"
    echo "=== ${name} ==="

    # (a) 解決された fandhe-backend-* がすべて path 依存で、crates/ 配下を指すこと。
    if ! meta="$(cargo metadata --format-version 1 --manifest-path "${manifest}")"; then
        echo "FAIL ${name}: cargo metadata が失敗" >&2
        fail=$((fail + 1))
        continue
    fi
    if ! jq -e --arg crates "${REPO_ROOT}/crates/" --arg self "${manifest}" '
        [.packages[]
         | select(.name | startswith("fandhe-backend-"))
         | select(.manifest_path != $self)] as $deps
        | ($deps | length) > 0
          and ($deps | all(.source == null and (.manifest_path | startswith($crates))))
    ' >/dev/null <<<"${meta}"; then
        echo "FAIL ${name}: fandhe-backend-* がリポジトリ内の path 依存で解決されていない（0 件または crates.io 参照）" >&2
        fail=$((fail + 1))
        continue
    fi

    # (b) テスト（ビルドを兼ねる）。
    if cargo test --manifest-path "${manifest}"; then
        echo "PASS ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: cargo test が失敗" >&2
        fail=$((fail + 1))
    fi
done

echo "PASS ${pass} / FAIL ${fail}"
[ "${fail}" -eq 0 ]

#!/usr/bin/env bash
# validate-result.sh: 結果 JSON（fandhe-bench-result）を JSON Schema と意味検査で検証する。
# - 前提: python3 と jsonschema==4.26.0（自動インストールはしない）
# - 終了コード: 0 妥当 / 1 不正 / 2 前提・使い方の誤り
# - 使い方: bash benches/validate-result.sh <result.json>...
# 詳細は benches/README.md「結果 JSON スキーマ v1」節。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PY="${VALIDATE_RESULT_PYTHON:-python3}"

usage() { echo "usage: bash benches/validate-result.sh <result.json>..." >&2; }

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  "") usage; exit 2 ;;
  -*) echo "未知のオプション: $1" >&2; usage; exit 2 ;;
esac

if ! command -v "${PY}" >/dev/null 2>&1; then
  echo "python3 が見つかりません。導入してから再実行してください。" >&2
  exit 2
fi
# -E: PYTHON* 環境変数を無視する。-I は user site を隠すため使わない。
if ! "${PY}" -E -c 'import jsonschema, referencing; from jsonschema import Draft202012Validator' >/dev/null 2>&1; then
  echo "jsonschema が見つかりません。次で導入してください（自動導入はしません）:" >&2
  echo '  python3 -m pip install --user "jsonschema==4.26.0"' >&2
  exit 2
fi

exec "${PY}" -E "${SCRIPT_DIR}/lib/validate_result.py" "$@"

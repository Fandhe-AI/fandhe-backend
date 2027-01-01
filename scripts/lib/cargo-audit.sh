#!/usr/bin/env bash
# cargo audit の唯一の実行口と、deny.toml の ignore の読み取り。
# 指摘の例外を deny.toml だけに書かせるため、cargo audit の設定ファイルは拒否する。
# 呼び出し元: audit-triage.sh・dep-audit-refs.sh・accept/ の検証スクリプトが source する。単体では実行しない。
# 直接呼び出しが無いことは scripts/tests/run-triage-tests.sh が検査する。

# 引数をそのまま渡して cargo audit を実行する。
# - 前提: 作業ディレクトリがリポジトリのルート（cargo audit が設定を探すのは、作業ディレクトリと CARGO_HOME だけ）
# - 戻り値: cargo audit の終了コード。設定ファイルがあれば、中身を問わず実行せずに 3
run_cargo_audit() {
    local config
    for config in ".cargo/audit.toml" "${CARGO_HOME:-${HOME:-}/.cargo}/audit.toml"; do
        # -L はリンク切れのシンボリックリンクも拒否するため
        if [ -e "${config}" ] || [ -L "${config}" ]; then
            echo "エラー: ${config} があるため監査しません（cargo audit の指摘を記録なしに消せるため）。例外は理由つきで deny.toml に書いてください" >&2
            return 3
        fi
    done
    cargo audit "$@"
}

# deny.toml の [advisories] ignore の ID を 1 行ずつ出す。
# - 戻り値: 0 = 成功。1 = python3・ファイルの欠落、TOML 不正、reason 欠落、ID 形式違反（何も出さない）
print_advisory_ignores() {
    local deny_toml="$1"
    if ! command -v python3 >/dev/null 2>&1; then
        echo "エラー: python3 が見つかりません。導入してください: python3 (3.11 以上)" >&2
        return 1
    fi
    if [ ! -f "${deny_toml}" ]; then
        echo "エラー: ${deny_toml} がありません" >&2
        return 1
    fi
    python3 -I - "${deny_toml}" <<'PY'
import re, sys
try:
    import tomllib
except ImportError:
    print("エラー: python3 3.11 以上が必要です（tomllib）", file=sys.stderr)
    sys.exit(1)
path = sys.argv[1]
try:
    with open(path, "rb") as f:
        data = tomllib.load(f)
except Exception as e:
    print(f"エラー: {path} を TOML として読めません: {e}", file=sys.stderr)
    sys.exit(1)
ignore = data.get("advisories", {}).get("ignore", [])
ok = True
ids = []
if not isinstance(ignore, list):
    print(f"エラー: {path} の advisories.ignore が配列ではありません", file=sys.stderr)
    sys.exit(1)
for i, ent in enumerate(ignore):
    if not isinstance(ent, dict):
        print(f"エラー: {path} の ignore[{i}] が reason 付きの表ではありません", file=sys.stderr)
        ok = False
        continue
    aid = ent.get("id")
    reason = ent.get("reason")
    if not isinstance(aid, str) or not re.fullmatch(r"RUSTSEC-[0-9]{4}-[0-9]{4}", aid):
        print(f"エラー: {path} の ignore[{i}] の id が RUSTSEC-YYYY-NNNN 形式ではありません", file=sys.stderr)
        ok = False
        continue
    if not isinstance(reason, str) or not reason.strip():
        print(f"エラー: {path} の {aid} に reason がありません（理由は必須）", file=sys.stderr)
        ok = False
        continue
    ids.append(aid)
if not ok:
    sys.exit(1)
for aid in ids:
    print(aid)
PY
}

# cargo audit --json の出力が検査結果として成立しているかを確認する（fail-closed）。
# advisory DB 取得失敗・lock 解析エラー等で空・不正な出力になった場合に「脆弱性なし」と
# 誤認しないよう、.vulnerabilities.count が数値で存在することを要求する。
audit_json_valid() {
    local f="$1"
    [ -s "${f}" ] && jq -e '(.vulnerabilities.count | type) == "number"' "${f}" >/dev/null 2>&1
}

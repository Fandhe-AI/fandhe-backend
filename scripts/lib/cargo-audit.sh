#!/usr/bin/env bash
# cargo audit の唯一の実行口。指摘の例外を deny.toml だけに書かせるため、cargo audit の設定ファイルを拒否する。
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
            echo "エラー: ${config} があるため監査しません（cargo audit の指摘を記録なしに消せるため）。例外は理由つきで deny.toml に書いてください（ルートの lock の指摘は deny.toml では消えないため、依存を更新するか置き換えてください）" >&2
            return 3
        fi
    done
    cargo audit "$@"
}

# cargo audit --json の出力が検査結果として成立しているかを確認する（fail-closed）。
# advisory DB 取得失敗・lock 解析エラー等で空・不正な出力になった場合に「脆弱性なし」と
# 誤認しないよう、.vulnerabilities.count が数値で存在することを要求する。
audit_json_valid() {
    local f="$1"
    [ -s "${f}" ] && jq -e '(.vulnerabilities.count | type) == "number"' "${f}" >/dev/null 2>&1
}

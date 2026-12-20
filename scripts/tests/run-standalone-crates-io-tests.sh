#!/usr/bin/env bash
# run-standalone-crates-io-tests.sh: standalone-crates-io-check.sh --versions-only のセルフテスト。
# 一時ディレクトリのフィクスチャで、templates/*・examples/* と examples/README.md の版の照合と、
# templates/* の AGENTS.md の検査を確かめる
# （ネットワーク・cargo 不要。crates.io からのビルド検証は対象外）。
# 終了コード: 0 全件成功 / 1 失敗
# shellcheck disable=SC2016 # フィクスチャの Markdown のバッククォートは展開させない
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="${SCRIPT_DIR}/../standalone-crates-io-check.sh"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/standalone-check.XXXXXX")"
trap 'rm -rf -- "${tmp}"' EXIT

fail=0

# 版 1 つのクレート（ディレクトリ version）を作る。パッケージ自身の版は照合の対象外であることも兼ねて確かめる。
write_crate() {
    mkdir -p "${tmp}/$1"
    cat >"${tmp}/$1/Cargo.toml" <<TOML
[package]
name = "${1##*/}"
version = "0.1.0"

[dependencies]
fandhe-backend-core = { version = "$2", path = "../../crates/core", features = [
  "cors",
] }
fandhe-backend-http = { version = "$2", path = "../../crates/http" }
tokio = { version = "1", features = ["macros"] }
TOML
}
write_readme() { printf '%s\n' "$@" >"${tmp}/examples/README.md"; }
reset_fixture() {
    rm -rf -- "${tmp}/examples" "${tmp}/templates"
    write_crate templates/app 1.2.3
    printf '# AGENTS.md\n' >"${tmp}/templates/app/AGENTS.md"
    write_crate examples/with-a 1.2.3
    write_crate examples/with-b 1.2.3
    write_readme '- 依存は `version = "1.2.3"` + `path = "../../crates/..."` の併記。'
}

# 名前・期待する終了コード・出力に含まれるべき文字列・スクリプトの引数。
expect() {
    local name="$1" want="$2" text="$3" out got=0
    shift 3
    out="$(STANDALONE_CHECK_ROOT="${tmp}" bash "${CHECK}" "$@" 2>&1)" || got=$?
    if [ "${got}" -ne "${want}" ] || [[ "${out}" != *"${text}"* ]]; then
        echo "失敗: ${name}（期待 ${want}・「${text}」 / 実際 ${got}）" >&2
        printf '%s\n' "${out}" >&2
        fail=1
    else
        echo "ok: ${name}"
    fi
}

reset_fixture
expect "一致" 0 "一致: 1.2.3" --versions-only

write_readme '`version = "1.2.2"`'
expect "README だけ古い" 1 "README.md の版 1.2.2" --versions-only

write_readme '`version = "1.2.3"`' '`version = "1.2.2"`'
expect "README の一部だけ古い" 1 "README.md の版 1.2.2" --versions-only

# 完全一致で比べる（`.` を任意の 1 文字と扱わない・前方一致にしない）。
write_readme '`version = "1.2.30"`'
expect "前方一致は不一致" 1 "README.md の版 1.2.30" --versions-only

write_readme '版の記載なし'
expect "README に記載なし" 1 "版の記載" --versions-only

rm -- "${tmp}/examples/README.md"
expect "README なし" 1 "README.md が見つかりません" --versions-only

reset_fixture
write_crate examples/with-b 1.2.2
expect "サンプル間の不揃い" 1 "1.2.2 examples/with-b/Cargo.toml" --versions-only

reset_fixture
write_crate templates/app 1.2.2
expect "テンプレートだけ古い" 1 "1.2.2 templates/app/Cargo.toml" --versions-only

reset_fixture
sed '/^fandhe-backend-http/s/1\.2\.3/1.2.2/' "${tmp}/templates/app/Cargo.toml" >"${tmp}/new.toml"
mv -- "${tmp}/new.toml" "${tmp}/templates/app/Cargo.toml"
expect "テンプレートの依存の一部だけ古い" 1 "1.2.2 templates/app/Cargo.toml" --versions-only

reset_fixture
printf '[package]\nname = "app"\nversion = "1.2.3"\n' >"${tmp}/templates/app/Cargo.toml"
expect "テンプレートから版を読み取れない" 1 "templates/app/Cargo.toml から" --versions-only

reset_fixture
rm -rf -- "${tmp}/templates/app"
expect "テンプレート 0 件" 1 "templates/*/Cargo.toml が 1 件も見つかりません" --versions-only

reset_fixture
printf '[package]\nname = "with-b"\nversion = "1.2.3"\n' >"${tmp}/examples/with-b/Cargo.toml"
expect "サンプルから版を読み取れない" 1 "with-b/Cargo.toml から" --versions-only

reset_fixture
rm -rf -- "${tmp}/examples/with-a" "${tmp}/examples/with-b"
expect "サンプル 0 件" 1 "examples/*/Cargo.toml が 1 件も見つかりません" --versions-only

# AGENTS.md は templates/* だけに求める（フィクスチャの examples/* には置いていない）。
reset_fixture
expect "AGENTS.md あり" 0 "AGENTS.md: 1 件" --versions-only

rm -- "${tmp}/templates/app/AGENTS.md"
expect "AGENTS.md なし" 1 "templates/app/AGENTS.md が見つかりません" --versions-only

: >"${tmp}/templates/app/AGENTS.md"
expect "AGENTS.md が空" 1 "templates/app/AGENTS.md が空です" --versions-only

printf ' \n\t\n' >"${tmp}/templates/app/AGENTS.md"
expect "AGENTS.md が空白だけ" 1 "templates/app/AGENTS.md が空です" --versions-only

reset_fixture
write_crate templates/other 1.2.3
expect "一部のテンプレートだけ AGENTS.md なし" 1 "templates/other/AGENTS.md が見つかりません" --versions-only

reset_fixture
rm -- "${tmp}/templates/app/AGENTS.md"
expect "引数なしでも AGENTS.md を検査する" 1 "templates/app/AGENTS.md が見つかりません"

# 全体の実行でも、ビルドの前に照合で止まる。
reset_fixture
write_readme '`version = "1.2.2"`'
expect "引数なしでも照合する" 1 "README.md の版 1.2.2"

expect "未知の引数" 2 "未知の引数" --unknown
expect "余分な引数" 2 "引数が多すぎます" --versions-only --unknown

if [ "${fail}" -ne 0 ]; then
    echo "run-standalone-crates-io-tests.sh: 失敗あり" >&2
    exit 1
fi
echo "run-standalone-crates-io-tests.sh: 全件成功"

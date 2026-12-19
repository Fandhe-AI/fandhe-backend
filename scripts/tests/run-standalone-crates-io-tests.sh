#!/usr/bin/env bash
# run-standalone-crates-io-tests.sh: standalone-crates-io-check.sh --versions-only のセルフテスト。
# 一時ディレクトリのフィクスチャで、examples/README.md と各サンプルの版の照合を確かめる
# （ネットワーク・cargo 不要。crates.io からのビルド検証は対象外）。
# 終了コード: 0 全件成功 / 1 失敗
# shellcheck disable=SC2016 # フィクスチャの Markdown のバッククォートは展開させない
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="${SCRIPT_DIR}/../standalone-crates-io-check.sh"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/standalone-check.XXXXXX")"
trap 'rm -rf -- "${tmp}"' EXIT

fail=0

# 版 1 つのサンプル（name version）を作る。パッケージ自身の版は照合の対象外であることも兼ねて確かめる。
write_example() {
    mkdir -p "${tmp}/examples/$1"
    cat >"${tmp}/examples/$1/Cargo.toml" <<TOML
[package]
name = "$1"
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
    rm -rf -- "${tmp}/examples"
    write_example with-a 1.2.3
    write_example with-b 1.2.3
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
write_example with-b 1.2.2
expect "サンプル間の不揃い" 1 "揃っていません" --versions-only

reset_fixture
printf '[package]\nname = "with-b"\nversion = "1.2.3"\n' >"${tmp}/examples/with-b/Cargo.toml"
expect "サンプルから版を読み取れない" 1 "with-b/Cargo.toml から" --versions-only

reset_fixture
rm -rf -- "${tmp}/examples/with-a" "${tmp}/examples/with-b"
expect "サンプル 0 件" 1 "1 件も見つかりません" --versions-only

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

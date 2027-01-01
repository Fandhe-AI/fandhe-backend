#!/usr/bin/env bash
# トリアージロジックのセルフテスト:
# audit-triage.sh / unsafe-triage.sh / dep-audit.sh・dep-audit-refs.sh（独立 workspace の発見・lock の一時生成・
# ignore 導出・監査の成否）を、ネットワーク・cargo ビルドに依存しないフィクスチャ・擬似クレート・偽の cargo で
# 検証する。ci.yml の unsafe-triage ジョブから呼ばれる。
#
# 各テストは独立した assert 関数で実行し、失敗があれば非 0 で終了する
# （フェイルクローズ、.claude/rules/security.md）。
#
# #511/#514: assert 関数は `printf '%s' "$haystack"` を grep -qF へパイプで渡すような
# 実装を使わない。`set -euo pipefail` 下では grep -q の早期終了で printf 側が
# SIGPIPE/EPIPE を受け、needle がマッチしているのにパイプライン全体が非 0 になり
# 誤 FAIL する flake（CI run 31011587701 で実測）が起こりうる。bash 組み込みの
# `[[ "$haystack" == *"$needle"* ]]` はプロセス生成・パイプを伴わず決定的に判定できる。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPTS_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
FIXTURES_DIR="${SCRIPT_DIR}/fixtures"

PASS_COUNT=0
FAIL_COUNT=0

fail() {
    echo "FAIL: $1" >&2
    FAIL_COUNT=$((FAIL_COUNT + 1))
}

pass() {
    echo "PASS: $1"
    PASS_COUNT=$((PASS_COUNT + 1))
}

assert_exit_code() {
    local desc="$1"
    local expected="$2"
    local actual="$3"
    if [ "${expected}" -eq "${actual}" ]; then
        pass "${desc}（exit code: ${actual}）"
    else
        fail "${desc}（期待 exit code: ${expected}, 実際: ${actual}）"
    fi
}

# haystack に needle が固定文字列として含まれるかを判定する（#511/#514: パイプで
# printf を grep -q へつなぐ型実装は SIGPIPE/EPIPE 由来の誤 FAIL を招くため
# bash 組み込みパターンマッチを使う。needle は必ずダブルクォートで囲み glob
# メタ文字を文字どおりに扱わせる）。
assert_contains() {
    local desc="$1"
    local haystack="$2"
    local needle="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        pass "${desc}"
    else
        fail "${desc}（'${needle}' が出力に含まれません）"
    fi
}

assert_eq() {
    if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待: $2, 実際: $3）"; fi
}

# haystack に needle が含まれないことを判定する（assert_contains の否定版）。
# #511/#514 の修正前は各呼び出し箇所で printf を grep -q へパイプで直接つなぐ実装を
# 使っており、EPIPE でパイプラインが非 0 になった場合に「含まれていない」側（pass）へ
# 誤って倒れる fail-open の潜在欠陥も併せ持っていた。bash 組み込み判定はこの経路自体が
# ないため、誤 pass・誤 fail のいずれも構造的に起こらない。
assert_not_contains() {
    local desc="$1"
    local haystack="$2"
    local needle="$3"
    if [[ "${haystack}" == *"${needle}"* ]]; then
        fail "${desc}（'${needle}' が出力に混入しています）"
    else
        pass "${desc}"
    fi
}

# ==================================================
# audit-triage.sh のテスト
# ==================================================

echo "===== audit-triage.sh: audit-clean.json ====="
set +e
out_clean="$(bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-clean.json" 2>&1)"
exit_clean=$?
set -e
assert_exit_code "audit-clean は exit 0" 0 "${exit_clean}"
assert_contains "audit-clean のレポートに『該当なし』が3回分含まれる" "${out_clean}" "該当なし"
# #226: 該当エントリがない区分には検証方法・リスク欄を出力しない設計を固定する
# （非空分岐限定の出力であることの negative assert）。
assert_not_contains "audit-clean（該当なし）のレポートに検証方法欄が出力されない" "${out_clean}" "検証方法:"
assert_not_contains "audit-clean（該当なし）のレポートにリスク欄が出力されない" "${out_clean}" "リスク:"

echo "===== audit-triage.sh: audit-patched.json ====="
set +e
out_patched="$(bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-patched.json" 2>&1)"
exit_patched=$?
set -e
assert_exit_code "audit-patched は exit 1（vulnerability あり）" 1 "${exit_patched}"
assert_contains "audit-patched のレポートに自動更新提案の advisory ID を含む" "${out_patched}" "RUSTSEC-2099-0001"
assert_contains "audit-patched のレポートに cargo update 提案を含む" "${out_patched}" "cargo update -p example-crate"
# #226: 改善提案フローの必須 5 項目（背景・根拠データ／検証方法／リスク）を機械確認する。
assert_contains "audit-patched のレポートに背景・根拠データ欄を含む" "${out_patched}" "背景・根拠データ"
assert_contains "audit-patched のレポートに検証方法欄を含む" "${out_patched}" "検証方法:"
assert_contains "audit-patched のレポートに検証方法として dep-audit.sh 再実行を含む" "${out_patched}" "scripts/dep-audit.sh"
assert_contains "audit-patched のレポートにリスク欄を含む" "${out_patched}" "リスク:"
assert_contains "audit-patched のリスク欄に『対応しない場合』を含む" "${out_patched}" "対応しない場合:"

echo "===== audit-triage.sh: audit-unpatched-warning.json ====="
set +e
out_unpatched="$(bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-unpatched-warning.json" 2>&1)"
exit_unpatched=$?
set -e
assert_exit_code "audit-unpatched-warning は exit 1（vulnerability あり）" 1 "${exit_unpatched}"
assert_contains "要エスカレーションの advisory ID を含む" "${out_unpatched}" "RUSTSEC-2099-0002"
assert_contains "情報（記録・監視）の advisory ID を含む" "${out_unpatched}" "RUSTSEC-2099-0003"
assert_contains "エスカレーション推奨アクション文言を含む" "${out_unpatched}" "ユーザーへエスカレーション"
# #226: 要エスカレーション区分・情報区分の双方に検証方法・リスク欄が出力されることを確認する。
assert_contains "audit-unpatched-warning のレポートに検証方法欄を含む" "${out_unpatched}" "検証方法:"
assert_contains "audit-unpatched-warning のレポートにリスク欄を含む" "${out_unpatched}" "リスク:"
assert_contains "要エスカレーション区分のリスク文言（未対応のまま残置）を含む" "${out_unpatched}" "未対応のまま残置される"
assert_contains "情報区分の検証方法文言（継続監視）を含む" "${out_unpatched}" "継続監視"

echo "===== audit-triage.sh: --output オプション ====="
OUTPUT_TMP="$(mktemp)"
bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-clean.json" --output "${OUTPUT_TMP}" > /dev/null
if [ -s "${OUTPUT_TMP}" ]; then
    pass "--output で指定したファイルにレポートが書き出される"
else
    fail "--output で指定したファイルが空、または生成されていません"
fi
rm -f "${OUTPUT_TMP}"

echo "===== audit-triage.sh: --vuln-ids-output は warnings の advisory ID を含まない ====="
# 回帰テスト: CI の Issue 起票ステップが markdown レポート全体を正規表現で走査すると
# 「情報（記録・監視）」区分（warnings）の advisory ID まで vulnerability として拾って
# しまい、audit-triage.sh が exit 0（vulnerability なし）でも Issue が起票されうる
# 不整合があった。--vuln-ids-output は vulnerabilities.list[] のみに限定する。
VULN_IDS_TMP="$(mktemp)"
set +e
bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-unpatched-warning.json" --vuln-ids-output "${VULN_IDS_TMP}" > /dev/null 2>&1
set -e
vuln_ids_content="$(cat "${VULN_IDS_TMP}")"
assert_contains "--vuln-ids-output に要エスカレーションの advisory ID を含む" "${vuln_ids_content}" "RUSTSEC-2099-0002"
assert_not_contains "--vuln-ids-output に warnings の advisory ID が混入しない" "${vuln_ids_content}" "RUSTSEC-2099-0003"
rm -f "${VULN_IDS_TMP}"

VULN_IDS_CLEAN_TMP="$(mktemp)"
bash "${SCRIPTS_DIR}/audit-triage.sh" --input "${FIXTURES_DIR}/audit-clean.json" --vuln-ids-output "${VULN_IDS_CLEAN_TMP}" > /dev/null
if [ -s "${VULN_IDS_CLEAN_TMP}" ]; then
    fail "vulnerability なしの fixture で --vuln-ids-output が空でない"
else
    pass "vulnerability なしの fixture では --vuln-ids-output が空になる"
fi
rm -f "${VULN_IDS_CLEAN_TMP}"

# ==================================================
# unsafe-triage.sh のテスト
# 実 workspace（crates/）を汚さないよう、一時ディレクトリに擬似 crates/ を作って
# unsafe-triage.sh を REPO_ROOT ごと差し替えて実行する。
# ==================================================

run_unsafe_triage_in() {
    local workdir="$1"
    shift
    # FANDHE_BACKEND_UNSAFE_TRIAGE_REPO_ROOT で擬似 workspace を指す（unsafe-triage.sh 側の
    # テスト注入口）。実 workspace の crates/・scripts/unsafe-baseline.json は
    # 一切変更しない。
    # 依存計数用の metadata は ${workdir}/meta.json（無ければ依存なしの最小形）を注入する。
    if [ ! -f "${workdir}/meta.json" ]; then
        put_dep "${workdir}" safedep 1.0.0 'pub fn ok() {}'
        write_meta "${workdir}" null safedep:1.0.0:null
    fi
    FANDHE_BACKEND_UNSAFE_TRIAGE_REPO_ROOT="${workdir}" \
        FANDHE_BACKEND_UNSAFE_TRIAGE_METADATA_FILE="${workdir}/meta.json" \
        bash "${SCRIPTS_DIR}/unsafe-triage.sh" "$@"
}

# 擬似 metadata を ${workdir}/meta.json へ書く。
# 引数: workdir、publish 値の JSON（既定 null=公開）、以降は依存 "name:ver:kind"（kind=null|build|dev）。
# 依存のソースは ${workdir}/deps/<name>-<ver>/ に置く。
write_meta() {
    local workdir="$1" publish="${2:-null}"
    shift; shift || true
    local deps_json="[]" spec n v k
    for spec in "$@"; do
        IFS=: read -r n v k <<< "${spec}"
        deps_json="$(jq -c --arg n "${n}" --arg v "${v}" --arg k "${k}" \
            '. + [{name:$n, version:$v, kind:(if $k=="null" then null else $k end)}]' <<< "${deps_json}")"
    done
    jq -n --arg dir "${workdir}" --argjson publish "${publish}" --argjson deps "${deps_json}" '
        {packages: ([{name:"root", id:"root 0.1.0", version:"0.1.0", publish:$publish,
                      manifest_path:"\($dir)/crates/pseudo-crate/Cargo.toml"}]
                    + [$deps[] | {name, version, id:"\(.name) \(.version)", publish:null,
                                  manifest_path:"\($dir)/deps/\(.name)-\(.version)/Cargo.toml"}]),
         workspace_members: ["root 0.1.0"],
         resolve: {nodes: ([{id:"root 0.1.0",
                             deps: [$deps[] | {pkg:"\(.name) \(.version)", dep_kinds:[{kind:.kind}]}]}]
                           + [$deps[] | {id:"\(.name) \(.version)", deps:[]}])}}' > "${workdir}/meta.json"
}

# 依存ソースを置く。引数: workdir name ver 本文
put_dep() {
    mkdir -p "$1/deps/$2-$3/src"
    printf '%s\n' "$4" > "$1/deps/$2-$3/src/lib.rs"
}

setup_pseudo_workspace() {
    local base
    base="$(mktemp -d)"
    mkdir -p "${base}/crates/pseudo-crate/src"
    mkdir -p "${base}/scripts"
    echo "${base}"
}

echo "===== unsafe-triage.sh: 初回ベースライン生成（unsafe なし） ====="
WS1="$(setup_pseudo_workspace)"
cat > "${WS1}/crates/pseudo-crate/src/lib.rs" <<'EOF'
//! テスト用の擬似クレート（unsafe なし）。
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}
EOF
set +e
out1="$(run_unsafe_triage_in "${WS1}" --update-baseline 2>&1)"
exit1=$?
set -e
assert_exit_code "unsafe なし擬似クレートの --update-baseline は exit 0" 0 "${exit1}"
if [ -f "${WS1}/scripts/unsafe-baseline.json" ]; then
    pass "ベースラインファイルが生成される"
else
    fail "ベースラインファイルが生成されていません"
fi

echo "===== unsafe-triage.sh: baseline 比較（変化なし） ====="
set +e
out2="$(run_unsafe_triage_in "${WS1}" 2>&1)"
exit2=$?
set -e
assert_exit_code "変化なしは exit 0" 0 "${exit2}"

echo "===== unsafe-triage.sh: SAFETY コメントなしの unsafe 追加を検知 ====="
cat >> "${WS1}/crates/pseudo-crate/src/lib.rs" <<'EOF'

#[allow(unsafe_code)]
unsafe fn danger() {}
EOF
set +e
out3="$(run_unsafe_triage_in "${WS1}" 2>&1)"
exit3=$?
set -e
assert_exit_code "SAFETY コメントなしの unsafe 追加は exit 1" 1 "${exit3}"
assert_contains "SAFETY コメント欠落エラーを報告する" "${out3}" "SAFETY:"

echo "===== unsafe-triage.sh: SAFETY コメント追加後も baseline 比較で増加検知 ====="
cat > "${WS1}/crates/pseudo-crate/src/lib.rs" <<'EOF'
//! テスト用の擬似クレート（unsafe あり、SAFETY コメント付き）。
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

// SAFETY: テスト用のダミー関数。実際には何もしないため安全。
#[allow(unsafe_code)]
unsafe fn danger() {}
EOF
set +e
out4="$(run_unsafe_triage_in "${WS1}" 2>&1)"
exit4=$?
set -e
assert_exit_code "SAFETY コメントありでも baseline 比較で増加は exit 1" 1 "${exit4}"
assert_contains "増加を検知して file:line を報告する" "${out4}" "pseudo-crate"

echo "===== unsafe-triage.sh: --update-baseline でベースライン更新後は exit 0 ====="
set +e
out5="$(run_unsafe_triage_in "${WS1}" --update-baseline 2>&1)"
exit5=$?
out6="$(run_unsafe_triage_in "${WS1}" 2>&1)"
exit6=$?
set -e
assert_exit_code "--update-baseline 自体は exit 0" 0 "${exit5}"
assert_exit_code "更新後の baseline 比較は exit 0" 0 "${exit6}"

rm -rf "${WS1}"

echo "===== unsafe-triage.sh: unsafe_code 許可指定の書き方と走査対象 ====="
# 引数: 説明 期待件数 相対パス（crates/pseudo-crate/ 起点） 本文。--update-baseline 後の件数を確かめる。
assert_allow_count() {
    local desc="$1" expected="$2" rel="$3" body="$4" ws actual rc
    ws="$(setup_pseudo_workspace)"
    mkdir -p "$(dirname "${ws}/crates/pseudo-crate/${rel}")"
    printf '%s\n' "${body}" > "${ws}/crates/pseudo-crate/${rel}"
    set +e
    run_unsafe_triage_in "${ws}" --update-baseline > /dev/null 2>&1
    rc=$?
    set -e
    if [ "${rc}" -ne 0 ]; then
        fail "${desc}（--update-baseline の終了コードが 0 でない: ${rc}）"
    else
        actual="$(jq '."pseudo-crate".allow_unsafe_code_count' "${ws}/scripts/unsafe-baseline.json")"
        assert_eq "${desc}" "${expected}" "${actual}"
    fi
    rm -rf "${ws}"
}

L=src/lib.rs
assert_allow_count "クレート全体への #![allow(unsafe_code)] を数える" 1 "${L}" '#![allow(unsafe_code)]'
assert_allow_count "#[expect(unsafe_code)] を数える" 1 "${L}" '#[expect(unsafe_code)]'
assert_allow_count "#![expect(unsafe_code)] を数える" 1 "${L}" '#![expect(unsafe_code)]'
assert_allow_count "他 lint との列挙（unsafe_code が末尾）を数える" 1 "${L}" '#[allow(dead_code, unsafe_code)]'
assert_allow_count "他 lint との列挙（unsafe_code が中間・reason 付き）を数える" 1 "${L}" '#[allow(clippy::foo, unsafe_code, reason = "x")]'
assert_allow_count "rustfmt が折った複数行の許可を数える" 1 "${L}" $'#[allow(\n    dead_code,\n    unsafe_code\n)]'
assert_allow_count "空白の揺れ（# [ allow ( unsafe_code ) ]）を数える" 1 "${L}" '# [ allow ( unsafe_code ) ]'
assert_allow_count "cfg_attr 内の許可を数える" 1 "${L}" '#[cfg_attr(test, allow(unsafe_code))]'
assert_allow_count "複数行の cfg_attr 内の許可を数える" 1 "${L}" $'#[cfg_attr(\n    test,\n    allow(\n        unsafe_code,\n    ),\n)]'
assert_allow_count "複数行の属性内の行コメント（括弧入り）があっても数える" 1 "${L}" $'#[allow(\n    clippy::x, // note (x)\n    unsafe_code\n)]'
assert_allow_count "1 行の属性内のブロックコメントがあっても数える" 1 "${L}" '#[allow(unsafe_code /* c */)]'
assert_allow_count "複数行にまたがるブロックコメントがあっても数える" 1 "${L}" $'#[allow(\n    /* a\n    ) b */\n    unsafe_code\n)]'
assert_allow_count "コメントアウトされた許可は数えない" 0 "${L}" $'// #[allow(unsafe_code)]\n/* #[allow(unsafe_code)] */'
assert_allow_count "文字列内の /* の後の許可を見逃さない" 1 "${L}" $'const G: &str = "static/*";\n#[allow(unsafe_code)]'
assert_allow_count "文字列内の // の後の許可を見逃さない（reason に URL 等）" 1 "${L}" '#[allow(dead_code, reason = "see a//b", unsafe_code)]'
assert_allow_count "複数行の文字列内の /* の後の許可を見逃さない" 1 "${L}" $'const G: &str = "a\n/*";\n#[allow(unsafe_code)]'
assert_allow_count "生文字列内の /* の後の許可を見逃さない" 1 "${L}" $'const G: &str = r#"x " /*"#;\n#[allow(unsafe_code)]'
assert_allow_count "生の C 文字列（cr）の末尾の \\ で状態がずれず、後の /* と許可を見逃さない" 1 "${L}" $'const G: &CStr = cr"a\\"; const H: &str = "/*";\n#[allow(unsafe_code)]'
assert_allow_count "生の C 文字列（cr#）内の引用符と /* の後の許可を見逃さない" 1 "${L}" $'const G: &CStr = cr#"x " /*"#;\n#[allow(unsafe_code)]'
assert_allow_count "C 文字列（c）はエスケープした引用符で閉じない" 1 "${L}" $'const G: &CStr = c"a\\" /*";\n#[allow(unsafe_code)]'
assert_allow_count "cr で終わる識別子の直後の引用符は生文字列として扱わない" 1 "${L}" $'m!(abcr"a\\" /*");\n#[allow(unsafe_code)]'
assert_allow_count "文字リテラルの引用符の後の許可を見逃さない" 1 "${L}" $'const Q: char = \'"\';\n#[allow(unsafe_code)]'
assert_allow_count "入れ子のブロックコメントの後の許可を見逃さない" 1 "${L}" $'/* a /* b */ he said "x */\n#[allow(unsafe_code)]'
assert_allow_count "エスケープした引用符の文字リテラルの直後の二重引用符で状態がずれない" 1 "${L}" $'const A: [char; 2] = [\'\\\'\',\'"\'];\n#[allow(unsafe_code)]'
assert_allow_count "非 ASCII の文字リテラルの直後の二重引用符で状態がずれない" 1 "${L}" $'const A: [char; 2] = [\'あ\',\'"\'];\n#[allow(unsafe_code)]'
assert_allow_count "4 バイトの文字リテラルとライフタイムが並んでも数える" 1 "${L}" $'fn f<\'a>(x: &\'a str) -> char { \'😀\' }\nconst C: &str = "\'";\n#[allow(unsafe_code)]'
# 複数行の属性は行数に関わらず `]` が閉じるまで読む（1 行目で開き、unsafe_code が 22 行目、25 行目で閉じる）
ALLOW_LONG="#[allow($(printf '\n    dead_code,%.0s' $(seq 20))"$'\n    unsafe_code,'"$(printf '\n    dead_code,%.0s' $(seq 2))"$'\n)]'
assert_eq "長い許可の本文は 25 行" 25 "$(printf '%s\n' "${ALLOW_LONG}" | wc -l | tr -d ' ')"
assert_eq "長い許可の unsafe_code は 22 行目" 22 "$(printf '%s\n' "${ALLOW_LONG}" | grep -n 'unsafe_code' | cut -d: -f1)"
assert_allow_count "22 行目に unsafe_code があり 25 行目で閉じる許可を数える" 1 "${L}" "${ALLOW_LONG}"
ALLOW_LONG_NONE="#[allow($(printf '\n    dead_code,%.0s' $(seq 40))"$'\n)]\nfn f() {}'
assert_allow_count "unsafe_code を含まない長い属性は数えない" 0 "${L}" "${ALLOW_LONG_NONE}"
assert_allow_count "長い属性の後の許可を数える" 1 "${L}" "${ALLOW_LONG_NONE}"$'\n#[allow(unsafe_code)]'
# ファイル末尾まで閉じない属性: 許可指定を含めば数え、含まなければ判定不能として exit 1
assert_allow_count "末尾まで閉じない属性に unsafe_code があれば数える" 1 "${L}" "#[allow($(printf '\n    dead_code,%.0s' $(seq 30))"$'\n    unsafe_code,'
WS_EOF="$(setup_pseudo_workspace)"
printf '%s\n' "#[allow($(printf '\n    dead_code,%.0s' $(seq 30))" > "${WS_EOF}/crates/pseudo-crate/${L}"
set +e
eof_out="$(run_unsafe_triage_in "${WS_EOF}" --update-baseline 2>&1)"
exit_eof=$?
set -e
assert_exit_code "末尾まで閉じない unsafe_code なしの属性は exit 1（判定不能）" 1 "${exit_eof}"
assert_contains "閉じない属性の開始行を理由として出す" "${eof_out}" "1 行目で始まる属性がファイル末尾まで閉じていません"
rm -rf "${WS_EOF}"
assert_allow_count "閉じ括弧の行で次の複数行の許可が始まっても数える" 1 "${L}" $'#[allow(\n    dead_code)] #[allow(\n    unsafe_code)]'
assert_allow_count "閉じ括弧の行で始まる単行の許可を数える" 1 "${L}" $'#[allow(\n    dead_code)] #[allow(unsafe_code)]'
assert_allow_count "属性の外の関数呼び出し allow(unsafe_code) は数えない" 0 "${L}" $'fn g() { allow(unsafe_code); expect(unsafe_code); foo(allow(unsafe_code)); }'
assert_allow_count "unsafe_code という名前の変数を渡す呼び出しは数えない" 0 "${L}" $'fn g() { let unsafe_code = 1; f(unsafe_code); }'
assert_allow_count "属性の中の cfg_attr(test, allow(unsafe_code)) は数える" 1 "${L}" $'fn g() { foo(allow(unsafe_code)); }\n#[cfg_attr(test, allow(unsafe_code))]'
assert_allow_count "属性の外の呼び出しと同じ行の #![allow(unsafe_code)] は 1 件だけ数える" 1 "${L}" $'#![allow(unsafe_code)] const X: u8 = allow(unsafe_code);'
assert_allow_count "#[expect(unsafe_code)] は呼び出しと並んでも 1 件だけ数える" 1 "${L}" $'#[expect(unsafe_code)]\nfn g() { expect(unsafe_code) }'
assert_allow_count "文字列内の許可指定の字面は数えない" 0 "${L}" 'const S: &str = "#[allow(unsafe_code)]";'
assert_allow_count "forbid / deny / warn / 無関係な allow は数えない" 0 "${L}" $'#![forbid(unsafe_code)]\n#[deny(unsafe_code)]\n#[warn(unsafe_code)]\n#[allow(dead_code)]\n#[allow(not_unsafe_code)]\n#[allow(unsafe_code_x)]'
assert_allow_count "1 ファイルの複数の形は合算される" 3 "${L}" $'#![allow(unsafe_code)]\n#[expect(unsafe_code)]\n#[allow(\n    dead_code,\n    unsafe_code\n)]'
assert_allow_count "examples/ の許可を数える" 1 examples/demo.rs '#[allow(unsafe_code)]'
assert_allow_count "examples/ のサブディレクトリの許可を数える" 1 examples/sub/main.rs '#![allow(unsafe_code)]'
assert_allow_count "benches/ の許可を数える" 1 benches/b.rs '#[allow(unsafe_code)]'
assert_allow_count "build.rs の許可を数える" 1 build.rs '#[allow(unsafe_code)]'

echo "===== unsafe-triage.sh: 許可指定の増加は file:line を報告して exit 1 ====="
WS_A="$(setup_pseudo_workspace)"
mkdir -p "${WS_A}/crates/pseudo-crate/examples"
printf '%s\n' '//! 日本語のコメント' 'pub fn f() {}' > "${WS_A}/crates/pseudo-crate/examples/demo.rs"
run_unsafe_triage_in "${WS_A}" --update-baseline > /dev/null 2>&1
printf '%s\n' '//! 日本語のコメント' '' '#[allow(' '    unsafe_code' ')]' 'pub fn f() {}' > "${WS_A}/crates/pseudo-crate/examples/demo.rs"
set +e
out_a="$(run_unsafe_triage_in "${WS_A}" 2>&1)"
exit_a=$?
set -e
assert_exit_code "examples の許可指定追加は exit 1" 1 "${exit_a}"
assert_contains "許可の開始行を file:line で報告する" "${out_a}" "crates/pseudo-crate/examples/demo.rs:3"
rm -rf "${WS_A}"

echo "===== unsafe-triage.sh: examples の SAFETY 欠落を検知 ====="
WS_B="$(setup_pseudo_workspace)"
mkdir -p "${WS_B}/crates/pseudo-crate/examples"
printf '%s\n' 'fn main() { unsafe {} }' > "${WS_B}/crates/pseudo-crate/examples/demo.rs"
set +e
out_b="$(run_unsafe_triage_in "${WS_B}" 2>&1)"
exit_b=$?
set -e
assert_exit_code "examples の SAFETY なし unsafe は exit 1" 1 "${exit_b}"
assert_contains "SAFETY 欠落としてそのファイルを報告する" "${out_b}" "crates/pseudo-crate/examples/demo.rs"
rm -rf "${WS_B}"

echo "===== unsafe-triage.sh: 依存 crate の unsafe ラチェット ====="
run_dep_case() { # 出力を OUT、終了コードを CODE へ
    set +e
    OUT="$(run_unsafe_triage_in "$@" 2>&1)"
    CODE=$?
    set -e
}
WD="$(setup_pseudo_workspace)"
echo 'pub fn f() {}' > "${WD}/crates/pseudo-crate/src/lib.rs"
put_dep "${WD}" depa 1.0.0 'pub fn a() { unsafe { x() } }'
put_dep "${WD}" depd 1.0.0 'pub fn d() { unsafe { x() } }'
write_meta "${WD}" null depa:1.0.0:null depd:1.0.0:dev
run_dep_case "${WD}" --update-baseline
assert_exit_code "依存ありの --update-baseline は exit 0" 0 "${CODE}"
assert_eq "依存ベースラインは通常辺のみ（dev 辺は数えない）" '{"depa":{"unsafe_count":1}}' "$(jq -c . "${WD}/scripts/unsafe-deps-baseline.json")"
run_dep_case "${WD}"
assert_exit_code "依存に変化なしは exit 0" 0 "${CODE}"

put_dep "${WD}" depa 1.0.0 $'pub fn a() { unsafe { x() } }\nfn b() { unsafe { y() } }'
run_dep_case "${WD}"
assert_exit_code "依存の unsafe 増加は exit 1" 1 "${CODE}"
assert_contains "増加した依存名を報告する" "${OUT}" "depa"
assert_contains "file:line を報告する" "${OUT}" "depa-1.0.0/src/lib.rs:2"

put_dep "${WD}" depa 1.0.0 'pub fn a() { unsafe { x() } }'
put_dep "${WD}" depn 0.1.0 'pub fn n() { unsafe { x() } }'
write_meta "${WD}" null depa:1.0.0:null depn:0.1.0:build
run_dep_case "${WD}"
assert_exit_code "unsafe を持つ新規依存（build 辺）は exit 1" 1 "${CODE}"

put_dep "${WD}" depn 0.1.0 'pub fn n() {}'
run_dep_case "${WD}"
assert_exit_code "unsafe 0 の新規依存は exit 0" 0 "${CODE}"

put_dep "${WD}" depa 2.0.0 'pub fn a() { unsafe { x() } }'
write_meta "${WD}" null depa:1.0.0:null depa:2.0.0:null
run_dep_case "${WD}"
assert_exit_code "同名 2 版は合算され増加として exit 1" 1 "${CODE}"

put_dep "${WD}" depa 1.0.0 'pub fn a() {}'
write_meta "${WD}" null depa:1.0.0:null
run_dep_case "${WD}"
assert_exit_code "依存の減少は exit 0" 0 "${CODE}"
assert_contains "縮小を提案する" "${OUT}" "減少"

write_meta "${WD}" null depa:1.0.0:null depx:9.9.9:null
run_dep_case "${WD}"
assert_exit_code "依存ソース欠落は fail-closed で非 0" 1 "${CODE}"

write_meta "${WD}" '[]' depa:1.0.0:null
run_dep_case "${WD}"
assert_exit_code "公開 member 0 件（publish=false のみ）は非 0" 1 "${CODE}"

echo '{ broken' > "${WD}/meta.json"
run_dep_case "${WD}"
assert_exit_code "不正な metadata は非 0" 1 "${CODE}"

write_meta "${WD}" null depa:1.0.0:null
rm -f "${WD}/scripts/unsafe-deps-baseline.json"
run_dep_case "${WD}"
assert_exit_code "依存ベースライン欠落は exit 2" 2 "${CODE}"

write_meta "${WD}" null depa:1.0.0:null
echo '{ broken' > "${WD}/scripts/unsafe-deps-baseline.json"
run_dep_case "${WD}"
assert_exit_code "依存ベースラインが不正 JSON なら fail-closed で非 0" 1 "${CODE}"

echo '{"depa":{"unsafe_count":"0"}}' > "${WD}/scripts/unsafe-deps-baseline.json"
run_dep_case "${WD}"
assert_exit_code "依存ベースラインの unsafe_count が文字列なら fail-closed で非 0" 1 "${CODE}"
echo '{"depa":{"unsafe_count":null}}' > "${WD}/scripts/unsafe-deps-baseline.json"
run_dep_case "${WD}"
assert_exit_code "依存ベースラインの unsafe_count が null なら fail-closed で非 0" 1 "${CODE}"

# 読めないソースディレクトリは「該当なし」でなく走査失敗として非 0（root 実行時は検証不能のため除外）
if [ "$(id -u)" -ne 0 ]; then
    echo '{}' > "${WD}/scripts/unsafe-deps-baseline.json"
    chmod 000 "${WD}/deps/depa-1.0.0/src"
    run_dep_case "${WD}"
    chmod 755 "${WD}/deps/depa-1.0.0/src"
    assert_exit_code "依存ソースが読めない場合は fail-closed で非 0" 1 "${CODE}"
fi
rm -rf "${WD}"

# ==================================================
# dep-audit-refs.sh の対象発見・ignore 導出。cargo-deny / cargo-audit を使わない
# オフラインモード（--list-targets / --print-advisory-ignores）を検証する。
# ==================================================
REFS_TMP="$(mktemp -d)"
mk_pkg() { # <dir> <name>
    mkdir -p "$1/src"
    printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\npublish = false\n' "$2" > "$1/Cargo.toml"
    echo 'fn main() {}' > "$1/src/main.rs"
}
mk_ws() { # <dir> <members...>
    local d="$1"; shift
    mkdir -p "$d"
    local m="" x
    for x in "$@"; do m="${m}\"${x}\", "; mk_pkg "$d/$x" "$x"; done
    printf '[workspace]\nresolver = "2"\nmembers = [%s]\n' "${m%, }" > "$d/Cargo.toml"
    : > "$d/deny.toml"
    : > "$d/Cargo.lock"
}
refs_list() { # <refs-root>; sets CODE, OUT
    set +e
    OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --refs-root "$1" --list-targets 2>&1)"
    CODE=$?
    set -e
}

echo "===== dep-audit-refs.sh: 対象発見 ====="
R1="${REFS_TMP}/r1"; mk_ws "${R1}" a b
refs_list "${R1}"
assert_exit_code "正常な workspace は発見できる" 0 "${CODE}"
assert_contains "root が 1 行出る" "${OUT}" "/r1"

R2="${REFS_TMP}/r2"; mk_ws "${R2}" a; mk_pkg "${R2}/orphan" orphan
refs_list "${R2}"
assert_exit_code "members 未登録の ref は失敗" 1 "${CODE}"

R3="${REFS_TMP}/r3"; mk_ws "${R3}" a; mk_ws "${R3}/nested" n
refs_list "${R3}"
assert_exit_code "入れ子の独立 workspace も対象に入る" 0 "${CODE}"
assert_contains "入れ子の root が出る" "${OUT}" "/r3/nested"

rm "${R3}/nested/deny.toml"
refs_list "${R3}"
assert_exit_code "専用の deny.toml が無い workspace も対象に入る" 0 "${CODE}"

rm "${R3}/nested/Cargo.lock"
refs_list "${R3}"
assert_exit_code "一部の workspace の Cargo.lock 欠落は失敗" 1 "${CODE}"
assert_contains "不備の無い workspace は対象に残る" "$(grep -v '違反' <<< "${OUT}")" "/r3"

R5="${REFS_TMP}/r5"; mk_ws "${R5}" a; rm "${R5}/Cargo.lock"
refs_list "${R5}"
assert_exit_code "Cargo.lock 欠落は失敗" 1 "${CODE}"

R6="${REFS_TMP}/r6"; mk_ws "${R6}" a; mk_pkg "${R6}/target/x" x
refs_list "${R6}"
assert_exit_code "target/ 配下の Cargo.toml は無視される" 0 "${CODE}"

R7="${REFS_TMP}/r7"; mkdir -p "${R7}"
refs_list "${R7}"
assert_exit_code "発見 0 件は失敗（空振り PASS 防止）" 1 "${CODE}"

R8="${REFS_TMP}/r8"; mk_ws "${R8}" a; mkdir -p "${R8}/stray"; : > "${R8}/stray/Cargo.lock"
refs_list "${R8}"
assert_exit_code "root 以外の Cargo.lock は失敗" 1 "${CODE}"

echo "===== dep-audit-refs.sh: ignore の導出 ====="
ign() { # <toml 本文>; sets CODE, OUT
    printf '%s\n' "$1" > "${REFS_TMP}/d.toml"
    set +e
    OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --print-advisory-ignores "${REFS_TMP}/d.toml" 2>&1)"
    CODE=$?
    set -e
}
ign '[advisories]
ignore = [{ id = "RUSTSEC-2026-0258", reason = "上流固定" }]'
assert_exit_code "reason 付きは受理" 0 "${CODE}"
assert_eq "ID が出る" "RUSTSEC-2026-0258" "${OUT}"
ign '[advisories]
ignore = [{ id = "RUSTSEC-2026-0258" }]'
assert_exit_code "reason 欠落は失敗" 1 "${CODE}"
ign '[advisories]
ignore = [{ id = "RUSTSEC-2026-0258", reason = "  " }]'
assert_exit_code "空の reason は失敗" 1 "${CODE}"
ign '[advisories]
ignore = ["RUSTSEC-2026-0258"]'
assert_exit_code "文字列だけの要素は失敗" 1 "${CODE}"
ign '[advisories]
ignore = [{ id = "bad id; rm", reason = "x" }]'
assert_exit_code "ID 形式違反は失敗" 1 "${CODE}"
ign '[advisories
ignore = ['
assert_exit_code "TOML 構文エラーは失敗" 1 "${CODE}"
ign '[advisories]
ignore = []'
assert_exit_code "空の ignore は成功" 0 "${CODE}"
assert_eq "空の ignore は出力なし" "" "${OUT}"
ign '[graph]
all-features = true'
assert_exit_code "[advisories] なしは成功" 0 "${CODE}"

echo "===== dep-audit-refs.sh: cargo audit 出力の検証（fail-closed） ====="
aj() { # <本文>; sets CODE
    printf '%s' "$1" > "${REFS_TMP}/a.json"
    set +e
    bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --check-audit-json "${REFS_TMP}/a.json" >/dev/null 2>&1
    CODE=$?
    set -e
}
aj ''
assert_exit_code "空の出力は失敗" 1 "${CODE}"
aj '{}'
assert_exit_code ".vulnerabilities 欠落は失敗" 1 "${CODE}"
aj 'not json'
assert_exit_code "JSON でない出力は失敗" 1 "${CODE}"
aj '{"vulnerabilities":{"found":false,"count":0,"list":[]}}'
assert_exit_code "有効な結果は成功" 0 "${CODE}"

set +e
OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --list-targets 2>&1)"; CODE=$?
set -e
assert_exit_code "実リポジトリの独立 workspace を発見できる" 0 "${CODE}"
assert_contains "実 root に benches/refs がある" "${OUT}" "/benches/refs"
assert_contains "実 root に crates/http/fuzz がある" "${OUT}" "/crates/http/fuzz"
for ws in microbench linger-probe reject spikes/handoff-check spikes/per-core spikes/probe-null spikes/skew-client; do
    assert_contains "実 root に benches/${ws} がある" "${OUT}" "/benches/${ws}"
done
for ws in crates/plugin-jwt/fuzz crates/plugin-webrtc/tests-e2e examples/with-cors examples/with-graphql \
    examples/with-interceptor examples/with-websocket templates/app tools/doc-examples; do
    assert_contains "lock をコミットしていない ${ws} も対象に入る" "${OUT}" "/${ws}"
done
# 専用の deny.toml はルートの設定を丸ごと置き換えるため、持てる workspace と取得元の制限を固定する
DEDICATED="$(cd "${SCRIPTS_DIR}/.." && git ls-files --cached --others --exclude-standard -- '*/deny.toml' ':(exclude).agents/' | LC_ALL=C sort -u)"
assert_eq "専用の deny.toml を持つ workspace は既知の 5 件だけ" "benches/refs/deny.toml
benches/spikes/probe-null/deny.toml
crates/http/fuzz/deny.toml
crates/plugin-jwt/fuzz/deny.toml
templates/app/deny.toml" "${DEDICATED}"
while IFS= read -r f; do
    for key in unknown-registry unknown-git; do
        if grep -qx "${key} = \"deny\"" "${SCRIPTS_DIR}/../${f}"; then pass "${f} の ${key} は deny"; else fail "${f} の ${key} は deny"; fi
    done
done <<< "${DEDICATED}"
OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --print-advisory-ignores "${SCRIPTS_DIR}/../benches/spikes/probe-null/deny.toml")"
banned() { grep -oE '^ +\{ crate = "[^"]+" \}' "$1" | grep -oE '"[^"]+"' | tr -d '"' | LC_ALL=C sort; }
assert_eq "probe-null の禁止 crate はルートの一覧から io-uring と monoio だけを除いたもの" \
    "$(banned "${SCRIPTS_DIR}/../deny.toml" | grep -vxE 'io-uring|monoio')" \
    "$(banned "${SCRIPTS_DIR}/../benches/spikes/probe-null/deny.toml")"
assert_contains "ルートの禁止 crate を読めている" "$(banned "${SCRIPTS_DIR}/../deny.toml")" "monoio"
assert_eq "probe-null の ignore は受容済みの 2 件だけ" "RUSTSEC-2025-0057
RUSTSEC-2026-0441" "${OUT}"
OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --print-advisory-ignores "${SCRIPTS_DIR}/../benches/refs/deny.toml")"
assert_contains "実 deny.toml の ignore を導出できる" "${OUT}" "RUSTSEC-2026-0258"
set +e
bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --print-advisory-ignores "${SCRIPTS_DIR}/../crates/http/fuzz/deny.toml" >/dev/null 2>&1; CODE=$?
set -e
assert_exit_code "fuzz の実 deny.toml は ignore の規約を満たす" 0 "${CODE}"
set +e
OUT="$(bash "${SCRIPTS_DIR}/dep-audit-refs.sh" --print-advisory-ignores "${SCRIPTS_DIR}/../crates/plugin-jwt/fuzz/deny.toml" 2>&1)"; CODE=$?
set -e
assert_exit_code "jwt-fuzz の実 deny.toml は ignore の規約を満たす" 0 "${CODE}"
assert_eq "jwt-fuzz の ignore は 0 件" "" "${OUT}"
# [licenses] 以降（licenses・bans・sources）の設定行。コメントと空行は比べない
policy() { awk '/^\[licenses\]/ { on = 1 } on && !/^[[:space:]]*(#|$)/' "$1"; }
assert_contains "ルートの許可ライセンスを読めている" "$(policy "${SCRIPTS_DIR}/../deny.toml")" '"MIT",'
assert_eq "jwt-fuzz の設定がルートと違うのは NCSA の許可だけ" \
    "$(policy "${SCRIPTS_DIR}/../deny.toml")" \
    "$(policy "${SCRIPTS_DIR}/../crates/plugin-jwt/fuzz/deny.toml" | grep -vxF '    "NCSA",')"
rm -rf "${REFS_TMP}"

# ==================================================
# 監査モードの通し実行。cargo-audit / cargo-deny とネットワークを使わないよう、`cargo` 自体を
# 偽物にする（本物の cargo は CARGO_HOME/bin のサブコマンドも探すため、cargo-audit だけでは足りない）。
# ==================================================
AUDIT_TMP="$(cd "$(mktemp -d)" && pwd -P)"
AUDIT_REPO="${AUDIT_TMP}/repo"
AUDIT_BIN="${AUDIT_TMP}/bin"
AUDIT_LOG="${AUDIT_TMP}/calls.log"
REAL_CARGO="$(command -v cargo)"
FUZZ_LOCK="${AUDIT_REPO}/crates/http/fuzz/Cargo.lock"
REFS_LOCK="${AUDIT_REPO}/benches/refs/Cargo.lock"
AUDIT_CARGO_HOME="${AUDIT_TMP}/cargo-home" # 実行者の ~/.cargo/audit.toml に結果を左右されないため
mkdir -p "${AUDIT_BIN}" "${AUDIT_CARGO_HOME}"
cat > "${AUDIT_BIN}/cargo" <<'FAKE'
#!/usr/bin/env bash
# audit は対象の lock（--file、無ければ作業ディレクトリ）が FAKE_VULN_LOCK（glob）に一致するときだけ脆弱性ありの結果を返す。
# 本物と同じ場所に audit.toml があるか、--ignore に脆弱性の ID があれば、指摘を返さない
# metadata --locked は引数が FAKE_METADATA_FAIL（glob）に一致するときだけ失敗する
if [ "${1:-} ${2:-}" = "metadata --locked" ] && [ -n "${FAKE_METADATA_FAIL:-}" ] && [[ "$*" == ${FAKE_METADATA_FAIL} ]]; then
    exit 101
fi
case "${1:-}" in
    audit)
        printf '%s\n' "$*" >> "${FAKE_LOG}"
        if [ -n "${FAKE_AUDIT_BROKEN:-}" ]; then echo "error: advisory DB" >&2; exit 1; fi
        file="${PWD}/Cargo.lock"
        ignored=""
        while [ $# -gt 0 ]; do
            [ "$1" = "--file" ] && file="${2:-}"
            [ "$1" = "--ignore" ] && ignored="${ignored} ${2:-}"
            shift
        done
        if [[ "${ignored}" != *RUSTSEC-2099-0001* ]] && [ -n "${FAKE_VULN_LOCK:-}" ] && [[ "${file}" == ${FAKE_VULN_LOCK} ]] && [ ! -e .cargo/audit.toml ] && [ ! -e "${CARGO_HOME}/audit.toml" ]; then
            cat "${FAKE_FIXTURES}/audit-patched.json"
            exit 1
        fi
        cat "${FAKE_FIXTURES}/audit-clean.json"
        ;;
    deny) printf '%s\n' "$*" >> "${FAKE_LOG}" ;;
    *) exec "${FAKE_REAL_CARGO}" "$@" ;;
esac
FAKE
printf '#!/bin/sh\nexit 0\n' > "${AUDIT_BIN}/cargo-audit"
cp "${AUDIT_BIN}/cargo-audit" "${AUDIT_BIN}/cargo-deny"
chmod +x "${AUDIT_BIN}"/*

mk_audit_repo() { # 依存なしのルート・benches/refs・crates/http/fuzz を持つ一時リポジトリを作り直す
    local d
    rm -rf "${AUDIT_REPO}"
    : > "${AUDIT_LOG}"
    mkdir -p "${AUDIT_REPO}/scripts/lib"
    cp "${SCRIPTS_DIR}/dep-audit.sh" "${SCRIPTS_DIR}/dep-audit-refs.sh" "${SCRIPTS_DIR}/audit-triage.sh" "${AUDIT_REPO}/scripts/"
    cp "${SCRIPTS_DIR}/lib/cargo-audit.sh" "${AUDIT_REPO}/scripts/lib/"
    mk_pkg "${AUDIT_REPO}" root-pkg
    printf '[workspace]\nexclude = ["benches/refs", "crates/http/fuzz"]\n' >> "${AUDIT_REPO}/Cargo.toml"
    mk_pkg "${AUDIT_REPO}/benches/refs" refs-pkg
    printf '[workspace]\n' >> "${AUDIT_REPO}/benches/refs/Cargo.toml"
    mk_pkg "${AUDIT_REPO}/crates/http/fuzz" fuzz-pkg
    printf '[workspace]\n' >> "${AUDIT_REPO}/crates/http/fuzz/Cargo.toml"
    for d in "${AUDIT_REPO}" "${AUDIT_REPO}/benches/refs" "${AUDIT_REPO}/crates/http/fuzz"; do
        printf '[advisories]\nignore = []\n' > "${d}/deny.toml"
        "${REAL_CARGO}" generate-lockfile --offline --manifest-path "${d}/Cargo.toml" >/dev/null 2>&1
    done
    git init -q "${AUDIT_REPO}"
}
add_audit_ws() { # <リポジトリ内のパス>; deny.toml を持たない独立 workspace を足す
    mk_pkg "${AUDIT_REPO}/$1" extra-pkg
    printf '[workspace]\n' >> "${AUDIT_REPO}/$1/Cargo.toml"
    "${REAL_CARGO}" generate-lockfile --offline --manifest-path "${AUDIT_REPO}/$1/Cargo.toml" >/dev/null 2>&1
}
add_lockless_ws() { # <リポジトリ内のパス> [package 名]; lock を無視ファイルにして作らない独立 workspace を足す
    mk_pkg "${AUDIT_REPO}/$1" "${2:-extra-pkg}"
    printf '[workspace]\n' >> "${AUDIT_REPO}/$1/Cargo.toml"
    printf '/%s/Cargo.lock\n' "$1" >> "${AUDIT_REPO}/.gitignore"
}
tree_state() { # 作業ツリーの全ファイル（無視ファイルを含む）の中身とパス
    (cd "${AUDIT_REPO}" && find . -path ./.git -prune -o -type f -exec cksum {} + | LC_ALL=C sort)
}
run_audit() { # <脆弱とする lock の glob（空なら無し）> <スクリプト名> [引数...]; sets CODE, OUT
    local vuln="$1" script="$2"; shift 2
    set +e
    OUT="$(PATH="${AUDIT_BIN}:${PATH}" CARGO_HOME="${AUDIT_CARGO_HOME}" FAKE_LOG="${AUDIT_LOG}" FAKE_FIXTURES="${FIXTURES_DIR}" \
        FAKE_REAL_CARGO="${REAL_CARGO}" FAKE_VULN_LOCK="${vuln}" \
        bash "${AUDIT_REPO}/scripts/${script}" "$@" 2>&1)"
    CODE=$?
    set -e
}

echo "===== dep-audit.sh: 独立 workspace（benches/refs・crates/http/fuzz）の監査 ====="
mk_audit_repo
before="$(cksum < "${FUZZ_LOCK}")"
run_audit "" dep-audit.sh
assert_exit_code "全部クリーンなら成功" 0 "${CODE}"
assert_contains "fuzz の lock を cargo audit にかける" "$(cat "${AUDIT_LOG}")" "--file ${FUZZ_LOCK}"
assert_contains "benches/refs の lock を cargo audit にかける" "$(cat "${AUDIT_LOG}")" "--file ${REFS_LOCK}"
assert_contains "fuzz の deny.toml で cargo deny を実行する" "$(cat "${AUDIT_LOG}")" "-c ${AUDIT_REPO}/crates/http/fuzz/deny.toml"
assert_eq "監査は fuzz の lock を書き換えない" "${before}" "$(cksum < "${FUZZ_LOCK}")"

run_audit "${FUZZ_LOCK}" dep-audit.sh
assert_exit_code "fuzz の lock だけ脆弱でも失敗" 1 "${CODE}"
assert_contains "fuzz の advisory ID が出る" "${OUT}" "RUSTSEC-2099-0001"

rm "${FUZZ_LOCK}"
run_audit "" dep-audit.sh
assert_exit_code "fuzz の lock 欠落は失敗" 1 "${CODE}"
assert_contains "欠落した workspace を示す" "${OUT}" "crates/http/fuzz に Cargo.lock がありません"
if [ -e "${FUZZ_LOCK}" ]; then fail "欠落した lock を作り直さない"; else pass "欠落した lock を作り直さない"; fi

mk_audit_repo
echo 'broken = [' > "${FUZZ_LOCK}"
run_audit "" dep-audit.sh
assert_exit_code "壊れた fuzz の lock は失敗" 1 "${CODE}"
assert_contains "壊れた lock の workspace を示す" "${OUT}" "エラー: [crates/http/fuzz]"
assert_eq "壊れた lock を書き換えない" "broken = [" "$(cat "${FUZZ_LOCK}")"

if [ "$(id -u)" -eq 0 ]; then
    echo "SKIP: 読めない lock の検査（root では権限が効かない）"
else
    mk_audit_repo
    chmod 000 "${FUZZ_LOCK}"
    run_audit "" dep-audit.sh
    chmod 644 "${FUZZ_LOCK}"
    assert_exit_code "読めない fuzz の lock は失敗" 1 "${CODE}"
    assert_contains "読めない lock の workspace を示す" "${OUT}" "エラー: [crates/http/fuzz]"
fi

mk_audit_repo
rm -r "${AUDIT_REPO}/crates/http/fuzz"
run_audit "" dep-audit.sh
assert_exit_code "fuzz のディレクトリが無ければ失敗" 1 "${CODE}"
assert_contains "見つからない対象を示す" "${OUT}" "crates/http/fuzz がありません"

echo "===== dep-audit-refs.sh: 監査されない Cargo.lock の検出 ====="
mk_audit_repo
add_audit_ws benches/spikes/extra
run_audit "" dep-audit.sh
assert_exit_code "benches に足した workspace は登録なしで監査される" 0 "${CODE}"
assert_contains "足した lock を cargo audit にかける" "$(cat "${AUDIT_LOG}")" "--file ${AUDIT_REPO}/benches/spikes/extra/Cargo.lock"
assert_contains "専用の deny.toml が無ければルートの設定を使う" "$(cat "${AUDIT_LOG}")" "-c ${AUDIT_REPO}/deny.toml --metadata-path"
run_audit "${AUDIT_REPO}/benches/spikes/extra/Cargo.lock" dep-audit.sh
assert_exit_code "足した workspace だけ脆弱でも失敗" 1 "${CODE}"

mk_audit_repo
add_audit_ws tools/extra
run_audit "" dep-audit.sh
assert_exit_code "監査対象の外に lock があれば失敗" 1 "${CODE}"
assert_contains "監査されない lock のパスを示す" "${OUT}" "違反: tools/extra/Cargo.lock"
git -C "${AUDIT_REPO}" add tools/extra/Cargo.lock
run_audit "" dep-audit.sh
assert_exit_code "追跡中の lock でも失敗" 1 "${CODE}"

mk_audit_repo
add_audit_ws benches/.hidden
run_audit "" dep-audit.sh
assert_exit_code "発見が見ない隠しディレクトリの lock も失敗" 1 "${CODE}"
assert_contains "隠しディレクトリの lock のパスを示す" "${OUT}" "違反: benches/.hidden/Cargo.lock"

mk_audit_repo
NL_DIR="${AUDIT_REPO}/crates/http/fuzz"$'\n'"x"
mkdir -p "${NL_DIR}"
: > "${NL_DIR}/Cargo.lock"
run_audit "" dep-audit.sh
assert_exit_code "改行を含むパスの lock は失敗" 1 "${CODE}"
assert_contains "改行を含むパスを示す" "${OUT}" "違反: 改行を含むパス"

echo "===== dep-audit-refs.sh: Cargo.lock をコミットしていない独立 workspace ====="
mk_audit_repo
add_lockless_ws examples/extra
add_audit_ws .agents/skills/sample
before="$(tree_state)"
run_audit "" dep-audit.sh
assert_exit_code "lock の無い workspace は登録なしで監査される" 0 "${CODE}"
LOCKLESS_CALL="$(grep -E -- '--file .*/examples/extra/Cargo\.lock' "${AUDIT_LOG}" || true)"
assert_contains "生成した lock を cargo audit にかける" "${LOCKLESS_CALL}" "/examples/extra/Cargo.lock"
case "${LOCKLESS_CALL}" in
    *"--file ${AUDIT_REPO}/"*) fail "lock は作業ツリーの外に生成する" ;;
    *) pass "lock は作業ツリーの外に生成する" ;;
esac
assert_eq "専用の deny.toml が無い lockless はルートの設定で cargo deny を実行する" "1" \
    "$(grep -cF -- "-c ${AUDIT_REPO}/deny.toml --metadata-path" "${AUDIT_LOG}")"
assert_eq "成功時に作業ツリーを変えない" "${before}" "$(tree_state)"
case "$(cat "${AUDIT_LOG}")" in
    *.agents/*) fail "配布スキルのサンプルは監査しない" ;;
    *) pass "配布スキルのサンプルは監査しない" ;;
esac

run_audit "*/examples/extra/Cargo.lock" dep-audit.sh
assert_exit_code "lock の無い workspace だけ脆弱でも失敗" 1 "${CODE}"
assert_contains "lock の無い workspace の advisory ID が出る" "${OUT}" "RUSTSEC-2099-0001"
assert_eq "脆弱性ありのときも作業ツリーを変えない" "${before}" "$(tree_state)"

: > "${AUDIT_LOG}"
run_audit "" dep-audit-refs.sh --refs-root benches/refs
assert_exit_code "--refs-root で 1 件に絞れる" 0 "${CODE}"
case "$(cat "${AUDIT_LOG}")" in
    *examples/extra*) fail "--refs-root 指定時は lock の無い workspace を監査しない" ;;
    *) pass "--refs-root 指定時は lock の無い workspace を監査しない" ;;
esac

mk_audit_repo
add_lockless_ws examples/extra
printf '[advisories]\nignore = [{ id = "RUSTSEC-2099-0001", reason = "test" }]\n' > "${AUDIT_REPO}/examples/extra/deny.toml"
run_audit "" dep-audit.sh
assert_exit_code "専用の deny.toml を持つ lockless も監査される" 0 "${CODE}"
assert_contains "lockless の専用の deny.toml は作業ツリー側を使う" "$(cat "${AUDIT_LOG}")" \
    "-c ${AUDIT_REPO}/examples/extra/deny.toml --metadata-path"
LOCKLESS_CALL="$(grep -E -- '--file .*/examples/extra/Cargo\.lock' "${AUDIT_LOG}" || true)"
assert_contains "lockless の専用の ignore を cargo audit に渡す" "${LOCKLESS_CALL}" "--ignore RUSTSEC-2099-0001"
case "${LOCKLESS_CALL}" in
    "" | *"--file ${AUDIT_REPO}/"*) fail "専用の deny.toml を持つ lockless の lock も作業ツリーの外に生成する" ;;
    *) pass "専用の deny.toml を持つ lockless の lock も作業ツリーの外に生成する" ;;
esac

mk_audit_repo
add_lockless_ws examples/extra
FAKE_METADATA_FAIL="*/examples/extra/Cargo.toml" run_audit "" dep-audit.sh
assert_exit_code "生成した lock で解決できなければ失敗" 1 "${CODE}"
assert_contains "生成した lock で解決できない workspace を示す" "${OUT}" "エラー: [examples/extra] 生成した Cargo.lock"
case "${OUT}" in
    *更新してコミットしてください*) fail "lockless に lock のコミットを案内しない" ;;
    *) pass "lockless に lock のコミットを案内しない" ;;
esac

mk_audit_repo
add_lockless_ws libs/dep dep-pkg
echo '' > "${AUDIT_REPO}/libs/dep/src/lib.rs"
add_lockless_ws examples/extra
printf '[dependencies]\ndep-pkg = { path = "../../libs/dep" }\n' >> "${AUDIT_REPO}/examples/extra/Cargo.toml"
run_audit "" dep-audit.sh
assert_exit_code "相対 path 依存を持つ workspace も解決できる" 0 "${CODE}"

echo 'broken = [' > "${AUDIT_REPO}/examples/extra/Cargo.lock"
before="$(tree_state)"
run_audit "" dep-audit.sh
assert_exit_code "手元の無視ファイルの lock は監査に使わない" 0 "${CODE}"
assert_eq "手元の無視ファイルの lock を変えない" "${before}" "$(tree_state)"

mk_audit_repo
add_lockless_ws examples/extra
git -C "${AUDIT_REPO}" add -f examples/extra
"${REAL_CARGO}" generate-lockfile --offline --manifest-path "${AUDIT_REPO}/examples/extra/Cargo.toml" >/dev/null 2>&1
git -C "${AUDIT_REPO}" add -f examples/extra/Cargo.lock
rm "${AUDIT_REPO}/examples/extra/Cargo.lock"
run_audit "*/examples/extra/Cargo.lock" dep-audit.sh
assert_exit_code "追跡中の lock を消した workspace も監査から漏れない" 1 "${CODE}"

mk_audit_repo
add_lockless_ws examples/extra
mkdir -p "${AUDIT_REPO}/examples/broken"
echo 'broken = [' > "${AUDIT_REPO}/examples/broken/Cargo.toml"
run_audit "" dep-audit.sh
assert_exit_code "監査対象の外に解決できない Cargo.toml があれば失敗" 1 "${CODE}"
assert_contains "解決できない Cargo.toml のパスを示す" "${OUT}" "違反: examples/broken/Cargo.toml"

mk_audit_repo
add_lockless_ws benches/.hidden
run_audit "" dep-audit.sh
assert_exit_code "AUDIT_ROOTS の隠しディレクトリの lock 欠落は失敗" 1 "${CODE}"
assert_contains "lock が要る workspace を示す" "${OUT}" "違反: benches/.hidden"

mk_audit_repo
add_lockless_ws benches/extra
run_audit "" dep-audit.sh
assert_exit_code "AUDIT_ROOTS の lock 欠落は失敗" 1 "${CODE}"
assert_eq "同じ lock の欠落を 1 回だけ報告する" "違反: ${AUDIT_REPO}/benches/extra に Cargo.lock がありません" \
    "$(grep -F -- "benches/extra" <<< "${OUT}")"

mk_audit_repo
NL_DIR="${AUDIT_REPO}/examples/a"$'\n'"b"
mk_pkg "${NL_DIR}" nl-pkg
run_audit "" dep-audit.sh
assert_exit_code "改行を含むパスの Cargo.toml は失敗" 1 "${CODE}"
assert_contains "改行を含むパスの Cargo.toml を示す" "${OUT}" "違反: 改行を含むパスの Cargo.toml"

mk_audit_repo
rm -rf "${AUDIT_REPO:?}/.git"
run_audit "" dep-audit.sh
assert_exit_code "git で lock を列挙できなければ失敗" 1 "${CODE}"

echo "===== dep-audit-refs.sh: 起票用レポート ====="
REPORT="${AUDIT_TMP}/report.md"
IDS="${AUDIT_TMP}/ids.txt"
run_report() { # <脆弱とする lock>
    rm -f "${REPORT}" "${IDS}"
    run_audit "$1" dep-audit-refs.sh --report-output "${REPORT}" --vuln-ids-output "${IDS}"
    REPORT_TEXT="$(cat "${REPORT}" 2>/dev/null || true)"
    IDS_TEXT="$(cat "${IDS}" 2>/dev/null || true)"
}
mk_audit_repo
run_report "${FUZZ_LOCK}"
assert_exit_code "fuzz だけ脆弱なら失敗" 1 "${CODE}"
assert_contains "レポートに fuzz の見出しがある" "${REPORT_TEXT}" "## crates/http/fuzz"
assert_contains "レポートに更新先の manifest がある" "${REPORT_TEXT}" "--manifest-path crates/http/fuzz/Cargo.toml"
assert_contains "レポートに ignore の正本（fuzz の deny.toml）がある" "${REPORT_TEXT}" "\`crates/http/fuzz/deny.toml\`"
assert_contains "レポートに fuzz の更新手順の参照がある" "${REPORT_TEXT}" "docs/design/fuzzing.md"
assert_contains "レポートに fuzz の advisory ID がある" "${REPORT_TEXT}" "RUSTSEC-2099-0001"
assert_eq "ID ファイルに fuzz の advisory ID がある" "RUSTSEC-2099-0001" "${IDS_TEXT}"

rm "${FUZZ_LOCK}"
run_report "${REFS_LOCK}"
assert_exit_code "fuzz の lock 欠落 + benches/refs 脆弱は失敗" 1 "${CODE}"
assert_contains "fuzz の不備でも benches/refs の見出しが残る" "${REPORT_TEXT}" "## benches/refs"
assert_contains "レポートに ignore の正本（benches/refs の deny.toml）がある" "${REPORT_TEXT}" "\`benches/refs/deny.toml\`"
case "${REPORT_TEXT}" in
    *docs/design/fuzzing.md*) fail "benches/refs のレポートに fuzz の手順を載せない" ;;
    *) pass "benches/refs のレポートに fuzz の手順を載せない" ;;
esac
assert_eq "fuzz の不備でも benches/refs の ID が残る" "RUSTSEC-2099-0001" "${IDS_TEXT}"

mk_audit_repo
rm "${REFS_LOCK}"
run_report "${FUZZ_LOCK}"
assert_exit_code "benches/refs の lock 欠落 + fuzz 脆弱は失敗" 1 "${CODE}"
assert_contains "benches/refs の不備でも fuzz の見出しが残る" "${REPORT_TEXT}" "## crates/http/fuzz"
assert_eq "benches/refs の不備でも fuzz の ID が残る" "RUSTSEC-2099-0001" "${IDS_TEXT}"

mk_audit_repo
add_audit_ws benches/extra
printf '[advisories]\nignore = [{ id = "RUSTSEC-2099-0001", reason = "test" }]\n' > "${AUDIT_REPO}/deny.toml"
run_report "${AUDIT_REPO}/benches/extra/Cargo.lock"
assert_exit_code "専用の設定が無い workspace の脆弱性は失敗" 1 "${CODE}"
case "$(grep -F -- "--file ${AUDIT_REPO}/benches/extra/Cargo.lock" "${AUDIT_LOG}")" in
    "") fail "ルートの ignore を cargo audit に渡さない（呼び出しが無い）" ;;
    *--ignore*) fail "ルートの ignore を cargo audit に渡さない" ;;
    *) pass "ルートの ignore を cargo audit に渡さない" ;;
esac
assert_contains "専用の設定が無いときは、ルートの設定で監査したと書く" "${REPORT_TEXT}" "ルートの \`deny.toml\` で監査した"
case "${REPORT_TEXT}" in
    *コミットしておらず*) fail "lock のある workspace に、コミットしていない旨を書かない" ;;
    *) pass "lock のある workspace に、コミットしていない旨を書かない" ;;
esac

mk_audit_repo
add_lockless_ws examples/extra
add_lockless_ws examples/unresolvable other-pkg
# 版の要求が合わない path 依存は、発見（--no-deps）は通り、lock の生成だけが失敗する
printf '[dependencies]\nextra-pkg = { path = "../extra", version = "9" }\n' >> "${AUDIT_REPO}/examples/unresolvable/Cargo.toml"
before="$(tree_state)"
run_report "*/examples/extra/Cargo.lock"
assert_exit_code "lock を生成できない workspace があれば失敗" 1 "${CODE}"
assert_contains "lock を生成できない workspace を示す" "${OUT}" "エラー: [examples/unresolvable]"
assert_eq "lock を生成できないときも作業ツリーを変えない" "${before}" "$(tree_state)"
assert_contains "ほかの workspace の見出しが残る" "${REPORT_TEXT}" "## examples/extra"
assert_contains "レポートに lock をコミットしていない旨がある" "${REPORT_TEXT}" "コミットしておらず"
assert_eq "ほかの workspace の ID が残る" "RUSTSEC-2099-0001" "${IDS_TEXT}"
run_report ""
assert_exit_code "脆弱性が無くても、lock を生成できなければ失敗" 1 "${CODE}"

echo "===== cargo audit の設定ファイル（audit.toml）の拒否 ====="
ROOT_LOCK="${AUDIT_REPO}/Cargo.lock"
assert_audit_not_called() { # <説明>
    if grep -q '^audit' "${AUDIT_LOG}"; then fail "$1"; else pass "$1"; fi
}
mk_ignoring_repo() { # 指摘を無視する .cargo/audit.toml を持つ一時リポジトリを作り直す
    mk_audit_repo
    mkdir "${AUDIT_REPO}/.cargo"
    printf '[advisories]\nignore = ["RUSTSEC-2099-0001"]\n' > "${AUDIT_REPO}/.cargo/audit.toml"
}
mk_audit_repo
run_audit "${ROOT_LOCK}" dep-audit.sh
assert_exit_code "設定なし（対照）: ルートの lock が脆弱なら失敗" 1 "${CODE}"
assert_contains "設定なし（対照）: ルートの advisory ID が出る" "${OUT}" "RUSTSEC-2099-0001"

mk_ignoring_repo
run_audit "${ROOT_LOCK}" dep-audit.sh
assert_exit_code ".cargo/audit.toml があれば dep-audit.sh は失敗" 1 "${CODE}"
assert_contains "原因の設定ファイルを示す" "${OUT}" ".cargo/audit.toml"
assert_contains "例外の書き場所を示す" "${OUT}" "deny.toml に書いてください"
assert_audit_not_called "dep-audit.sh は cargo audit を呼ばずに失敗する"

mk_ignoring_repo
run_audit "${ROOT_LOCK}" audit-triage.sh
assert_exit_code ".cargo/audit.toml があれば audit-triage.sh は前提エラー" 2 "${CODE}"
assert_audit_not_called "audit-triage.sh は cargo audit を呼ばずに失敗する"

mk_ignoring_repo
run_audit "${FUZZ_LOCK}" dep-audit-refs.sh
assert_exit_code ".cargo/audit.toml があれば dep-audit-refs.sh は失敗" 1 "${CODE}"
assert_contains "dep-audit-refs.sh も原因の設定ファイルを示す" "${OUT}" ".cargo/audit.toml"
assert_audit_not_called "dep-audit-refs.sh は cargo audit を呼ばずに失敗する"

mk_audit_repo
add_lockless_ws examples/extra
run_audit "*/examples/extra/Cargo.lock" dep-audit-refs.sh
assert_exit_code "設定なし（対照）: lock をコミットしていない workspace が脆弱なら失敗" 1 "${CODE}"
mk_ignoring_repo
add_lockless_ws examples/extra
run_audit "*/examples/extra/Cargo.lock" dep-audit-refs.sh
assert_exit_code ".cargo/audit.toml があれば、lock をコミットしていない workspace の監査も失敗" 1 "${CODE}"
assert_contains "lock をコミットしていない workspace も監査未完了として示す" "${OUT}" "エラー: [examples/extra] cargo audit が有効な JSON 結果を出力しませんでした"
assert_audit_not_called "lock をコミットしていない workspace でも cargo audit を呼ばない"

run_audit "" audit-triage.sh --input "${FIXTURES_DIR}/audit-clean.json"
assert_exit_code "--input は cargo audit を実行しないので設定を問わない" 0 "${CODE}"

mk_audit_repo
mkdir "${AUDIT_REPO}/.cargo"
ln -s missing.toml "${AUDIT_REPO}/.cargo/audit.toml"
run_audit "" audit-triage.sh
assert_exit_code "リンク切れの .cargo/audit.toml も前提エラー" 2 "${CODE}"

mk_audit_repo
printf '[advisories]\nignore = ["RUSTSEC-2099-0001"]\n' > "${AUDIT_CARGO_HOME}/audit.toml"
run_audit "${ROOT_LOCK}" audit-triage.sh
assert_exit_code "CARGO_HOME の audit.toml も前提エラー" 2 "${CODE}"
assert_contains "CARGO_HOME の設定ファイルのパスを示す" "${OUT}" "${AUDIT_CARGO_HOME}/audit.toml"
assert_audit_not_called "CARGO_HOME の設定でも cargo audit を呼ばない"
rm "${AUDIT_CARGO_HOME}/audit.toml"

echo "===== ルートの deny.toml の ignore（ルートの lock の cargo audit にも効く） ====="
write_root_ignore() { # <ignore の要素>
    printf '[advisories]\nignore = [%s]\n' "$1" > "${AUDIT_REPO}/deny.toml"
}
mk_audit_repo
write_root_ignore '{ id = "RUSTSEC-2099-0001", reason = "test" }'
run_audit "${ROOT_LOCK}" dep-audit.sh
assert_exit_code "理由つきの ignore があれば dep-audit.sh は成功" 0 "${CODE}"
assert_contains "ルートの lock の cargo audit に ignore を渡す" \
    "$(grep '^audit' "${AUDIT_LOG}" | grep -vF -- '--file')" "--ignore RUSTSEC-2099-0001"

mk_audit_repo
write_root_ignore '{ id = "RUSTSEC-2099-0001" }'
run_audit "" dep-audit.sh
assert_exit_code "理由の無い ignore があれば dep-audit.sh は失敗" 1 "${CODE}"
assert_contains "理由が必要なことを示す" "${OUT}" "reason がありません"
mk_audit_repo
write_root_ignore '{ id = "RUSTSEC-2099-0001" }'
run_audit "" audit-triage.sh
assert_exit_code "理由の無い ignore は audit-triage.sh の前提エラー" 2 "${CODE}"
assert_audit_not_called "理由の無い ignore があれば cargo audit を呼ばない"

mk_audit_repo
write_root_ignore '{ id = "RUSTSEC-2099-0002", reason = "test" }'
run_audit "${ROOT_LOCK}" dep-audit.sh
assert_exit_code "ignore に無い脆弱性は失敗" 1 "${CODE}"
assert_contains "ignore に無い advisory ID が出る" "${OUT}" "RUSTSEC-2099-0001"

mk_audit_repo
add_audit_ws benches/extra
write_root_ignore '{ id = "RUSTSEC-2099-0001", reason = "test" }'
run_audit "${AUDIT_REPO}/benches/extra/Cargo.lock" dep-audit.sh
assert_exit_code "ルートの ignore は独立 workspace の監査に効かない" 1 "${CODE}"
case "$(grep -F -- "--file ${AUDIT_REPO}/benches/extra/Cargo.lock" "${AUDIT_LOG}")" in
    "" | *--ignore*) fail "独立 workspace の cargo audit にルートの ignore を渡さない" ;;
    *) pass "独立 workspace の cargo audit にルートの ignore を渡さない" ;;
esac

echo "===== cargo audit が監査を完了できない場合（fail-closed） ====="
mk_audit_repo
FAKE_AUDIT_BROKEN=1 run_audit "" audit-triage.sh
assert_exit_code "cargo audit が何も出力せず失敗したら audit-triage.sh は前提エラー" 2 "${CODE}"
assert_contains "監査を完了できないことを示す" "${OUT}" "監査を完了できないため失敗とします"
printf '{}\n' > "${AUDIT_TMP}/no-count.json"
run_audit "" audit-triage.sh --input "${AUDIT_TMP}/no-count.json"
assert_exit_code "件数の無い JSON も前提エラー" 2 "${CODE}"
rm -rf "${AUDIT_TMP}"

echo "===== cargo audit の直接呼び出しの検査 ====="
# 拒否の検査を通らない呼び出しを防ぐ。コマンドの位置にある cargo audit だけを拾い、行全体のコメントは除く。
# 変数や eval で組み立てた呼び出しは対象外
# shellcheck disable=SC2016 # 以下のバッククォートと $ は正規表現・検査用の文字列で、展開しない
{
    DIRECT_START='(^[[:space:]]*[@+-]*|[;&|({!`][[:space:]]*[@+-]*|run:|RUN|-c[[:space:]]+["'"'"']|(^|[[:space:]])(if|then|do|else|elif|while|until))[[:space:]]*'
    DIRECT_ENV='[A-Za-z_][A-Za-z0-9_]*=("[^"]*"|'"'[^']*'"'|[^[:space:]"'"'"'`]*)'
    DIRECT_WRAP='(exec|command|time|nohup|(env|timeout|nice|sudo|xargs)([[:space:]]+[^[:space:];&|]+)*)'
    DIRECT_CMD='([^[:space:]]*/)?cargo([[:space:]]+[+-][^[:space:]]+)*([[:space:]]+|-)audit([][:space:]"'"'"'`)<>;&|]|$)'
}
DIRECT_RE="${DIRECT_START}((${DIRECT_ENV}|${DIRECT_WRAP})[[:space:]]+)*${DIRECT_CMD}"
COMMENT_RE='^[[:space:]]*#'
is_direct_call() { # <1 行>
    printf '%s\n' "$1" | grep -vE "${COMMENT_RE}" | grep -qE "${DIRECT_RE}"
}
while IFS= read -r line; do
    if is_direct_call "${line}"; then pass "直接呼び出しとして検出する: ${line}"; else fail "直接呼び出しとして検出する: ${line}"; fi
done <<'LINES'
cargo audit
	@cargo audit
	-cargo audit --json
	+@cargo audit
RUST_LOG=x cargo audit
A="x y" B= cargo audit
timeout 600 cargo audit
timeout -k 5 600 cargo audit
env -u FOO A=1 cargo audit
if ! timeout 600 cargo audit; then
out=`cargo audit`
out="$(cargo audit --json)"
cargo audit>out
cargo audit<in
cargo audit;
cargo audit&
cd x && cargo audit
cargo +stable --locked audit
cargo-audit audit
~/.cargo/bin/cargo audit
bash -c 'cargo audit'
      - run: cargo audit
RUN cargo audit
if cargo audit 2>&1; then
LINES
while IFS= read -r line; do
    if is_direct_call "${line}"; then fail "呼び出しでない行を検出しない: ${line}"; else pass "呼び出しでない行を検出しない: ${line}"; fi
done <<'LINES'
# `cargo audit --json` の出力を解析する
run_cargo_audit --json > out
source "${SCRIPT_DIR}/lib/cargo-audit.sh"
check_command "cargo-audit" "cargo install --locked cargo-audit@0.22.2"
command -v cargo-audit >/dev/null
          tool: cargo-audit
AUDIT_JSON="${WORKDIR}/cargo-audit.json"
echo "==> cargo audit --json" >&2
timeout 600 bash scripts/dep-audit.sh
LINES
# 除外する 2 行は、CI のチェック名と audit-triage.sh の使い方の説明文で、コマンドではない
# shellcheck disable=SC2016
DIRECT_HITS="$(git -C "${SCRIPTS_DIR}/.." grep -nE "${DIRECT_RE}" -- \
    '*.sh' '*.yml' '*.yaml' '*Makefile' '*Dockerfile' \
    ':!.agents' ':!docs/spec' ':!scripts/tests' \
    | grep -vE '^[^:]+:[0-9]+:[[:space:]]*#' \
    | grep -vF -e 'cargo audit / cargo deny (all feature configs)' -e '`cargo audit --json` を実行する。' || true)"
assert_eq "cargo audit を直接呼ぶのは scripts/lib/cargo-audit.sh の 1 箇所だけ" \
    "scripts/lib/cargo-audit.sh" "$(printf '%s\n' "${DIRECT_HITS}" | cut -d: -f1)"

echo
echo "===== 結果: PASS=${PASS_COUNT} FAIL=${FAIL_COUNT} ====="
if [ "${FAIL_COUNT}" -ne 0 ]; then
    exit 1
fi
exit 0

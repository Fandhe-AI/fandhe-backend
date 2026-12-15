#!/usr/bin/env bash
# run-bench-publish-audit-tests.sh: benches/publish-audit.sh のオフライン検査（手動実行、イシュー #1142）。
# - 偽の秘密・内部情報は実行時に一時ディレクトリへ作る（リポジトリには置かない）
# - 終了コード: 0 全 PASS / 1 FAIL あり
# shellcheck disable=SC2015 # A && ok || ng は ok が失敗しない前提の判定表記
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
AUDIT="${ROOT}/benches/publish-audit.sh"
FAIL=0
T="$(mktemp -d)"
trap 'rm -rf "${T}"' EXIT
T="$(cd "${T}" && pwd -P)"
ok() { echo "PASS: $1"; }
ng() { echo "FAIL: $1"; FAIL=1; }
EMPTY_AL="${T}/empty.tsv"
: >"${EMPTY_AL}"
run() { PUBLISH_AUDIT_ALLOWLIST="${EMPTY_AL}" bash "${AUDIT}" "$@"; }

bash -n "${AUDIT}" && ok "構文" || ng "構文"

D="${T}/run"
mkdir -p "${D}/raw"
printf 'clean line\n' >"${D}/raw/clean.txt"
if run --dir "${D}" >/dev/null 2>&1; then ok "ヒットなしは 0"; else ng "ヒットなしが 0 でない"; fi

# 各区分の入力（断片をつないで、このファイル自体が検出されないようにする）
printf -- '-----BEGIN RSA PRIV''ATE KEY-----\n' >"${D}/raw/secret.txt"
printf 'addr 10.1.2''.3 end\n' >"${D}/raw/ip.txt"
printf 'host x.inter''nal\n' >"${D}/raw/host.txt"
printf 'vm fandhe-bench-r1-ser''ver\n' >"${D}/raw/vm.txt"
printf 'path /ho''me/alice/x\n' >"${D}/raw/home.txt"
printf 'mail alice@exam''ple.com\n' >"${D}/raw/mail.txt"
printf 'mac 02:42:ac:11'':00:02\n' >"${D}/raw/mac.txt"
printf 'pci 0000:00:03''.0\n' >"${D}/raw/pci.txt"
printf 'a\nline 10.9.8''.7 x\n' | gzip -c >"${D}/raw/in.txt.gz"
printf 'api AIza''%s\n' "$(printf 'A%.0s' $(seq 35))" >"${D}/raw/apikey.txt"
printf 'ula fd12:3456''::1 ll fe8''0::1\n' >"${D}/raw/ip6.txt"
printf 'host macbook.loc''al\n' >"${D}/raw/local.txt"
printf 'dir -Users-al''ice-proj\n' >"${D}/raw/dash.txt"
printf 'vm r2026''1201-120000-ab12 end\n' >"${D}/raw/runid.txt"
printf 'bill 0123''45-6789AB-CDEF01\n' >"${D}/raw/bill.txt"
printf 'url proj''ects/my-project-1/zones\n' >"${D}/raw/proj.txt"
OUT="$(run --dir "${D}" 2>/dev/null)"
for want in raw/secret.txt:1:secret raw/ip.txt:1:internal-ip raw/host.txt:1:internal-host raw/vm.txt:1:internal-host \
    raw/home.txt:1:home-path raw/mail.txt:1:email raw/mac.txt:1:mac-addr raw/pci.txt:1:pci-addr raw/in.txt.gz:2:internal-ip \
    raw/apikey.txt:1:secret raw/ip6.txt:1:internal-ip raw/local.txt:1:internal-host raw/dash.txt:1:home-path \
    raw/runid.txt:1:run-id raw/bill.txt:1:billing-account raw/proj.txt:1:gcp-resource; do
    if printf '%s\n' "${OUT}" | grep -qxF "${want}"; then ok "検出 ${want}"; else ng "未検出 ${want}"; fi
done
run --dir "${D}" >/dev/null 2>&1
[ $? -eq 1 ] && ok "ヒットありは 1" || ng "ヒットありが 1 でない"

# 値は出力しない
if printf '%s\n' "${OUT}" | grep -qE 'alice|10\.1\.2|example\.com|02:42'; then ng "出力に値が含まれる"; else ok "出力に値を含まない"; fi
# 許可対象外（noreply・git の ssh URL・ループバック）
D2="${T}/ok"
mkdir -p "${D2}"
printf 'Co-Authored-By: x <noreply@anthropic.com>\ngit''@github.com:o/r.git\n127.0.0.1 0.0.0.0 35.235.240.0\n~/.local/share/x ::1 sha 0123456789abcdef\n' >"${D2}/a.txt"
run --dir "${D2}" >/dev/null 2>&1 && ok "noreply・ssh URL・ループバック・IAP・~/.local は対象外" || ng "対象外が検出された"

# 許可リスト
AL="${T}/al.tsv"
printf 'raw/ip.txt\tinternal-ip\t検査用の理由\n' >"${AL}"
AOUT="$(PUBLISH_AUDIT_ALLOWLIST="${AL}" bash "${AUDIT}" --dir "${D}" 2>/dev/null)"
if printf '%s\n' "${AOUT}" | grep -q 'raw/ip.txt:1:internal-ip'; then ng "許可リストで除外されない"; else ok "許可リストで除外"; fi
# 末尾スラッシュ付きの --dir でも表示は相対パスで、許可リストが効く
printf 'raw/ip.txt\tinternal-ip\t検査用の理由\n' >"${AL}"
AOUT="$(PUBLISH_AUDIT_ALLOWLIST="${AL}" bash "${AUDIT}" --dir "${D}/" 2>/dev/null)"
if printf '%s\n' "${AOUT}" | grep -q 'raw/ip.txt:1:internal-ip'; then ng "末尾スラッシュで許可が効かない"; else ok "末尾スラッシュでも許可リストが効く"; fi
AOUT="$(run --dir "${D}/" 2>/dev/null)"
if printf '%s\n' "${AOUT}" | grep -q '^raw/ip.txt:1:internal-ip$'; then ok "末尾スラッシュでも相対パス表示"; else ng "末尾スラッシュで表示が相対でない"; fi
printf 'raw/ip.txt\tinternal-ip\t\n' >"${AL}"
PUBLISH_AUDIT_ALLOWLIST="${AL}" bash "${AUDIT}" --dir "${D}" >/dev/null 2>&1
[ $? -eq 2 ] && ok "理由が空の許可行は 2" || ng "理由が空の許可行を拒否しない"

# 走査対象が 0 件なら 2（空の列挙をヒットなしにしない）
mkdir -p "${T}/emptydir"
run --dir "${T}/emptydir" >/dev/null 2>&1
[ $? -eq 2 ] && ok "ファイルが無い --dir は 2" || ng "ファイルが無い --dir を通す"

# symlink・不正な引数
ln -s "${D2}/a.txt" "${D2}/link"
run --dir "${D2}" >/dev/null 2>&1
[ $? -eq 2 ] && ok "symlink を含む --dir は 2" || ng "symlink を拒否しない"
run --dir "relative/path" >/dev/null 2>&1
[ $? -eq 2 ] && ok "相対パスの --dir は 2" || ng "相対パスを拒否しない"
run --bogus >/dev/null 2>&1
[ $? -eq 2 ] && ok "未知の引数は 2" || ng "未知の引数を拒否しない"
run >/dev/null 2>&1
[ $? -eq 2 ] && ok "モード未指定は 2" || ng "モード未指定を拒否しない"

# 追加パターン
printf 'my-secret-project\n' >"${T}/extra.txt"
printf 'x my-secret-project y\n' >"${D2}/b.txt"
rm "${D2}/link"
XOUT="$(run --dir "${D2}" --extra-pattern-file "${T}/extra.txt" 2>/dev/null)"
printf '%s\n' "${XOUT}" | grep -qx 'b.txt:1:extra' && ok "追加パターンを検出" || ng "追加パターンを検出しない"

# 空行入りの追加パターンでも extra 区分が動く
printf 'my-secret-project\n\n' >"${T}/extra2.txt"
XOUT="$(run --dir "${D2}" --extra-pattern-file "${T}/extra2.txt" 2>/dev/null)"
printf '%s\n' "${XOUT}" | grep -qx 'b.txt:1:extra' && ok "空行入りの追加パターンを検出" || ng "空行入りの追加パターンで検出が飛ぶ"
# 追加パターンは固定文字列（+ や . を正規表現にしない）で、大文字小文字を区別しない
printf 'u+t@exa''mple.org\nMy-Host\n' >"${T}/extra4.txt"
printf 'mail U+T@EXA''MPLE.ORG\nhost my-host\nmail uut@exampleXorg\n' >"${D2}/c.txt"
XOUT="$(run --dir "${D2}" --extra-pattern-file "${T}/extra4.txt" 2>/dev/null)"
{ printf '%s\n' "${XOUT}" | grep -qx 'c.txt:1:extra' && printf '%s\n' "${XOUT}" | grep -qx 'c.txt:2:extra' && ! printf '%s\n' "${XOUT}" | grep -qx 'c.txt:3:extra'; } \
    && ok "追加パターンは固定文字列・大小無視" || ng "追加パターンが固定文字列・大小無視で照合されない"
rm "${D2}/c.txt"
printf '\n\n' >"${T}/extra3.txt"
run --dir "${D2}" --extra-pattern-file "${T}/extra3.txt" >/dev/null 2>&1
[ $? -eq 2 ] && ok "有効行なしの追加パターンは 2" || ng "有効行なしの追加パターンを拒否しない"

# 読めない入力は fail-closed
D3="${T}/bad"
mkdir -p "${D3}"
printf 'host 10.1.2''.3\n' >"${D3}/x.gz"
B="$(run --dir "${D3}" 2>/dev/null)"
printf '%s\n' "${B}" | grep -qx 'x.gz:1:internal-ip' && ok "gzip でない .gz は平文で走査" || ng "gzip でない .gz を走査しない"
rm "${D3}/x.gz"
# gzip の形式なのに壊れている .gz は平文扱いにせず unreadable で失敗
printf 'host 10.1.2''.3\n' | gzip -c | head -c 12 >"${D3}/broken.gz"
B="$(run --dir "${D3}" 2>/dev/null)"; rc=$?
{ [ "${rc}" -eq 1 ] && printf '%s\n' "${B}" | grep -qx 'broken.gz:0:unreadable'; } && ok "壊れた gzip は unreadable で 1" || ng "壊れた gzip を見逃す"
rm "${D3}/broken.gz"
# 拡張子によらず gzip を展開する（大文字拡張子・拡張子なし）
printf 'host 10.1.2''.3\n' | gzip -c >"${D3}/upper.GZ"
printf 'a\nhost 10.1.2''.3\n' | gzip -c >"${D3}/noext"
B="$(run --dir "${D3}" 2>/dev/null)"
{ printf '%s\n' "${B}" | grep -qx 'upper.GZ:1:internal-ip' && printf '%s\n' "${B}" | grep -qx 'noext:2:internal-ip'; } \
    && ok "拡張子なし・大文字拡張子の gzip も展開して走査" || ng "拡張子に頼って gzip を平文扱いにする"
rm "${D3}/upper.GZ" "${D3}/noext"
# 展開に対応しない圧縮形式は平文扱いにせず unreadable で失敗
printf '\375''7zXZ\000clean\n' >"${D3}/fmt.xz"
printf '(\265''/\375clean\n' >"${D3}/fmt.zst"
printf 'PK\003''\004clean\n' >"${D3}/fmt.zip"
printf 'BZh9\061''\101\131\046\123\131clean\n' >"${D3}/fmt.bz2"
B="$(run --dir "${D3}" 2>/dev/null)"; rc=$?
n=0
for f in fmt.xz fmt.zst fmt.zip fmt.bz2; do printf '%s\n' "${B}" | grep -qx "${f}:0:unreadable" && n=$((n + 1)); done
{ [ "${rc}" -eq 1 ] && [ "${n}" -eq 4 ]; } \
    && ok "xz・zstd・zip・bzip2 は unreadable で 1" || ng "対応しない圧縮形式を見逃す"
rm "${D3}"/fmt.*
# 大文字小文字を区別して見逃さない
printf 'h Foo.INTER''NAL x\nvm Fandhe-Bench-R1-SER''VER\nid R2026''1201-120000-AB12 end\npci 1A2B:00:03''.0\n' >"${D3}/case.txt"
B="$(run --dir "${D3}" 2>/dev/null)"
{ printf '%s\n' "${B}" | grep -qx 'case.txt:1:internal-host' && printf '%s\n' "${B}" | grep -qx 'case.txt:2:internal-host' \
    && printf '%s\n' "${B}" | grep -qx 'case.txt:3:run-id' && printf '%s\n' "${B}" | grep -qx 'case.txt:4:pci-addr'; } \
    && ok "大文字表記のホスト名・run-id・PCI も検出" || ng "大文字表記を見逃す"
rm "${D3}/case.txt"
# 同じ行に同じ区分が複数あっても 1 行で出す
printf 'a 10.1.2''.3 b 10.4.5''.6\n' >"${D3}/dup.txt"
B="$(run --dir "${D3}" 2>/dev/null)"
[ "$(printf '%s\n' "${B}" | grep -cx 'dup.txt:1:internal-ip')" -eq 1 ] && ok "同じ行・同じ区分は 1 件" || ng "同じ行・同じ区分が重複する"
rm "${D3}/dup.txt"
# 読めないサブディレクトリがあれば列挙の失敗として 2
mkdir -p "${D3}/sub"
printf 'clean\n' >"${D3}/sub/s.txt"
chmod 000 "${D3}/sub"
if [ -r "${D3}/sub" ]; then
    echo "SKIP: 読めないディレクトリ（権限が効かない実行ユーザー）"
else
    run --dir "${D3}" >/dev/null 2>&1
    [ $? -eq 2 ] && ok "読めないサブディレクトリは 2" || ng "読めないサブディレクトリを見逃す"
fi
chmod 700 "${D3}/sub"
rm -rf "${D3}/sub"
printf 'clean\n' >"${D3}/u.txt"
chmod 000 "${D3}/u.txt"
if [ -r "${D3}/u.txt" ]; then
    echo "SKIP: 読めないファイル（権限が効かない実行ユーザー）"
else
    B="$(run --dir "${D3}" 2>/dev/null)"; rc=$?
    { [ "${rc}" -eq 1 ] && printf '%s\n' "${B}" | grep -qx 'u.txt:0:unreadable'; } && ok "読めないファイルは unreadable で 1" || ng "読めないファイルを見逃す"
fi
chmod 600 "${D3}/u.txt"

# 走査パイプラインの途中の失敗は監査の失敗にする（PATH の先頭に置いた偽コマンドで再現する）。
# 偽コマンドは引数に <trigger> を含むときだけ終了コード 2 で落ち、それ以外は本物へ渡す
SHIM="${T}/shim"
mkdir -p "${SHIM}"
make_shim() { # <コマンド名> <落とす引数>
    local real
    real="$(command -v "$1")"
    # shellcheck disable=SC2016 # 偽コマンドの本文は展開させない
    printf '#!/bin/sh\nfor a in "$@"; do [ "$a" = "%s" ] && exit 2; done\nexec "%s" "$@"\n' "$2" "${real}" >"${SHIM}/$1"
    chmod +x "${SHIM}/$1"
}
D5="${T}/pipe"
mkdir -p "${D5}"
printf 'clean line\n' >"${D5}/c.txt"
printf 'clean line\n' | gzip -c >"${D5}/c2.txt.gz"
shim_case() { # <名前> <コマンド> <落とす引数> <期待する終了コード> <期待する出力行（空なら不問）>
    local out rc
    rm -f "${SHIM}"/*
    make_shim "$2" "$3"
    out="$(PATH="${SHIM}:${PATH}" PUBLISH_AUDIT_ALLOWLIST="${EMPTY_AL}" bash "${AUDIT}" --dir "${D5}" 2>/dev/null)"; rc=$?
    if [ "${rc}" -eq "$4" ] && { [ -z "$5" ] || printf '%s\n' "${out}" | grep -qx "$5"; }; then ok "$1"; else ng "$1（終了コード ${rc}）"; fi
}
shim_case "email 走査の grep 失敗は unreadable で 1" grep -naoE 1 'c.txt:0:unreadable'
shim_case "通常区分の grep 失敗は unreadable で 1" grep -naE 1 'c.txt:0:unreadable'
shim_case "gz の走査でも grep 失敗は unreadable で 1" grep -naoE 1 'c2.txt.gz:0:unreadable'
shim_case "行番号の整列（sort -un）の失敗は unreadable で 1" sort -un 1 'c.txt:0:unreadable'
shim_case "一覧の並べ替え（sort -z）の失敗は 2" sort -z 2 ''
shim_case "email の除外段（grep -vE）の失敗は unreadable で 1" grep -vE 1 'c.txt:0:unreadable'
# grep の一致なし（1）は失敗にしない（除外段が空入力でも 0 になること）
rm -f "${SHIM}"/*
PUBLISH_AUDIT_ALLOWLIST="${EMPTY_AL}" bash "${AUDIT}" --dir "${D5}" >/dev/null 2>&1 && ok "一致なしは 0" || ng "一致なしが失敗になる"
# 読めない追加パターンファイルは 2
printf 'x\n' >"${T}/extra5.txt"
chmod 000 "${T}/extra5.txt"
if [ -r "${T}/extra5.txt" ]; then
    echo "SKIP: 読めない追加パターンファイル（権限が効かない実行ユーザー）"
else
    run --dir "${D5}" --extra-pattern-file "${T}/extra5.txt" >/dev/null 2>&1
    [ $? -eq 2 ] && ok "読めない追加パターンファイルは 2" || ng "読めない追加パターンファイルを見逃す"
fi
chmod 600 "${T}/extra5.txt"

# --tracked: 追跡ファイルの欠落・symlink は飛ばさず失敗（一時リポジトリにスクリプトを写して検査）
R="${T}/repo"
mkdir -p "${R}/benches/lib"
cp "${AUDIT}" "${R}/benches/publish-audit.sh"
cp "${ROOT}/benches/lib/safe-out.sh" "${R}/benches/lib/safe-out.sh"
printf 'clean\n' >"${R}/benches/a.txt"
printf 'clean\n' >"${R}/benches/b.txt"
ln -s a.txt "${R}/benches/link"
git -C "${R}" init -q && git -C "${R}" add -A
rm "${R}/benches/b.txt"
B="$(PUBLISH_AUDIT_ALLOWLIST="${EMPTY_AL}" bash "${R}/benches/publish-audit.sh" --tracked 2>/dev/null)"; rc=$?
{ [ "${rc}" -eq 1 ] && printf '%s\n' "${B}" | grep -qx 'benches/b.txt:0:missing' && printf '%s\n' "${B}" | grep -qx 'benches/link:0:symlink'; } \
    && ok "--tracked は欠落・symlink を失敗にする" || ng "--tracked が欠落・symlink を飛ばす"

# 追跡ファイル（許可リスト適用後はヒットなし）
bash "${AUDIT}" --tracked >/dev/null 2>&1 && ok "--tracked はヒットなし" || ng "--tracked にヒットが残る"

exit "${FAIL}"

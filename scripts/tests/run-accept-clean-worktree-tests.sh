#!/usr/bin/env bash
# 受け入れ検証が作業ツリーに変更を残さないことのセルフテスト。
# - 対象: openapi-ts-accept.sh、fuzz.sh を呼ぶ dep-audit-accept.sh・jwt-verify-accept.sh、fuzz.sh
# - 方法: 一時 git リポジトリで、実物と同じ場所へ書く偽の cargo・npm を使い、成功・失敗・INT・TERM の
#   前後の git の状態を比べる（ビルド・ネットワーク不要）
# - あわせて、固定した Cargo.lock がずれていれば fuzz.sh が開始前に止まることも確かめる
# - 終了コード: 0 全件成功 / 1 失敗
set -euo pipefail

WORKSPACE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/accept-clean.XXXXXX")" && pwd -P)"
trap 'rm -rf -- "${tmp}"' EXIT
repo="${tmp}/repo"
bin="${tmp}/bin"
fail=0

expect() { # name expected actual
    if [ "$2" != "$3" ]; then
        printf '失敗: %s\n  期待: %s\n  実際: %s\n' "$1" "$2" "$3" >&2
        fail=1
    else
        echo "ok: $1"
    fi
}

# ---- 一時リポジトリ ----
mkdir -p "${repo}/crates/plugin-openapi/src" "${repo}/ts/src/generated" "${repo}/ts/node_modules" \
    "${repo}/crates/http/fuzz/fuzz_targets" "${repo}/crates/http/fuzz/corpus/parse_request_head" \
    "${repo}/crates/plugin-jwt/fuzz/fuzz_targets" "${repo}/.github/workflows" "${bin}" "${tmp}/out"
cp -R "${WORKSPACE_ROOT}/scripts" "${repo}/scripts"
cp "${WORKSPACE_ROOT}/.github/workflows/ci.yml" "${repo}/.github/workflows/ci.yml"
cp "${WORKSPACE_ROOT}/crates/plugin-openapi/src/docs.rs" "${repo}/crates/plugin-openapi/src/docs.rs"
for f in Cargo.toml Cargo.lock rust-toolchain.toml crates/plugin-openapi/openapi.json \
    crates/plugin-openapi/openapi.yaml ts/src/generated/schema.d.ts \
    crates/http/fuzz/corpus/parse_request_head/seed; do
    echo original >"${repo}/${f}"
done
# head_semantics は種を持たない target の代わり。
touch "${repo}/crates/http/fuzz/fuzz_targets/"{parse_request_head,head_semantics}.rs
touch "${repo}/crates/plugin-jwt/fuzz/fuzz_targets/"{jwks_from_json,verify_claims,verify_token,dpop_jwk_htu,dpop_proof_claims,dpop_verify_proof}.rs
echo node_modules/ >"${repo}/.gitignore"
# 検証の対象でない重いスクリプトは成功だけを返す。
for f in openapi-ts.sh openapi-ts-negative.sh dep-audit.sh dep-direction-check.sh accept/hub-wiring-accept.sh; do
    echo 'exit 0' >"${repo}/scripts/${f}"
done
git -C "${repo}" init -q
git -C "${repo}" config user.email t@example.invalid
git -C "${repo}" config user.name t
git -C "${repo}" config commit.gpgsign false
git -C "${repo}" add -A
git -C "${repo}" commit -q -m base

# ---- 偽のコマンド。STUB_MODE: ok / fail / hang（書いた後に止まり、信号を待つ）/ stale（再生成しない）/
#      drift（Cargo.lock の検査だけが失敗する） ----
cat >"${bin}/cargo" <<'STUB'
#!/usr/bin/env bash
set -eu
finish() {
    case "${STUB_MODE}" in
        fail) exit 1 ;;
        hang) touch "${STUB_OUT}/ready"; sleep 60 ;;
    esac
    exit 0
}
case "$*" in
    "+"*" metadata "*"--locked"*)
        # fail・hang は fuzz 本体の失敗・中断の試験なので、ここには効かせない。
        echo "$*" >>"${STUB_OUT}/metadata-args"
        [ "${STUB_MODE}" != drift ] || exit 1
        exit 0
        ;;
    "+"*" fuzz run "*)
        target="$4"
        shift 4
        dirs=()
        while [ "$1" != "--" ]; do dirs+=("$1"); shift; done
        echo "${target} ${dirs[*]-}" >>"${STUB_OUT}/fuzz-args"
        # cargo-fuzz は dir の指定が無ければ既定のコーパスを作って使う。
        dest="${dirs[0]:-corpus/${target}}"
        [ "${#dirs[@]}" -gt 0 ] || mkdir -p "${dest}"
        echo new >"${dest}/new-input"
        finish
        ;;
    "run "*" --update")
        [ "${STUB_MODE}" != stale ] || exit 0
        cp crates/plugin-openapi/src/docs.rs crates/plugin-openapi/openapi.json
        cp crates/plugin-openapi/src/docs.rs crates/plugin-openapi/openapi.yaml
        finish
        ;;
esac
STUB
cat >"${bin}/npm" <<'STUB'
#!/usr/bin/env bash
case "$*" in
    *gen:types) cp ../crates/plugin-openapi/openapi.json src/generated/schema.d.ts ;;
    *typecheck) ! grep -q '"id" = String' src/generated/schema.d.ts || { echo "error TS2322"; exit 1; } ;;
esac
STUB
nightly="$(sed -n 's/^PINNED_NIGHTLY="\([^"]*\)".*/\1/p' "${WORKSPACE_ROOT}/scripts/fuzz.sh")"
printf '#!/bin/sh\necho %s\n' "${nightly}" >"${bin}/rustup"
for c in node cargo-fuzz cargo-deny cargo-audit; do printf '#!/bin/sh\nexit 0\n' >"${bin}/${c}"; done
chmod +x "${bin}"/*

# ---- 実行と比較 ----
tree_state() {
    git -C "${repo}" status --porcelain --untracked-files=all
    git -C "${repo}" diff HEAD
}

# 引数: $1 ok / fail / stale / drift / INT / TERM、$2.. リポジトリ内のスクリプトと引数。終了コードを rc に入れる。
run_script() {
    local mode="$1" signal="" pid waited=0
    shift
    rm -rf "${tmp}/out" "${tmp}/tmpdir"
    mkdir -p "${tmp}/out" "${tmp}/tmpdir"
    case "${mode}" in INT | TERM) signal="${mode}" mode=hang ;; esac
    # 端末の Ctrl-C と同じくプロセスグループ全体へ信号を送れるよう、ジョブ制御で起動する。
    set -m
    PATH="${bin}:${PATH}" TMPDIR="${tmp}/tmpdir" STUB_MODE="${mode}" STUB_OUT="${tmp}/out" \
        JWT_ACCEPT_RUN_FUZZ=1 bash "${repo}/scripts/$1" "${@:2}" </dev/null >"${tmp}/out/log" 2>&1 &
    pid=$!
    set +m
    if [ -n "${signal}" ]; then
        while [ ! -e "${tmp}/out/ready" ] && [ "${waited}" -lt 300 ]; do
            sleep 0.1
            waited=$((waited + 1))
        done
        kill "-${signal}" -- "-${pid}" 2>/dev/null || true
    fi
    rc=0
    wait "${pid}" 2>/dev/null || rc=$?
    # 呼び出し元が先に終わっても、fuzz.sh の後始末が済むまで待つ。
    waited=0
    while kill -0 -- "-${pid}" 2>/dev/null && [ "${waited}" -lt 300 ]; do
        sleep 0.1
        waited=$((waited + 1))
    done
}

# 実行の前後で作業ツリーが同じこと・偽のコマンドまで到達したこと・一時ディレクトリを残さないことを確かめる。
check_clean() { # name mode script [args...]
    local before
    before="$(tree_state)"
    run_script "${@:2}"
    expect "$1: 作業ツリーが実行前と同じ" "${before}" "$(tree_state)"
    expect "$1: 写し・新しい入力を残さない" "" \
        "$(find "${tmp}/tmpdir" \( -name new-input -o -name docs.rs \) -print)"
    # 直す前の版で汚れても、次の検査へ持ち越さない（一時リポジトリの中だけ）。
    if [ "${before}" != "$(tree_state)" ]; then
        git -C "${repo}" reset -q --hard
        git -C "${repo}" clean -qfd
    fi
}

for mode in ok fail INT TERM; do
    check_clean "openapi-ts-accept.sh（${mode}）" "${mode}" accept/openapi-ts-accept.sh
    case "${mode}" in ok) want=0 ;; fail) want=1 ;; INT) want=130 ;; TERM) want=143 ;; esac
    expect "openapi-ts-accept.sh（${mode}）: 終了コード" "${want}" "${rc}"

    for script in accept/dep-audit-accept.sh accept/jwt-verify-accept.sh "fuzz.sh --discard-new-inputs"; do
        # shellcheck disable=SC2086 # スクリプト名と引数に分ける
        check_clean "${script}（${mode}）" "${mode}" ${script}
        # 中断のときは、種を持つ target まで進まない。
        case "${mode}" in INT | TERM) continue ;; esac
        expect "${script}（${mode}）: コーパスの種を読む" 1 \
            "$(grep -c "^parse_request_head .*/new-inputs/parse_request_head ${repo}/crates/http/fuzz/corpus/parse_request_head\$" "${tmp}/out/fuzz-args" || true)"
    done
done

# 利用者の未コミットの変更（stage 済み・未 stage・新規）が残り、検証も行われること。
echo user >>"${repo}/crates/plugin-openapi/openapi.yaml"
echo user >>"${repo}/ts/src/generated/schema.d.ts"
git -C "${repo}" add ts/src/generated/schema.d.ts
echo user >"${repo}/crates/plugin-openapi/src/user.rs"
check_clean "openapi-ts-accept.sh（未コミットの変更あり）" ok accept/openapi-ts-accept.sh
expect "openapi-ts-accept.sh（未コミットの変更あり）: 基準 C が PASS" 1 "$(grep -c '^\[PASS\] C:' "${tmp}/out/log" || true)"
# 未コミットの変更だけで型検査が落ちる状態を、型変更の伝搬と取り違えないこと。
echo '"id" = String' >"${repo}/crates/plugin-openapi/openapi.json"
check_clean "openapi-ts-accept.sh（再生成されない）" stale accept/openapi-ts-accept.sh
expect "openapi-ts-accept.sh（再生成されない）: 基準 C が FAIL" 1 "$(grep -c '^\[FAIL\] C:' "${tmp}/out/log" || true)"
git -C "${repo}" reset -q --hard
git -C "${repo}" clean -qfd

# 既定（CI の fuzz-smoke・長時間実行）は、従来どおりコーパスの場所を cargo-fuzz に任せる。
run_script ok fuzz.sh
expect "fuzz.sh（既定）: 終了コード" 0 "${rc}"
expect "fuzz.sh（既定）: コーパスの引数を足さない" 1 "$(grep -c '^parse_request_head $' "${tmp}/out/fuzz-args" || true)"
expect "fuzz.sh（既定）: 差分 fuzz の Cargo.lock を検査する" 1 \
    "$(grep -c -- "--manifest-path ${repo}/crates/http/fuzz/Cargo.toml\$" "${tmp}/out/metadata-args" || true)"
expect "fuzz.sh（既定）: 固定しない fuzz クレートは検査しない" 0 \
    "$(grep -c 'crates/plugin-jwt/fuzz' "${tmp}/out/metadata-args" || true)"

# Cargo.lock のずれは、どの target を選んでも fuzz を始める前に失敗する。
for args in "" "--target verify_token"; do
    # shellcheck disable=SC2086 # オプションと値に分ける
    run_script drift fuzz.sh ${args}
    expect "fuzz.sh ${args}（Cargo.lock のずれ）: 終了コード" 1 "${rc}"
    expect "fuzz.sh ${args}（Cargo.lock のずれ）: fuzz を始めない" no \
        "$([ -e "${tmp}/out/fuzz-args" ] && echo yes || echo no)"
done

exit "${fail}"

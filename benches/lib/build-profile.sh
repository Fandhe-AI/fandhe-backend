#!/usr/bin/env bash
# 比較ベンチ実装のビルド設定の一致検査・設定ダンプ・バイナリ照合（イシュー #1080）。source 専用。
# 検査本体は build-profile-check.py（tomllib）。呼び出し側は REPO_ROOT を設定する。
# 終了コード: 0 成功 / 1 不一致・上書き検知・照合失敗 / 2 前提エラー。

BP_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BP_PROFILE_NAME="bench-compare"
# rustc を問い合わせる workspace ディレクトリ（ルート相対）。build-profile-check.py の COMPARE と対。
BP_WORKSPACE_DIRS=(. benches/refs)

# 正規化済み設定 JSON を標準出力へ。不一致は理由を標準エラーへ出して 1。
bp_check() {
    local root="${REPO_ROOT:?REPO_ROOT が未設定です}"
    command -v python3 >/dev/null 2>&1 || { echo "エラー: python3 が必要です" >&2; return 2; }
    python3 -I "${BP_LIB_DIR}/build-profile-check.py" "${root}"
}

_bp_sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

# bp_dump <out.json> <bin>...  環境の絶対パス・env 値は含めない。
bp_dump() {
    local out="$1"
    shift
    local root="${REPO_ROOT:?REPO_ROOT が未設定です}"
    local check settings ws_json="[]" bins_json="[]" ref_rustc="" dir rv rel bin real sha
    check="$(bp_check)" || return $?
    settings="$(printf '%s' "${check}" | jq -c '.settings')"
    for dir in "${BP_WORKSPACE_DIRS[@]}"; do
        rv="$(cd "${root}/${dir}" && rustc -vV | tr '\n' ';')" || { echo "エラー: rustc -vV に失敗（${dir}）" >&2; return 2; }
        if [ -z "${ref_rustc}" ]; then
            ref_rustc="${rv}"
        elif [ "${rv}" != "${ref_rustc}" ]; then
            echo "不一致: workspace 間で rustc が異なります（${dir}）" >&2
            return 1
        fi
        ws_json="$(jq -c --arg m "${dir}/Cargo.toml" --arg r "${rv}" '. + [{manifest: ($m | ltrimstr("./")), rustc: $r}]' <<<"${ws_json}")"
    done
    for bin in "$@"; do
        [ -f "${bin}" ] || { echo "エラー: バイナリが見つかりません: ${bin##*/}" >&2; return 2; }
        real="$(cd "$(dirname "${bin}")" && pwd)/$(basename "${bin}")"
        case "${real}" in
            "${root}"/*) rel="${real#"${root}"/}" ;;
            *) rel="$(basename "${real}")" ;;
        esac
        sha="$(_bp_sha256 "${real}")"
        bins_json="$(jq -c --arg n "$(basename "${real}")" --arg p "${rel}" --arg s "${sha}" '. + [{name: $n, path: $p, sha256: $s}]' <<<"${bins_json}")"
    done
    local commit dirty
    commit="$(git -C "${root}" rev-parse HEAD 2>/dev/null || echo unknown)"
    if [ -n "$(git -C "${root}" status --porcelain --untracked-files=no 2>/dev/null)" ]; then dirty=true; else dirty=false; fi
    mkdir -p "$(dirname "${out}")"
    jq -n --arg profile "${BP_PROFILE_NAME}" --argjson settings "${settings}" --argjson ws "${ws_json}" \
        --argjson bins "${bins_json}" --arg cargo "$(cargo -V 2>/dev/null || echo unknown)" \
        --arg commit "${commit}" --argjson dirty "${dirty}" \
        '{schema: "fandhe-bench-build-profile/1", profile: $profile, settings: $settings,
          workspaces: $ws, cargo: $cargo, git: {commit: $commit, dirty: $dirty}, binaries: $bins}' >"${out}"
}

# bp_verify_bin <dump.json> <bin>  バイナリの sha256 がダンプに載っていなければ 1。
bp_verify_bin() {
    local dump="$1" bin="$2" sha
    [ -f "${dump}" ] || { echo "エラー: ビルド設定ダンプが見つかりません" >&2; return 2; }
    [ -f "${bin}" ] || { echo "エラー: バイナリが見つかりません: ${bin##*/}" >&2; return 2; }
    sha="$(_bp_sha256 "${bin}")"
    if ! jq -e --arg s "${sha}" '.binaries | any(.sha256 == $s)' "${dump}" >/dev/null; then
        echo "不一致: ${bin##*/} はビルド設定ダンプのバイナリと一致しません（bench-compare でビルドされていない）" >&2
        return 1
    fi
}

#!/usr/bin/env bash
# standalone クレートの crates.io 依存のみビルド検証。
#
# `templates/*`・`examples/*` は依存を `version = "<公開版>"` + `path = "../../crates/..."` の併記で
# 宣言し、CI・ローカルの cargo は常にローカル実装（HEAD）に対して動く。そのため、利用者が案内
# どおり `path` を外してリポジトリ外へコピーしたとき crates.io 公開版だけでビルド・テストが通るかは
# 他で検証されず、crates/ 側 API の乖離が「コピーすると壊れるテンプレート」をすり抜ける。
# 本スクリプトは各クレートを一時ディレクトリへコピーし、`path` 指定を除去して crates.io 解決のみで
# `cargo build` → `cargo test` を実行して乖離を検知する。
# 呼び出し元: .github/workflows/standalone-crates-io.yml（ローカルでも同一コマンドで再現できる）。
#
# 最初に、templates/*・examples/* の Cargo.toml の版が揃い、`examples/README.md` の記載と一致するかも照合する。
# 続けて、templates/* の各ディレクトリに空でない AGENTS.md（コピー先で作業する人と AI 向けの決まり）があるかも確かめる。
# `--versions-only` はこの 2 つだけを行う（cargo・ネットワーク不要。ci.yml の `unsafe-triage` ジョブ用）。
#
# 判定は fail-closed（.claude/rules/security.md）。次はいずれも exit 1:
# - 版の記載が不一致、または README・テンプレート・サンプルから版を読み取れない
# - templates/* のいずれかに AGENTS.md が無い、または空（空白だけを含む）
# - 対象クレートの検出が 0 件（ディレクトリ構成ドリフト）
# - `path` 除去件数が 0 件（Cargo.toml 書式ドリフトで sed が空振り）／除去後に `path =` が残存
# - 1 クレートでも build/test が FAIL
# - SKIP マーカーの理由が空、または全クレートが SKIP され PASS が 0 件
#
# SKIP: `crates/` 側へ追加した新 API を使う examples/* は、次の crates.io 再公開（lockstep
# バージョニング、docs/design/crates-io-release.md）まで公開版だけでは解決できない。対象クレート
# 直下の `.standalone-crates-io-skip`（理由 1 行必須）で stage 3 の build/test を SKIP する。
# PASS 扱いにはせず集計に SKIP として残す。再公開時に同文書の手順でマーカーを削除して再検証する。
set -euo pipefail

usage() {
    echo "usage: $0 [--versions-only]" >&2
    echo "  templates/*・examples/* の standalone クレートを一時ディレクトリへコピーし、" >&2
    echo "  path 依存を除去して crates.io 公開版のみで cargo build / cargo test を実行する" >&2
    echo "  --versions-only: templates/*・examples/* と examples/README.md の版の照合と、" >&2
    echo "    templates/* の AGENTS.md の有無の検査だけを行う" >&2
}

VERSIONS_ONLY=false
if [ "$#" -gt 1 ]; then
    echo "引数が多すぎます: $*" >&2
    usage
    exit 2
fi

case "${1:-}" in
    "") ;;
    --versions-only) VERSIONS_ONLY=true ;;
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

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# STANDALONE_CHECK_ROOT はセルフテスト専用（フィクスチャのルートを差し替える）。
REPO_ROOT="${STANDALONE_CHECK_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
cd "${REPO_ROOT}"

# --------------------------------------------------
# stage 0: 版の照合と AGENTS.md の検査
#
# templates/*/Cargo.toml と examples/*/Cargo.toml の fandhe-backend-* 依存の版が全体で 1 種類であり、
# README の `version = "..."` の記載すべてがそれと一致するかを確かめる。
# --------------------------------------------------
check_versions() {
    local readme="examples/README.md" dir manifest found expected="" versions="" version status=0
    echo "== stage 0: 版の照合（templates/*/Cargo.toml・examples/*/Cargo.toml・${readme}） =="

    for dir in templates examples; do
        found=""
        for manifest in "${dir}"/*/Cargo.toml; do
            [ -f "${manifest}" ] || continue
            found="$(sed -nE 's/^fandhe-backend-[a-z-]+ = \{.*version = "([^"]*)".*/\1/p' "${manifest}" | sort -u)"
            if [ -z "${found}" ]; then
                echo "エラー: ${manifest} から fandhe-backend-* 依存の版を読み取れません（書式ドリフト）" >&2
                return 1
            fi
            while IFS= read -r version; do
                versions+="${version} ${manifest}"$'\n'
            done <<<"${found}"
        done
        if [ -z "${found}" ]; then
            echo "エラー: ${dir}/*/Cargo.toml が 1 件も見つかりません" >&2
            return 1
        fi
    done
    expected="$(printf '%s' "${versions}" | cut -d' ' -f1 | sort -u)"
    if [ "$(printf '%s\n' "${expected}" | wc -l)" -ne 1 ]; then
        echo "エラー: テンプレート・サンプル間で fandhe-backend-* 依存の版が揃っていません:" >&2
        printf '%s' "${versions}" | sed 's/^/  /' >&2
        return 1
    fi

    if [ ! -f "${readme}" ]; then
        echo "エラー: ${readme} が見つかりません" >&2
        return 1
    fi
    found="$(grep -oE 'version = "[^"]*"' "${readme}" | sed -E 's/^version = "(.*)"$/\1/' | sort -u || true)"
    if [ -z "${found}" ]; then
        echo "エラー: ${readme} に版の記載（version = \"...\"）が見つかりません（書式ドリフト）" >&2
        return 1
    fi
    while IFS= read -r version; do
        if [ "${version}" != "${expected}" ]; then
            echo "エラー: ${readme} の版 ${version} がテンプレート・サンプルの Cargo.toml の版 ${expected} と一致しません" >&2
            status=1
        fi
    done <<<"${found}"
    [ "${status}" -eq 0 ] || return 1
    echo "一致: ${expected}"
}

# templates/* の各ディレクトリに空でない AGENTS.md があるかを確かめる（examples/* は対象外）。
check_agents_md() {
    local dir file count=0 status=0
    echo "== stage 0: AGENTS.md の検査（templates/*/AGENTS.md） =="
    for dir in templates/*/; do
        [ -d "${dir}" ] || continue
        count=$((count + 1))
        file="${dir}AGENTS.md"
        if [ ! -f "${file}" ]; then
            echo "エラー: ${file} が見つかりません（テンプレートに同梱する）" >&2
            status=1
        elif ! grep -q '[^[:space:]]' "${file}"; then
            echo "エラー: ${file} が空です" >&2
            status=1
        fi
    done
    if [ "${count}" -eq 0 ]; then
        echo "エラー: templates/ にディレクトリが 1 件も見つかりません" >&2
        return 1
    fi
    [ "${status}" -eq 0 ] || return 1
    echo "AGENTS.md: ${count} 件"
}

check_versions || exit 1
check_agents_md || exit 1
if [ "${VERSIONS_ONLY}" = true ]; then
    exit 0
fi

# --------------------------------------------------
# 前提ツールの存在検査（自動インストールしない。dep-audit.sh と同一方針）
# --------------------------------------------------
check_command() {
    local cmd="$1"
    local install_hint="$2"
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "エラー: ${cmd} が見つかりません。次のコマンドで導入してください:" >&2
        echo "  ${install_hint}" >&2
        exit 1
    fi
}

check_command "cargo" "rustup（https://rustup.rs/）でツールチェーンを導入してください"

# --------------------------------------------------
# stage 1: 対象クレートの自動検出
#
# templates/・examples/ 直下の Cargo.toml を走査する（列挙ハードコードなし。
# 今後 examples/with-* が増えても本スクリプト・workflow の変更は不要）。
# 0 件検出はディレクトリ構成ドリフトの兆候として fail-closed で異常終了する。
# --------------------------------------------------
echo "== stage 1: 対象クレートの検出（templates/*/Cargo.toml・examples/*/Cargo.toml） =="

crate_dirs=()
for manifest in templates/*/Cargo.toml examples/*/Cargo.toml; do
    if [ -f "${manifest}" ]; then
        crate_dirs+=("$(dirname "${manifest}")")
    fi
done

if [ "${#crate_dirs[@]}" -eq 0 ]; then
    echo "エラー: 対象クレートが 1 件も検出できませんでした（templates/*/Cargo.toml・examples/*/Cargo.toml）" >&2
    exit 1
fi

echo "検出: ${#crate_dirs[@]} クレート"
for crate_dir in "${crate_dirs[@]}"; do
    echo "  - ${crate_dir}"
done

# --------------------------------------------------
# stage 2: 一時ディレクトリへのコピー + path 依存の除去
#
# 各クレートの Cargo.toml は複数行インラインテーブル形式で
#   fandhe-backend-core = { version = "<公開版>", path = "../../crates/core", features = [
#   fandhe-backend-http = { version = "<公開版>", path = "../../crates/http" }
# のように `, path = "../../crates/..."` を version と同一行に併記する
# （templates/app/Cargo.toml 冒頭コメント参照）。この `, path = ...` 部分のみを
# sed で除去し、crates.io の version 指定だけを残す。
# --------------------------------------------------
WORKDIR="$(mktemp -d)"
trap 'rm -rf "${WORKDIR}"' EXIT

echo "== stage 2: 一時コピー + path 依存の除去（作業先: ${WORKDIR}） =="

# クレートごとのコピー先（WORKDIR 配下）。crate_dirs と同一インデックスで対応する。
copy_dirs=()

for crate_dir in "${crate_dirs[@]}"; do
    # コピー先はパス区切りを `-` に潰した一意な名前にする（templates-app 等）。
    copy_dir="${WORKDIR}/${crate_dir//\//-}"
    mkdir -p "${copy_dir}"
    cp -R "${crate_dir}/." "${copy_dir}/"
    # ローカルビルドの成果物はコピー対象外（crates.io 解決だけで検証するため、
    # 既存 target/ の残骸がビルド結果へ影響しないよう除去する）。
    rm -rf "${copy_dir}/target"
    # 一時コピーはリポジトリ外にあり root の rust-toolchain.toml のピンが効かない。
    # `--default-toolchain none` の新規 runner では toolchain 未選択で cargo が失敗
    # するため、ピンごと同梱して repo と同一ツールチェーンで検証する。
    cp "${REPO_ROOT}/rust-toolchain.toml" "${copy_dir}/"

    manifest="${copy_dir}/Cargo.toml"

    # fail-closed ガード 1: 除去対象（コメント行以外の `, path = "../../crates/..."`）
    # が 0 件なら、Cargo.toml の書式が前提からドリフトしており sed が空振りする。
    # 検証をすり抜けさせず異常終了する。
    path_count="$(grep -cE '^[^#]*, path = "\.\./\.\./crates/' "${manifest}" || true)"
    if [ "${path_count}" -eq 0 ]; then
        echo "エラー: ${crate_dir}/Cargo.toml に除去対象の path 指定（, path = \"../../crates/...\"）が見つかりません（書式ドリフト）" >&2
        exit 1
    fi

    # コメント行（`path` の案内文を含む）は変更せず、依存行の `, path = "..."` のみ除去する。
    sed '/^[[:space:]]*#/!s|, path = "\.\./\.\./crates/[^"]*"||g' "${manifest}" > "${manifest}.tmp"
    mv "${manifest}.tmp" "${manifest}"

    # fail-closed ガード 2: 除去後にコメント行以外へ `path =` 指定が残っていれば
    # 除去漏れ（ローカル実装への参照が残ったままの検証は無意味）として異常終了する。
    if grep -qE '^[^#]*path[[:space:]]*=' "${manifest}"; then
        echo "エラー: ${crate_dir}/Cargo.toml の path 除去後に path 指定が残存しています:" >&2
        grep -nE '^[^#]*path[[:space:]]*=' "${manifest}" >&2
        exit 1
    fi

    echo "path 除去: ${crate_dir}（${path_count} 件） -> ${copy_dir}"
    copy_dirs+=("${copy_dir}")
done

# --------------------------------------------------
# stage 3: crates.io 解決のみで cargo build / cargo test
#
# コピー側には path 指定が残っていないため、fandhe-backend-* 依存はすべて
# crates.io 公開版から解決される。公開版に存在しない API・feature を
# 参照していれば、ここで非 0 終了する。1 件の FAIL で即座に打ち切らず全クレートを
# 検証し、最後に集計して判定する。
# --------------------------------------------------
echo "== stage 3: crates.io 依存のみで cargo build / cargo test =="

pass_crates=()
fail_crates=()
skip_crates=()

for i in "${!crate_dirs[@]}"; do
    crate_dir="${crate_dirs[${i}]}"
    copy_dir="${copy_dirs[${i}]}"

    skip_marker="${crate_dir}/.standalone-crates-io-skip"
    if [ -f "${skip_marker}" ]; then
        # fail-closed ガード 3: 理由なしの SKIP は許さない（黙って穴を空けない）。
        skip_reason="$(tr -d '[:space:]' < "${skip_marker}")"
        if [ -z "${skip_reason}" ]; then
            echo "エラー: ${skip_marker} が空です。SKIP する理由を 1 行以上書いてください" >&2
            exit 1
        fi
        skip_reason_display="$(head -n 1 "${skip_marker}")"
        skip_crates+=("${crate_dir}（${skip_reason_display}）")
        echo "SKIP: ${crate_dir}（${skip_reason_display}）"
        continue
    fi

    echo "==> ${crate_dir}: cargo build"
    if (cd "${copy_dir}" && cargo build) \
        && { echo "==> ${crate_dir}: cargo test"; (cd "${copy_dir}" && cargo test); }; then
        pass_crates+=("${crate_dir}")
    else
        fail_crates+=("${crate_dir}")
        echo "FAIL: ${crate_dir}（crates.io 公開版のみでは build/test が通らない）" >&2
    fi
done

# --------------------------------------------------
# 集計（1 件でも FAIL があれば exit 1、フェイルクローズ）
# --------------------------------------------------
echo "== 集計: PASS ${#pass_crates[@]} / SKIP ${#skip_crates[@]} / FAIL ${#fail_crates[@]} / 全 ${#crate_dirs[@]} クレート =="
for crate_dir in "${pass_crates[@]}"; do
    echo "  PASS: ${crate_dir}"
done
for crate_dir in "${skip_crates[@]}"; do
    echo "  SKIP: ${crate_dir}"
done
for crate_dir in "${fail_crates[@]}"; do
    echo "  FAIL: ${crate_dir}"
done

if [ "${#fail_crates[@]}" -ne 0 ]; then
    echo "standalone-crates-io-check.sh: ${#fail_crates[@]} クレートが crates.io 公開版のみでビルド・テストできませんでした" >&2
    exit 1
fi

# fail-closed ガード 4: 全クレートが SKIP され PASS が 0 件なら、この検証は
# 実質何も検証していない（vacuous green）。ディレクトリ構成ドリフトの検出
# （ガード「検出 0 件」）と同じ理由で異常終了する。
if [ "${#pass_crates[@]}" -eq 0 ]; then
    echo "エラー: 全 ${#crate_dirs[@]} クレートが SKIP され、build/test が 1 件も実行されませんでした" >&2
    exit 1
fi

echo "standalone-crates-io-check.sh: 全クレートが crates.io 公開版のみでビルド・テストできました（SKIP ${#skip_crates[@]} 件を除く）"

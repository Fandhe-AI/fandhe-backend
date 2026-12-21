#!/usr/bin/env bash
# build-arms.sh: S3 の腕（base と各スパイク）を同じ書き出し先で順にビルドし、検査して manifest.json にまとめる。
# - 使い方: build-arms.sh arm <名前> [--stage prepare|build|test|all] --out DIR
#           build-arms.sh finalize --out DIR
#           build-arms.sh list
# - 腕の定義は arms.tsv。BASE は ../derived-flags/BASE。パッチは BASE の crates/ にだけ当てる（実リポジトリは変更しない）
# - 全腕を同じ絶対パス（DIR/work）で作り直し、target も木の中に置く（配置差・古い成果物の流用を避ける）
# - 腕の検査: AC18（extension_matrix 4 構成）・limits_golden・golden と違う値の上限 setter が無いこと（setter-check）・--print-limits の一致
# - 終了コード: 0 成功 / 1 検査・ビルド失敗 / 2 使い方・前提の誤り
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ZT="$(cd "${HERE}/.." && pwd)"
REPO="$(git -C "${HERE}" rev-parse --show-toplevel)"
ARMS_TSV="${HERE}/arms.tsv"
# shellcheck source=../../../lib/safe-out.sh
source "${HERE}/../../../lib/safe-out.sh"
# shellcheck source=lock-check.sh
source "${HERE}/lock-check.sh"
PKG=(-p fandhe-backend-core)

die() { echo "build-arms.sh: $1" >&2; exit "${2:-2}"; }
# 書き込み対象（ファイル・ディレクトリ）の経路に symlink が無いことを確かめる。書き込みの直前に必ず通す。
guard() { safe_out_path "$1" "出力先 ${1##*/}" || die "出力先の検査に失敗: $1" 1; }
gmkdir() { safe_mkdir "$1" "出力先 ${1##*/}" || die "出力先の作成・検査に失敗: $1" 1; }
sha_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

CMD="${1:-}"; [ "$#" -gt 0 ] && shift
ARM="" STAGE=all OUT=""
if [ "${CMD}" = arm ]; then ARM="${1:-}"; [ "$#" -gt 0 ] && shift; fi
while [ "$#" -gt 0 ]; do
    case "$1" in
        --stage) [ "$#" -ge 2 ] || die "--stage に値が必要"; STAGE="$2"; shift 2 ;;
        --out) [ "$#" -ge 2 ] || die "--out に値が必要"; OUT="$2"; shift 2 ;;
        *) die "不明な引数: $1" ;;
    esac
done

arm_names() { awk -F'\t' '!/^#/ && NF >= 2 { print $1 }' "${ARMS_TSV}"; }
arm_field() { awk -F'\t' -v a="$1" -v n="$2" '!/^#/ && $1 == a { print $n }' "${ARMS_TSV}"; }

if [ "${CMD}" = list ]; then arm_names; exit 0; fi
[ "${CMD}" = arm ] || [ "${CMD}" = finalize ] || die "usage: build-arms.sh <arm NAME|finalize|list> --out DIR"
[ -n "${OUT}" ] || die "--out が必要"
case "${OUT}" in /*) ;; *) die "--out は絶対パスで指定する" ;; esac
case "${OUT}" in *..*) die "--out に .. を含められない" ;; esac
gmkdir "${OUT}"
WORK="${OUT}/work"
gmkdir "${OUT}/arms"; gmkdir "${OUT}/bin"
safe_out_tree "${OUT}/arms" "OUT/arms" && safe_out_tree "${OUT}/bin" "OUT/bin" || die "出力先配下に symlink がある" 1
guard "${OUT}/manifest.json"; guard "${OUT}/manifest.json.base"

base="$(tr -d '[:space:]' <"${ZT}/derived-flags/BASE")"
[[ "${base}" =~ ^[0-9a-f]{40}$ ]] || die "BASE が 40 桁の SHA でない"
git -C "${REPO}" cat-file -e "${base}^{commit}" 2>/dev/null || die "BASE コミットがローカルに無い。git fetch origin を実行する"

frag() { printf '%s/arms/%s.json' "${OUT}" "$1"; }
merge_frag() { # <arm> <jq 式> [jq 引数...]: 腕の断片 JSON へ上書き統合する
    local arm="$1" expr="$2"; shift 2
    local f; f="$(frag "${arm}")"
    guard "${f}"; guard "${f}.tmp"
    [ -f "${f}" ] || echo '{}' >"${f}"
    jq "$@" "${expr}" "${f}" >"${f}.tmp" && mv "${f}.tmp" "${f}"
}

# パッチが触るのは BASE の crates/ 配下だけ。".." と範囲外は拒否する（fail-closed）。
patch_paths_ok() {
    local p f
    for p in "$@"; do
        [ -f "${p}" ] || die "パッチが無い: ${p}"
        while IFS= read -r f; do
            case "${f}" in
                /dev/null) ;;
                *..*) die "パッチのパスに .. を含む: ${f}" 1 ;;
                crates/*) ;;
                *) die "パッチが crates/ の外を触る: ${f}" 1 ;;
            esac
        done < <(grep -E '^(\+\+\+|---) ' "${p}" | sed -E 's#^(\+\+\+|---) ##; s#\t.*$##; s#^[ab]/##')
    done
}

in_tree() { (cd "${WORK}" && CARGO_TARGET_DIR="${WORK}/target" "$@"); }

stage_prepare() { # <arm> <patch...>
    local arm="$1"; shift
    if [ -e "${WORK}" ] && [ -n "$(ls -A "${WORK}" 2>/dev/null)" ] && [ ! -f "${WORK}/.s3-arm" ]; then
        die "目印の無い空でない ${WORK} は消さない" 1
    fi
    guard "${WORK}"
    rm -rf "${WORK}"; gmkdir "${WORK}"
    guard "${WORK}/.s3-arm"
    echo "${arm}" >"${WORK}/.s3-arm"
    git -C "${REPO}" archive "${base}" | tar -x -C "${WORK}"
    # M5 のハーネス（benches/reject）は計測の道具で、腕の比較対象ではない。BASE の木のものを使うと
    # ハーネスの変更（#1202 の accept ループを worker に載せる変更など）が腕のバイナリに入らない。
    # ハーネスの commit（HEAD）の benches/reject で置き換え、その tree の id を断片に記録する。
    local harness reject_tree
    harness="$(git -C "${REPO}" rev-parse HEAD)" || die "ハーネスの commit を読めない" 1
    reject_tree="$(git -C "${REPO}" rev-parse "${harness}:benches/reject")" || die "ハーネスの commit に benches/reject が無い" 1
    guard "${WORK}/benches/reject"
    rm -rf "${WORK}/benches/reject"
    git -C "${REPO}" archive "${harness}" benches/reject | tar -x -C "${WORK}" || die "ハーネスの benches/reject を展開できない" 1
    # 新しい計測機は registry のキャッシュが空で、後段の `cargo metadata --offline` が解決に失敗する。
    # パッチを当てる前の BASE の Cargo.lock（--locked）どおりに依存を先に取得しておく（#1107。空の CARGO_HOME で再現）。
    in_tree cargo fetch --locked >/dev/null || die "BASE の依存を取得できない（cargo fetch --locked）" 1
    local p pj=()
    if [ "$#" -gt 0 ]; then patch_paths_ok "$@"; fi
    for p in "$@"; do
        patch -p1 -s --dry-run -d "${WORK}" <"${p}" || die "パッチが当たらない: ${p##*/}（BASE を更新するならパッチを作り直す。手で直さない）" 1
        patch -p1 -s -d "${WORK}" <"${p}"
        pj+=("$(jq -n --arg n "${p##*/}" --arg s "$(sha_of "${p}")" '{name: $n, sha256: $s}')")
    done
    # 依存を足すパッチは Cargo.lock の更新が要る。オフラインで更新し、行の削除がない（追記のみ）ことを確かめる。
    guard "${WORK}/Cargo.lock"; guard "${WORK}/Cargo.lock.orig"
    cp "${WORK}/Cargo.lock" "${WORK}/Cargo.lock.orig"
    in_tree cargo metadata --offline --format-version 1 >/dev/null || die "Cargo.lock をオフラインで更新できない" 1
    local lrc=0
    lock_is_append_only "${WORK}/Cargo.lock.orig" "${WORK}/Cargo.lock" || lrc=$?
    case "${lrc}" in
        0) ;;
        1) die "Cargo.lock の更新が追記のみでない（削除・置換がある）" 1 ;;
        *) die "Cargo.lock の差分を検査できない" 1 ;;
    esac
    rm -f "${WORK}/Cargo.lock.orig"
    local patches_json="[]"
    if [ "${#pj[@]}" -gt 0 ]; then patches_json="$(printf '%s\n' "${pj[@]}" | jq -s .)"; fi
    guard "$(frag "${arm}")"
    echo '{}' >"$(frag "${arm}")"
    merge_frag "${arm}" '.patches = $p | .lock_sha256 = $l | .reject_src = {commit: $hc, tree: $rt}' --argjson p "${patches_json}" \
        --arg l "$(sha_of "${WORK}/Cargo.lock")" --arg hc "${harness}" --arg rt "${reject_tree}"
    echo "prepare OK: ${arm}" >&2
}

require_tree() { [ -f "${WORK}/.s3-arm" ] && [ "$(cat "${WORK}/.s3-arm")" = "$1" ] || die "work が ${1} の木でない（先に --stage prepare）" 1; }

stage_build() { # <arm>
    local arm="$1"
    require_tree "${arm}"
    in_tree cargo build --release --locked "${PKG[@]}" --example core-bench
    (cd "${WORK}/benches/reject" && CARGO_TARGET_DIR="${WORK}/target-reject" cargo build --release --locked)
    gmkdir "${OUT}/bin/${arm}"
    guard "${OUT}/bin/${arm}/core-bench"; guard "${OUT}/bin/${arm}/reject-server"; guard "${OUT}/bin/${arm}/reject-load"
    cp "${WORK}/target/release/examples/core-bench" "${OUT}/bin/${arm}/core-bench"
    cp "${WORK}/target-reject/release/reject-server" "${OUT}/bin/${arm}/reject-server"
    cp "${WORK}/target-reject/release/reject-load" "${OUT}/bin/${arm}/reject-load"
    local triple; triple="$(rustc -vV | awk '/^host:/{print $2}')"
    # core-bench は木の [profile.release]（未指定キーは cargo 既定: codegen-units=16・opt-level=3・panic=unwind）で
    # ビルドされる。reject-server は benches/reject の別 profile（lto=fat・codegen-units=1）。結果 JSON の
    # targets[].build は計測対象の core-bench 側の実条件を写す。
    local prof; prof="$(awk '/^\[/ { in_r = ($0 == "[profile.release]"); next } in_r && /^[a-z-]+ *=/ { gsub(/[ "]/, ""); split($0, kv, "="); printf "%s\t%s\n", kv[1], kv[2] }' "${WORK}/Cargo.toml" \
        | jq -R -s 'split("\n") | map(select(length > 0) | split("\t") | {key: .[0], value: .[1]}) | from_entries
                    | {lto: (if .lto == "true" then "fat" elif .lto == "false" or .lto == null then "thin-local" else .lto end),
                       codegen_units: (.["codegen-units"] // "16" | tonumber), opt_level: (.["opt-level"] // "3"), panic: (.panic // "unwind")}')"
    merge_frag "${arm}" '.core_bench_sha256 = $a | .reject_server_sha256 = $b | .reject_load_sha256 = $c | .build = ($p + {rustflags: $rf, target_triple: $t})' \
        --argjson p "${prof}" \
        --arg a "$(sha_of "${OUT}/bin/${arm}/core-bench")" --arg b "$(sha_of "${OUT}/bin/${arm}/reject-server")" \
        --arg c "$(sha_of "${OUT}/bin/${arm}/reject-load")" --arg rf "${RUSTFLAGS:-}" --arg t "${triple}"
    # 成果物を作り直したので、以前の検査結果（AC18・設定ダンプ・検査した成果物のハッシュ）は無効。消す。
    merge_frag "${arm}" 'del(.ac18, .config_dump, .tested)'
    echo "build OK: ${arm}" >&2
}

stage_test() { # <arm>
    local arm="$1" f st=pass cfgs=()
    require_tree "${arm}"
    for f in "" cors compression cors,compression; do
        if in_tree cargo test --locked "${PKG[@]}" --features "${f}" --test extension_matrix; then cfgs+=("pass:${f:-none}"); else cfgs+=("fail:${f:-none}"); st=fail; fi
    done
    merge_frag "${arm}" '.ac18 = {status: $s, configs: $c}' --arg s "${st}" --argjson c "$(printf '%s\n' "${cfgs[@]}" | jq -R . | jq -s .)"
    # 設定ダンプ: golden テスト・setter（golden と違う値の呼び出しが無い）・--print-limits の一致を合わせて matched とする。
    local golden="${WORK}/crates/core/tests/golden/limits.golden" gt=pass setter=none pl=matched
    in_tree cargo test --locked "${PKG[@]}" --test limits_golden || gt=fail
    # 上限 setter の判定はハーネス側（setter-check）に一本化する。検査する木の golden を基準にし、0=無し/既定値、1=不一致あり、他=異常。
    local src_rc=0
    python3 -I "${REPO}/benches/lib/baseline_2host.py" setter-check --golden "${golden}" \
        "${WORK}/crates/core/examples/core-bench.rs" "${WORK}/benches/reject/src" || src_rc=$?
    case "${src_rc}" in 0) ;; 1) setter=found ;; *) die "setter-check が異常終了（rc=${src_rc}）" ;; esac
    local bin="${OUT}/bin/${arm}/reject-server" out
    if [ -x "${bin}" ] && out="$("${bin}" --print-limits 2>/dev/null)"; then
        for k in max_body_bytes max_header_bytes max_header_count; do
            want="$(awk -F' = ' -v k="${k}" '$1 == k { print $2 }' "${golden}")"
            have="$(jq -r --arg k "${k}" '.[$k] // empty' <<<"${out}")"
            [ -n "${want}" ] && [ "${want}" = "${have}" ] || pl=mismatched
        done
    else
        pl=mismatched
    fi
    local status=matched
    [ "${gt}" = pass ] && [ "${setter}" = none ] && [ "${pl}" = matched ] || status=mismatched
    local limits; limits="$(awk -F' = ' '/^[a-z_]+ = / { printf "%s\t%s\n", $1, $2 }' "${golden}" \
        | jq -R -s 'split("\n") | map(select(length > 0) | split("\t") | {key: .[0], value: (.[1] | if . == "true" then true elif . == "false" then false else tonumber end)}) | from_entries')"
    merge_frag "${arm}" '.config_dump = {status: $s, golden_test: $gt, setter_calls: $st, print_limits: $pl, golden_sha256: $gs, limits: $lim}' \
        --arg s "${status}" --arg gt "${gt}" --arg st "${setter}" --arg pl "${pl}" --arg gs "$(sha_of "${golden}")" --argjson lim "${limits}"
    # 検査した成果物のハッシュを記録する（finalize と解析が現在の成果物と照合する）。
    merge_frag "${arm}" '.tested = {core_bench_sha256: $a, reject_server_sha256: $b}' \
        --arg a "$(sha_of "${OUT}/bin/${arm}/core-bench")" --arg b "$(sha_of "${OUT}/bin/${arm}/reject-server")"
    echo "test: ${arm} ac18=${st} config_dump=${status}" >&2
    [ "${st}" = pass ] && [ "${status}" = matched ] || die "${arm} の検査に失敗（ac18=${st}, config_dump=${status}）" 1
}

if [ "${CMD}" = arm ]; then
    [[ "${ARM}" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || die "腕名が不正: ${ARM}"
    grep -qx "${ARM}" <<<"$(arm_names)" || die "arms.tsv に無い腕: ${ARM}"
    spec="$(arm_field "${ARM}" 2)"
    case "${spec}" in "@copy:"*) die "${ARM} は ${spec#@copy:} のコピー。finalize で作る" ;; esac
    patches=()
    if [ "${spec}" != "-" ]; then
        for p in ${spec//,/ }; do patches+=("${ZT}/${p}"); done
    fi
    case "${STAGE}" in
        prepare) stage_prepare "${ARM}" "${patches[@]+"${patches[@]}"}" ;;
        build) stage_build "${ARM}" ;;
        test) stage_test "${ARM}" ;;
        all) stage_prepare "${ARM}" "${patches[@]+"${patches[@]}"}"; stage_build "${ARM}"; stage_test "${ARM}" ;;
        *) die "--stage は prepare|build|test|all" ;;
    esac
    exit 0
fi

# finalize: 断片から manifest.json を作る。base-aa は base のコピー（sha256 一致を表明）。
order=()
while IFS= read -r a; do order+=("${a}"); done < <(arm_names)
for a in "${order[@]}"; do
    spec="$(arm_field "${a}" 2)"
    case "${spec}" in
        "@copy:"*)
            src="${spec#@copy:}"
            [ -f "$(frag "${src}")" ] || die "${src} の断片が無い"
            gmkdir "${OUT}/bin/${a}"
            guard "${OUT}/bin/${a}/core-bench"; guard "${OUT}/bin/${a}/reject-server"; guard "$(frag "${a}")"
            cp "${OUT}/bin/${src}/core-bench" "${OUT}/bin/${a}/core-bench"
            cp "${OUT}/bin/${src}/reject-server" "${OUT}/bin/${a}/reject-server"
            jq --arg s "${src}" '.copy_of = $s' "$(frag "${src}")" >"$(frag "${a}")" ;;
        *) [ -f "$(frag "${a}")" ] && [ -x "${OUT}/bin/${a}/core-bench" ] || die "${a} が未ビルド（arm ${a} を先に実行）"
           # 検査済みの腕は、検査した成果物と現在の成果物が同一であること（古い検査結果を使い続けない）。
           if [ "$(jq -r 'has("tested")' "$(frag "${a}")")" = true ]; then
               [ "$(jq -r '.tested.core_bench_sha256 // empty' "$(frag "${a}")")" = "$(sha_of "${OUT}/bin/${a}/core-bench")" ] \
                   && [ "$(jq -r '.tested.reject_server_sha256 // empty' "$(frag "${a}")")" = "$(sha_of "${OUT}/bin/${a}/reject-server")" ] \
                   || die "${a} は検査後に成果物が変わっている（arm ${a} --stage test を再実行）" 1
           fi ;;
    esac
done
[ "$(sha_of "${OUT}/bin/base/core-bench")" = "$(sha_of "${OUT}/bin/base-aa/core-bench")" ] || die "base と base-aa が同一でない" 1
# 全腕の M5 のハーネス（benches/reject）が同じ tree であること（腕の間でハーネスが混ざらない）。
rs_frags=()
for a in $(arm_names); do rs_frags+=("$(frag "${a}")"); done
jq -se '[.[].reject_src] | (unique | length) == 1 and ((.[0].tree // "") | test("^[0-9a-f]{40}$"))' "${rs_frags[@]}" >/dev/null 2>&1 \
    || die "腕の間で benches/reject の出どころ（reject_src）が無いか一致しない（arm を作り直す）" 1
guard "${OUT}/bin/reject-load"
cp "${OUT}/bin/base/reject-load" "${OUT}/bin/reject-load"
frags=()
for a in "${order[@]}"; do frags+=("$(frag "${a}")"); done
ver="$(awk -F'"' '/^version *=/{print $2; exit}' "${WORK}/Cargo.toml" 2>/dev/null || true)"
[ -n "${ver}" ] || ver="$(git -C "${REPO}" show "${base}:Cargo.toml" | awk -F'"' '/^version *=/{print $2; exit}')"
jq -n --arg base "${base}" --arg ver "${ver}" --arg rl "$(sha_of "${OUT}/bin/reject-load")" --arg lock "$(jq -r '.lock_sha256' "$(frag base)")" \
    --args '{schema: "s3-arms/v1", base: $base, version: $ver, reject_load_sha256: $rl, lock_sha256: $lock,
             arm_order: $ARGS.positional, arms: {}}' "${order[@]}" >"${OUT}/manifest.json.base"
arms_json="{}"
for a in "${order[@]}"; do
    arms_json="$(jq --arg a "${a}" --slurpfile f "$(frag "${a}")" '.[$a] = $f[0]' <<<"${arms_json}")"
done
jq --argjson arms "${arms_json}" '.arms = $arms' "${OUT}/manifest.json.base" >"${OUT}/manifest.json"
rm -f "${OUT}/manifest.json.base"
echo "manifest: ${OUT}/manifest.json" >&2

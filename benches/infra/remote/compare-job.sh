#!/usr/bin/env bash
# 使い捨て VM 上でのみ実行する bench-compare の本体（手元の機械では実行しない。イシュー #1171）。
# 使い方: compare-job.sh   （~/fandhe-backend で、環境変数 RUNS / DURATION / CONNECTIONS / COMPARE_ONLY を受ける）
# 流れ: oha 導入 -> build-compare.sh（全対象を同一プロファイルでビルド）-> bench-compare.sh -> env-manifest ->
#       ~/compare-out.tar へ梱包。対象の NAME=BIN は build-profile.json から導出する（直書きしない）。
set -euo pipefail

OHA_VERSION="1.15.0" # #1091 の 2 台計測と同じ版
OUT="$HOME/compare-out"
rm -rf "$OUT" "$HOME/compare-out.tar"
mkdir -p "$OUT/results"

# shellcheck disable=SC1091
source "$HOME/.cargo/env"
if [[ "$(oha --version 2>/dev/null || true)" != "oha ${OHA_VERSION}" ]]; then
  cargo install --locked oha --version "${OHA_VERSION}" --force
fi
[[ "$(oha --version)" == "oha ${OHA_VERSION}" ]] || { echo "oha ${OHA_VERSION} を導入できません" >&2; exit 1; }

bash benches/build-compare.sh --out "$OUT/build-profile.json"

# 表示名への対応。未知のバイナリは接尾辞 -ref を外した名前にする（NAME は英数字・'.'・'_'・'-' のみ）。
# 先頭（axum）が比率の基準。COMPARE_ONLY（空白区切り）指定時はその名前だけを残す（smoke 用）。
display_name() {
  case "$1" in
    axum-ref) echo axum ;;
    core-bench) echo fandhe-backend ;;
    actix-ref) echo actix-web ;;
    rocket-ref) echo rocket ;;
    *) echo "${1%-ref}" ;;
  esac
}
pairs=()
while IFS=$'\t' read -r bname bpath; do
  name="$(display_name "$bname")"
  if [[ -n "${COMPARE_ONLY:-}" && " ${COMPARE_ONLY} " != *" ${name} "* ]]; then continue; fi
  [[ "$bpath" == */* ]] || { echo "バイナリのパスが相対パスではありません: ${bname}" >&2; exit 1; }
  pairs+=("${name}=${bpath}")
done < <(jq -r '.binaries | sort_by(.name != "axum-ref") | .[] | [.name, .path] | @tsv' "$OUT/build-profile.json")
((${#pairs[@]} >= 2)) || { echo "比較対象が 2 つ未満です" >&2; exit 1; }
printf '%s\n' "${pairs[@]%%=*}" >"$OUT/targets.txt"

# 計測条件を残す（プロジェクト・ホスト・IP は含めない）
jq -n --arg oha "$(oha --version)" --arg runs "${RUNS:-5}" --arg dur "${DURATION:-15s}" --arg con "${CONNECTIONS:-128}" \
  --arg cmd "bench-compare.sh" --arg kernel "$(uname -sr)" --argjson nproc "$(nproc)" \
  --argjson targets "$(jq -R . "$OUT/targets.txt" | jq -s .)" \
  '{oha:$oha, runs:$runs, duration:$dur, connections:$con, script:$cmd, kernel:$kernel, nproc:$nproc, targets:$targets, placement:"server と oha を同一 VM に同居"}' \
  >"$OUT/job-config.json"

BUILD_PROFILE_JSON="$OUT/build-profile.json" RESULT_DIR="$OUT/results" REPORT_MD="$OUT/compare.md" \
  bash benches/bench-compare.sh "${pairs[@]}"

bash benches/lib/env-manifest.sh >"$OUT/env-manifest.json"

tar -C "$HOME" -cf "$HOME/compare-out.tar" compare-out
echo "compare-job 完了: $(find "$OUT/results" -type f | wc -l) ファイル"

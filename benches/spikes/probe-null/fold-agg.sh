#!/usr/bin/env bash
# folded（`period<TAB>stack`、perf-fold.awk の出力）を同じスタックで period を合計して畳み、gzip で書く（イシュー #1178）。
# 使い方: fold-agg.sh <in.txt> <out.gz>
# - 分類（classify-l1.sh）と date の按分（profile-l1.sh の date_frac）は period の合計しか使わないため、畳んでも結果は変わらない。
# - 出力はスタックの辞書順で、gzip の時刻を埋めない（-n）ため、同じ入力からは同じバイト列になる。
# - period の合計が畳む前後で一致しなければ失敗し、出力を残さない。
set -euo pipefail
in="${1:?入力の folded を指定してください}"
out="${2:?出力（.gz）を指定してください}"
[ -f "${in}" ] || { echo "エラー: 入力がありません" >&2; exit 1; }
tmp="${out}.tmp.$$"
trap 'rm -f "${tmp}"' EXIT
LC_ALL=C awk -F'\t' '{ s[$2] += $1 } END { for (k in s) printf "%.0f\t%s\n", s[k], k }' "${in}" |
    LC_ALL=C sort -t "$(printf '\t')" -k2 | gzip -9n >"${tmp}"
a="$(LC_ALL=C awk -F'\t' '{ t += $1 } END { printf "%.0f", t }' "${in}")"
b="$(gzip -dc "${tmp}" | LC_ALL=C awk -F'\t' '{ t += $1 } END { printf "%.0f", t }')"
[ "${a}" = "${b}" ] || { echo "エラー: 畳む前後で period の合計が一致しません" >&2; exit 1; }
mv "${tmp}" "${out}"
trap - EXIT

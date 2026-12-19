#!/usr/bin/env bash
# 畳んだスタック（perf-fold.awk の出力）を l1-buckets.tsv で項目別に集計する（イシュー #1101）。
# 使い方: classify-l1.sh [--buckets <tsv>] [--vdso-date-frac <0..1>] <folded.txt>
#   標準出力に JSON を出す。項目は名前順、top は period の降順・同値は名前順（awk の実装で並びが変わらないようにする）。
#   {total, buckets:{項目:{period,share,top:[{sym,period}]}}, vdso_unresolved}
#   --vdso-date-frac: 葉が vDSO の clock_gettime で呼び出し元を復元できなかったサンプルを
#   date と time へ割り振る割合（別 run の frame pointer 採取から求める）。既定 0（全て time）。
# 前提: awk（POSIX）と jq。規則は引数のファイルのみから読み、外部入力を規則にしない。
set -euo pipefail

SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUCKETS="${SELF_DIR}/l1-buckets.tsv"
FRAC="0"
INPUT=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --buckets) BUCKETS="${2:?--buckets に値が必要です}"; shift ;;
        --vdso-date-frac) FRAC="${2:?--vdso-date-frac に値が必要です}"; shift ;;
        -h | --help) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "エラー: 不明な引数 $1" >&2; exit 1 ;;
        *) INPUT="$1" ;;
    esac
    shift
done
[ -n "${INPUT}" ] && [ -f "${INPUT}" ] || { echo "エラー: 入力ファイルがありません" >&2; exit 1; }
[ -f "${BUCKETS}" ] || { echo "エラー: 規則ファイルがありません" >&2; exit 1; }
if ! [[ "${FRAC}" =~ ^(0(\.[0-9]+)?|1(\.0+)?)$ ]]; then
    echo "エラー: --vdso-date-frac は 0 以上 1 以下の数" >&2; exit 1
fi

awk -F'\t' -v rules="${BUCKETS}" -v frac="${FRAC}" '
BEGIN {
    nr = 0
    while ((getline line < rules) > 0) {
        if (line ~ /^#/ || line == "") continue
        split(line, f, "\t")
        nr++; rb[nr] = f[1]; rx[nr] = f[2]
        if (rx[nr] ~ /^@full:/) { rfull[nr] = 1; sub(/^@full:/, "", rx[nr]) }
    }
    close(rules)
}
# ジェネリクス引数（`Foo<...>`）を除いた照合用の名前。型引数に含まれる別 crate の語で
# 誤分類しないため。turbofish（`f::<T>`）の型引数も除く。型の情報が要る規則だけ `@full:` で
# 原文に対して照合する（`<T as Trait>::m` の先頭の型修飾は残す）。
function bare(frame,   s, p) {
    s = frame
    while (s ~ /[A-Za-z0-9_>:]<[^<>]*>/) {
        match(s, /[A-Za-z0-9_>:]<[^<>]*>/)
        s = substr(s, 1, RSTART) substr(s, RSTART + RLENGTH)
    }
    return s
}
function bucket_of(frame,   i, b) {
    b = bare(frame)
    for (i = 1; i <= nr; i++) if ((rfull[i] ? frame : b) ~ rx[i]) return rb[i]
    return ""
}
function strip(frame,   s, t) {   # 表示用: 行番号とジェネリクスを落とす
    s = frame; sub(/\|[^|]*$/, "", s)
    t = bare(s)
    # `<T as Trait>::method` は型修飾を落としてメソッド名を残す（空にしない）
    while (t ~ /^<[^<>]*>/) sub(/^<[^<>]*>(::)?/, "", t)
    sub(/<.*/, "", t)
    if (t == "") t = s
    return substr(t, 1, 80)
}
{
    period = $1; n = split($2, a, ";")
    total += period
    b = ""; top = strip(a[1])
    # x86_64 の perf は vDSO のシンボルを解決できず `[unknown]|[vdso][<off>]` と出すことがある（GCP c4 で確認）。これも葉が vDSO として扱う
    if (a[1] ~ /^(__kernel_clock_gettime|__vdso_clock_gettime|\[unknown\]\|\[vdso\])/) {
        # 葉が vDSO: 呼び出し元が復元できたときだけ date / time を採る。誤った巻き戻しを避ける。
        # date の呼び出しは SystemTime::now 等の time 側のフレームを挟むため、直近 6 フレーム以内に date があれば date
        # とする（profile-l1.sh の date_frac と同じ窓）
        for (i = 2; i <= n && i <= 7; i++) if (bucket_of(a[i]) == "date") { b = "date"; break }
        if (b == "") for (i = 2; i <= n; i++) {
            if (a[i] == "" || a[i] ~ /^(clock_gettime|__kernel_clock_gettime|\[unknown\])/) continue
            c = bucket_of(a[i])
            if (c == "date" || c == "time") b = c
            break
        }
        if (b == "") { vdso_unres += period; next }
    } else {
        for (i = 1; i <= n; i++) { b = bucket_of(a[i]); if (b != "") break }
    }
    if (b == "") b = "unclassified"
    sum[b] += period; sym[b SUBSEP top] += period
}
END {
    # 未復元分は 0 でない割り当てだけ出す（date を持たない対象に period 0 の項目を作らない）
    vd = vdso_unres * frac; vt = vdso_unres * (1 - frac)
    if (vd > 0) { sum["date"] += vd; sym["date" SUBSEP "__kernel_clock_gettime(vDSO,呼び出し元復元不可)"] += vd }
    if (vt > 0) { sum["time"] += vt; sym["time" SUBSEP "__kernel_clock_gettime(vDSO,呼び出し元復元不可)"] += vt }
    for (k in sym) { split(k, p, SUBSEP); print "S\t" p[1] "\t" sym[k] "\t" p[2] }
    for (b in sum) print "B\t" b "\t" sum[b]
    print "T\t" total "\t" vdso_unres + 0
}' "${INPUT}" | jq -R -s '
  split("\n") | map(select(length > 0) | split("\t")) as $rows
  | ($rows | map(select(.[0] == "T")) | .[0]) as $t
  | ($t[1] | tonumber) as $total
  | {
      total_period: $total,
      vdso_unresolved_period: ($t[2] | tonumber),
      buckets: (
        [$rows[] | select(.[0] == "B")] | map({key: .[1], value: {
          period: (.[2] | tonumber),
          share: ((.[2] | tonumber) / $total)
        }}) | sort_by(.key) | from_entries
      )
    } as $base
  | $base
  | .buckets |= with_entries(.key as $k | .value.top = (
      [$rows[] | select(.[0] == "S" and .[1] == $k) | {sym: .[3], period: (.[2] | tonumber)}]
      | sort_by(-.period, .sym) | .[0:5]))
'

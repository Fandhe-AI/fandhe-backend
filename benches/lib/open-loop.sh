#!/usr/bin/env bash
# bench-open-loop.sh / bench-pipeline.sh の純粋な判定・展開ロジック（イシュー #1084）。
#
# 副作用を持たない関数だけを置き、`scripts/tests/run-bench-open-loop-tests.sh` から
# サーバ・oha なしで検証できるようにする。検証失敗は return 1（exit しない）。
# 呼び出し元が `source` する。単体では実行しない。bash 3.2（macOS 標準）でも動く書き方に限る。

# 正の数（整数または小数、0 より大きい）であることを検証する。
ol_validate_positive() {
    local name="$1" value="$2"
    if ! [[ "${value}" =~ ^[0-9]+([.][0-9]+)?$ ]] \
        || ! LC_NUMERIC=C awk -v v="${value}" 'BEGIN { exit !(v + 0 > 0) }'; then
        echo "エラー: ${name} は 0 より大きい数値である必要があります（現在: ${value}）" >&2
        return 1
    fi
}

# 正の整数であることを検証する。
ol_validate_posint() {
    local name="$1" value="$2"
    if ! [[ "${value}" =~ ^[0-9]+$ ]] || [ "${value}" -le 0 ]; then
        echo "エラー: ${name} は正の整数である必要があります（現在: ${value}）" >&2
        return 1
    fi
}

# oha / wrk の時間指定（例 5s, 2m）であることを検証する。
ol_validate_duration() {
    local name="$1" value="$2"
    if ! [[ "${value}" =~ ^[1-9][0-9]*[sm]$ ]]; then
        echo "エラー: ${name} は <正整数>s または <正整数>m の形式である必要があります（現在: ${value}）" >&2
        return 1
    fi
}

# 時間指定を秒へ変換する（検証済みの値のみ渡す）。
ol_duration_secs() {
    local value="$1"
    case "${value}" in
        *m) echo $((${value%m} * 60)) ;;
        *s) echo "${value%s}" ;;
    esac
}

# 計測先がループバックであることを検証する（外部を負荷の標的にしない）。
ol_require_loopback() {
    case "$1" in
        127.0.0.1 | localhost | ::1) return 0 ;;
        *)
            echo "エラー: TARGET_HOST はループバック（127.0.0.1 / localhost / ::1）のみ許可します（現在: $1）" >&2
            return 1
            ;;
    esac
}

# M1 の rps と負荷割合のカンマ区切りから「rate:fraction」を 1 行ずつ展開する。
# rate は四捨五入した整数 rps（oha の -q は整数）。
ol_expand_rates() {
    local m1="$1" fractions="$2" f
    local IFS=','
    for f in ${fractions}; do
        if ! [[ "${f}" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
            echo "エラー: LOAD_FRACTIONS の要素が不正です（${f}）" >&2
            return 1
        fi
        LC_NUMERIC=C awk -v m="${m1}" -v f="${f}" 'BEGIN { r = int(m * f + 0.5); if (r < 1) r = 1; printf "%d:%s\n", r, f }'
    done
}

# 到着率の達成判定。achieved / target >= min_ratio（既定 0.99）なら OK、未満なら SHORT。
ol_achieved_verdict() {
    local achieved="$1" target="$2" min_ratio="${3:-0.99}"
    LC_NUMERIC=C awk -v a="${achieved}" -v t="${target}" -v m="${min_ratio}" \
        'BEGIN { if (t + 0 > 0 && (a + 0) / (t + 0) >= m + 0) print "OK"; else print "SHORT" }'
}

# 標準入力の比（1 行 1 値）から「median min max」を 1 行で出す。空入力は return 1。
ol_ratio_stats() {
    LC_NUMERIC=C sort -n | LC_NUMERIC=C awk '
        { v[NR] = $1 }
        END {
            if (NR == 0) exit 1
            med = (NR % 2 == 1) ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2
            printf "%.4f %.4f %.4f\n", med, v[1], v[NR]
        }'
}

# 中央値が 1 ± tol に収まれば WITHIN、外なら OUTSIDE（既定 tol=0.05、PAIR_M2 と同水準）。
ol_aa_verdict() {
    local median="$1" tol="${2:-0.05}"
    LC_NUMERIC=C awk -v m="${median}" -v t="${tol}" \
        'BEGIN { d = m - 1; if (d < 0) d = -d; if (d <= t + 1e-9) print "WITHIN"; else print "OUTSIDE" }'
}

# 2 値の比 b/a（a が 0 以下なら "nan"）。
ol_ratio() {
    LC_NUMERIC=C awk -v a="$1" -v b="$2" 'BEGIN { if (a + 0 <= 0) print "nan"; else printf "%.6f\n", (b + 0) / (a + 0) }'
}

# AA の第 i 組（1 始まり）の実行順。奇数組は "AB"、偶数組は "BA"。
ol_pair_order() {
    if [ $(($1 % 2)) -eq 1 ]; then echo "AB"; else echo "BA"; fi
}

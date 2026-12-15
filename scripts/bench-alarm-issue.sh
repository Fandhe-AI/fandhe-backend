#!/usr/bin/env bash
# bench-alarm-issue.sh: 退行検知の警報を、人を呼ばない issue として起票する（層 3・4 の共通部品）。
# - 使い方: bench-alarm-issue.sh --layer 2|3|4 --verdict FAIL|BLOCKED|INCONCLUSIVE --indicator <指標・シナリオ>
#           --body-file <本文> [--apply] | --recover（BLOCKED の回復コメント。本文は任意）
# - 既定は表示のみ（dry-run）。`--apply` のときだけ gh を書き込みで呼ぶ
# - 抑止キー: タイトル `[層N/判定] 指標` の完全一致。open の同名 issue があれば新規起票せずコメントで追記する
# - メンション（@名前）・assignee・外部通知は付けない。タイトルか本文に IP・ホスト名・VM 名・ホームのパス・メールがあれば送らず失敗する
# - 検索に失敗したら起票も追記もせず異常終了する（重複起票と握りつぶしの両方を防ぐ）
# - 終了コード: 0 成功 / 1 gh の失敗 / 2 入力・前提エラー
# - テスト用: BENCH_ALARM_GH（gh の差し替え）
set -euo pipefail

GH="${BENCH_ALARM_GH:-gh}"
LABEL="bench-regression"
die() {
    echo "[bench-alarm-issue] エラー: $2" >&2
    exit "$1"
}

layer="" verdict="" indicator="" body_file="" apply=0 recover=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --apply) apply=1; shift ;;
        --recover) recover=1; shift ;;
        --layer | --verdict | --indicator | --body-file)
            [ "$#" -ge 2 ] || die 2 "$1 には値が必要"
            case "$1" in --layer) layer="$2" ;; --verdict) verdict="$2" ;; --indicator) indicator="$2" ;; --body-file) body_file="$2" ;; esac
            shift 2
            ;;
        *) die 2 "不明な引数 $1" ;;
    esac
done
[[ "${layer}" =~ ^[234]$ ]] || die 2 "--layer は 2〜4"
case "${verdict}" in FAIL | BLOCKED | INCONCLUSIVE) ;; *) die 2 "--verdict は FAIL|BLOCKED|INCONCLUSIVE" ;; esac
[ "${recover}" = 0 ] || [ "${verdict}" = BLOCKED ] || die 2 "--recover は BLOCKED のみ"
[[ "${indicator}" =~ ^[A-Za-z0-9][A-Za-z0-9\ ._:/+-]{0,79}$ ]] || die 2 "--indicator が不正（英数字・空白・._:/+- の 80 字まで）"

if [ "${recover}" = 1 ] && [ -z "${body_file}" ]; then
    body="層${layer} の計測が回復し、判定を出せました。この issue は人が確認して閉じてください（自動では閉じません）。"
else
    [ -n "${body_file}" ] && [ -f "${body_file}" ] && [ ! -L "${body_file}" ] || die 2 "--body-file が通常ファイルでない"
    [ "$(wc -c <"${body_file}")" -le 65536 ] || die 2 "本文が 64 KiB を超える"
    body="$(cat "${body_file}")"
fi
title="[層${layer}/${verdict}] ${indicator}"
# 送る前の検査（タイトルと本文の両方）: IP アドレス（IPv4 は公開・内部を問わず、IPv6 は 4 群以上・:: の省略表記・fe80/fc/fd 接頭辞）・
# 計測 VM の名前と run-id・クラウド内部 DNS（*.internal・*.local）・ホームのパス・メール・メンション
pat='/home/|/Users/|(^|[^0-9.])[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}([^0-9.]|$)|([0-9A-Fa-f]{1,4}:){3,7}[0-9A-Fa-f]{1,4}|(^|[^0-9A-Za-z_:])([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?::([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?([^0-9A-Za-z_:]|$)|(^|[^0-9A-Za-z])(fe80|f[cd][0-9A-Fa-f]{2}):[0-9A-Fa-f:]*|fandhe-bench-r[0-9]{8}|(^|[^0-9])r[0-9]{8}-[0-9]{6}-[0-9a-f]{4}|[A-Za-z0-9-]+\.(internal|local)([^A-Za-z0-9-]|$)|[A-Za-z0-9._-]+@[A-Za-z0-9.-]+\.[a-z]{2,}|(^|[^A-Za-z0-9_`])@[A-Za-z0-9_-]+'
if grep -Eq -- "${pat}" <<<"${title}"$'\n'"${body}"; then die 2 "タイトルか本文に IP・ホスト名・VM 名・ホームのパス・メール・メンションらしき文字列がある。送らない"; fi
echo "[bench-alarm-issue] タイトル: ${title}" >&2
# 検索は指標名のフレーズで行い、絞り込みはタイトルの完全一致で行う（検索構文は角括弧・非 ASCII の区別が保証されないため）。
# 指標名は二重引用符を含められない（上の検証）ので、フレーズの引用は壊れない
found="$("${GH}" issue list --state open --label "${LABEL}" --search "in:title \"${indicator}\"" --json number,title --limit 100)" ||
    die 1 "issue の検索に失敗した（起票も追記もしない）"
num="$(jq -r --arg t "${title}" '[.[] | select(.title == $t)] | sort_by(.number) | .[0].number // empty' <<<"${found}")" ||
    die 1 "検索結果を解釈できない"

if [ "${recover}" = 1 ]; then
    [ -n "${num}" ] || { echo "[bench-alarm-issue] 回復コメントの対象となる open issue はない" >&2; exit 0; }
    action="comment"
elif [ -n "${num}" ]; then
    action="comment"
else
    action="create"
fi
if [ "${apply}" = 0 ]; then
    echo "[bench-alarm-issue] dry-run: ${action}${num:+ #${num}}（--apply で実行）" >&2
    printf '%s\n' "${body}"
    exit 0
fi
if [ "${action}" = create ]; then
    "${GH}" issue create --title "${title}" --label "${LABEL}" --body "${body}" || die 1 "起票に失敗した"
else
    "${GH}" issue comment "${num}" --body "${body}" || die 1 "コメントに失敗した"
fi

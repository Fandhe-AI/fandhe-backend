#!/usr/bin/env bash
# bench-alarm-issue.sh: 退行検知の警報を、人を呼ばない issue として起票する（層 3・4 の共通部品）。
# - 使い方:
#     --layer 3 --verdict FAIL|BLOCKED|INCONCLUSIVE|BUDGET --indicator <指標> --verdict-file <verdict.json> [--entry <履歴名>] [--apply]
#     --layer 3 --verdict CHANGEPOINT --indicator <指標> --changepoint-file <changepoint.json> [--apply]   （履歴からの変化点。FAIL のみ）
#     --layer 3|4 --verdict BLOCKED --indicator <指標> --reason <理由コード> [--apply]   （verdict.json が無いときの BLOCKED）
#     --layer 3|4 --verdict BLOCKED --indicator <指標> --recover [--apply]                （BLOCKED の回復コメント）
# - 本文は固定の文面と、検証した値（判定・理由コード・commit SHA・セル・指標名・数値・履歴名）だけから組み立てる。
#   手書きの自由文（本文ファイル・detail 欄）は受け付けない。指標名も既知の一覧に限る
# - 既定は表示のみ（dry-run）。`--apply` のときだけ gh を書き込みで呼ぶ
# - 抑止キー: タイトル `[層N/判定] 指標` の完全一致。open の同名 issue があれば新規起票せずコメントで追記する
# - メンション・assignee・外部通知は付けない。組み立てた本文にも識別子の検査をかける（多層防御）
# - 既存警報は、状態ファイルに記録した番号を GET で確かめ、使えなければ REST の issue 一覧で探す（一覧は起票直後に出ないため。設計 12.5）
# - 一覧の取得失敗・状態ファイルの破損・ロック待ちの超過は、起票も追記もせず異常終了する（重複起票と握りつぶしの両方を防ぐ）
# - 終了コード: 0 成功 / 1 gh・状態ファイルの失敗 / 2 入力・前提エラー
# - 環境変数: BENCH_ALARM_STATE（状態ファイル）・BENCH_ALARM_LOCK_WAIT（ロック待ち秒）・BENCH_ALARM_GH（テスト用の gh）
set -euo pipefail

GH="${BENCH_ALARM_GH:-gh}"
LABEL="bench-regression"
# 指標名の一覧（タイトルに入るので自由入力にしない）。層 3 は判定器の既定セル、層 4 はスイープ
INDICATORS=("M1 small keep-alive c256" "sweep M1-M5")
REASONS="unavailable build_failed env_drift loadgen_limit unsaturated mde_stale insufficient_history"
die() {
    echo "[bench-alarm-issue] エラー: $2" >&2
    exit "$1"
}

layer="" verdict="" indicator="" vfile="" cfile="" entry="" reason="" apply=0 recover=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --apply) apply=1; shift ;;
        --recover) recover=1; shift ;;
        --layer | --verdict | --indicator | --verdict-file | --changepoint-file | --entry | --reason)
            [ "$#" -ge 2 ] || die 2 "$1 には値が必要"
            case "$1" in
                --layer) layer="$2" ;; --verdict) verdict="$2" ;; --indicator) indicator="$2" ;;
                --verdict-file) vfile="$2" ;; --changepoint-file) cfile="$2" ;; --entry) entry="$2" ;; --reason) reason="$2" ;;
            esac
            shift 2
            ;;
        *) die 2 "不明な引数 $1" ;;
    esac
done
[[ "${layer}" =~ ^[34]$ ]] || die 2 "--layer は 3 か 4（層 2 は bench-schedule.yml の idempotent-issue が起票する）"
case "${verdict}" in FAIL | BLOCKED | INCONCLUSIVE | BUDGET | CHANGEPOINT) ;; *) die 2 "--verdict は FAIL|BLOCKED|INCONCLUSIVE|BUDGET|CHANGEPOINT" ;; esac
ok_ind=0
for i in "${INDICATORS[@]}"; do [ "${indicator}" != "${i}" ] || ok_ind=1; done
[ "${ok_ind}" = 1 ] || die 2 "--indicator は既知の指標名に限る（$(printf '"%s" ' "${INDICATORS[@]}")）"
[ -z "${entry}" ] || [[ "${entry}" =~ ^[0-9]{8}-[0-9]{6}-[0-9a-f]{12}(-[0-9]+)?$ ]] || die 2 "--entry は履歴エントリ名の形式に限る"
modes=$(( recover + (${#vfile} > 0 ? 1 : 0) + (${#reason} > 0 ? 1 : 0) + (${#cfile} > 0 ? 1 : 0) ))
[ "${modes}" = 1 ] || die 2 "--verdict-file・--changepoint-file・--reason・--recover のどれか 1 つを指定する"
if [ "${verdict}" = CHANGEPOINT ]; then
    [ -n "${cfile}" ] || die 2 "CHANGEPOINT には --changepoint-file が要る"
else
    [ -z "${cfile}" ] || die 2 "--changepoint-file は CHANGEPOINT のみ"
fi

if [ "${recover}" = 1 ]; then
    [ "${verdict}" = BLOCKED ] || die 2 "--recover は BLOCKED のみ"
    body="層${layer} の計測が回復し、判定を出せました。この issue は人が確認して閉じてください（自動では閉じません）。"
elif [ -n "${cfile}" ]; then
    [ "${layer}" = 3 ] || die 2 "CHANGEPOINT は層 3 のみ"
    [ -f "${cfile}" ] && [ ! -L "${cfile}" ] || die 2 "--changepoint-file が通常ファイルでない"
    [ "$(wc -c <"${cfile}")" -le 1048576 ] || die 2 "--changepoint-file が大きすぎる"
    # 型・形・列挙を検証した値だけを取り出す。FAIL（変化点あり）以外・形の違うものは全体を拒否する
    body="$(jq -r '
      def sha: if type == "string" and test("^[0-9a-f]{40}$") then .[0:12] else error("commit") end;
      def num: if type == "number" then (. * 10000 | round / 10000 | tostring) else error("数値") end;
      def ent: if type == "string" and test("^[0-9]{8}-[0-9]{6}-[0-9a-f]{12}(-[0-9]+)?$") then . else error("entry") end;
      def enum($xs): . as $x | if type == "string" and ($xs | index($x)) != null then . else error("列挙") end;
      if .schema != "fandhe-bench-changepoint" or .version != 1 or .layer != 3 then error("schema") else . end
      | if .verdict != "FAIL" or .exit_code != 1 then error("FAIL でない") else . end
      | if (.detections | type) != "array" or (.detections | length) == 0 or (.points | type) != "array" then error("形") else . end
      | "層 3（専有機）の履歴から、変化点を検知しました（判定の合否とは別の信号です）。",
        "",
        "- Phase 基準: `\(.base_sha | sha)`（履歴 `\(.phase_base_entry | ent)`）",
        "- 系列の点数: \(.points | length)（同じ run 内の比だけで作る。run をまたいだ絶対値は比べない）",
        "- 自動では止めません。人が履歴を確認して判断してください。規則 S（中央値の段差）・C（CUSUM）の意味は docs/design/bench-changepoint-detection.md を参照",
        "",
        "| 指標 | 規則 | 検知した run | 統計量 | しきい値 |",
        "|---|---|---|---|---|",
        ( .detections[]
          | "| \(.metric | enum(["server_cpu_us_per_req", "rps"])) | \(.rule | enum(["S", "C"])) | `\(.at_entry | ent)` | \(.stat | num) | \(.threshold | num) |" ),
        "",
        "| run | cur | CPU/req（悪化を正にした対数比） | RPS（同） |",
        "|---|---|---|---|",
        ( .points[]
          | "| `\(.entry | ent)` | `\(.cur | sha)` | \(.x.server_cpu_us_per_req | num) | \(.x.rps | num) |" )
    ' "${cfile}" 2>/dev/null)" || die 2 "--changepoint-file の値が検証を通らない（形・型・判定の不一致）"
    body="${body}"$'\n\n'"履歴: \`benches/reports/data/regress-dedicated/\`"
elif [ -n "${reason}" ]; then
    [ "${verdict}" = BLOCKED ] || die 2 "--reason は BLOCKED のみ"
    [[ " ${REASONS} " == *" ${reason} "* ]] || die 2 "--reason は BLOCKED の理由コード（${REASONS}）"
    # shellcheck disable=SC2016 # バッククォートは Markdown のコード表記で、展開しない
    body="$(printf '層%s の判定: BLOCKED（計測できず、合否は出していません）\n\n理由コード: `%s`（意味は docs/design/bench-regression-detection.md 12.4）\n' "${layer}" "${reason}")"
else
    [ "${layer}" = 3 ] || die 2 "--verdict-file は層 3 のみ"
    [ -f "${vfile}" ] && [ ! -L "${vfile}" ] || die 2 "--verdict-file が通常ファイルでない"
    [ "$(wc -c <"${vfile}")" -le 1048576 ] || die 2 "--verdict-file が大きすぎる"
    # verdict.json から、型と形を検証した値だけを取り出して表にする。どれかが合わなければ全体を拒否する
    body="$(jq -r --arg want "${verdict}" --arg reasons "${REASONS} none data_inconsistent identical_binary" '
      def sha: if type == "string" and test("^[0-9a-f]{40}$") then .[0:12] elif . == null then "なし" else error("commit") end;
      def num: if type == "number" then (. * 10000 | round / 10000 | tostring) elif . == null then "-" else error("数値") end;
      def int: if type == "number" and . == floor and . >= 0 and . < 100000 then tostring else error("整数") end;
      def enum($xs): . as $x | if type == "string" and ($xs | index($x)) != null then . else error("列挙") end;
      def boolstr: if type == "boolean" then tostring elif . == null then "-" else error("真偽") end;
      if .schema != "fandhe-bench-verdict" or .version != 1 then error("schema") else . end
      | (.verdict | enum(["PASS", "FAIL", "BLOCKED", "INCONCLUSIVE"])) as $v
      | if $want == "BUDGET" then (if (.budget.exceeded == true) then . else error("予算超過でない") end)
        elif $v != $want then error("判定がタイトルと違う") else . end
      | (.reason | enum($reasons | split(" "))) as $r
      | "層 3（専有機）の判定: \($v)（理由コード: `\($r)`）",
        "",
        "- commit: cur=`\(.commits.cur | sha)` base=`\(.commits.base | sha)` prev=`\(.commits.prev | sha)`",
        "- 累積予算（Phase 基準比 \((.budget.limit // 0.025) | num)）の超過: \(.budget.exceeded | boolstr)（記録と起票のみ。自動では止めない）",
        "",
        "| セル | 指標 | 状態 | 比（対 直前 C、無ければ基準 A） | T | 対 Phase 基準 | 予算超過 |",
        "|---|---|---|---|---|---|---|",
        ( .judged_cells[] as $c
          | $c.metrics | to_entries[]
          | "| w\($c.workers | int) c\($c.conns | int) | \(.key | enum(["server_cpu_us_per_req", "rps"])) | \(.value.status | enum(["PASS", "FAIL", "BLOCKED"])) | \(.value.ratio_vs_ref | num) | \(.value.t | num) | \(.value.ratio_vs_base | num) | \(.value.budget_exceeded | boolstr) |" )
    ' "${vfile}" 2>/dev/null)" || die 2 "--verdict-file の値が検証を通らない（形・型・判定の不一致）"
    if [ -n "${entry}" ]; then
        body="${body}"$'\n\n'"履歴: \`benches/reports/data/regress-dedicated/${entry}/\`（verdict.json・sessions.jsonl）"
    else
        body="${body}"$'\n\n'"履歴: \`benches/reports/data/regress-dedicated/\`"
    fi
fi
title="[層${layer}/${verdict}] ${indicator}"
# 組み立てた後の検査（多層防御）: IP アドレス・計測 VM の名前と run-id・内部 DNS 名・ホームのパス・メール・メンション
pat='/home/|/Users/|(^|[^0-9.])[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}([^0-9.]|$)|([0-9A-Fa-f]{1,4}:){3,7}[0-9A-Fa-f]{1,4}|(^|[^0-9A-Za-z_:])([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?::([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?([^0-9A-Za-z_:]|$)|fandhe-bench-r[0-9]{8}|(^|[^0-9])r[0-9]{8}-[0-9]{6}-[0-9a-f]{4}|[A-Za-z0-9-]+\.(internal|local)([^A-Za-z0-9-]|$)|[A-Za-z0-9._-]+@[A-Za-z0-9.-]+\.[a-z]{2,}|(^|[^A-Za-z0-9_`])@[A-Za-z0-9_-]+'
if grep -Eq -- "${pat}" <<<"${title}"$'\n'"${body}"; then die 2 "組み立てた本文に識別子らしき文字列がある。送らない"; fi
echo "[bench-alarm-issue] タイトル: ${title}" >&2
# 対象リポジトリを 1 回で確定し、照合・起票・追記・状態ファイルのキーに同じ値を使う
nwo="$("${GH}" repo view --json nameWithOwner --jq .nameWithOwner)" || die 1 "対象リポジトリを特定できない（起票も追記もしない）"
[[ "${nwo}" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die 1 "対象リポジトリの形式が不正（起票も追記もしない）"

# 状態ファイル: {"version":1,"repos":{"<owner/repo>":{"<題名>":<番号>}}}。repo の外に置き、0600 で一時ファイル + mv で置き換える
if [ -n "${BENCH_ALARM_STATE:-}" ]; then
    state="${BENCH_ALARM_STATE}"
elif [ -n "${XDG_STATE_HOME:-}" ] || [ -n "${HOME:-}" ]; then
    state="${XDG_STATE_HOME:-${HOME:-}/.local/state}/fandhe-bench-alarm/issues.json"
else
    die 2 "状態ファイルの場所が決まらない（BENCH_ALARM_STATE か HOME を設定する）"
fi
lock_wait="${BENCH_ALARM_LOCK_WAIT:-30}"
[[ "${lock_wait}" =~ ^[0-9]{1,4}$ ]] || die 2 "BENCH_ALARM_LOCK_WAIT は秒数（整数）"
warn() { echo "[bench-alarm-issue] 警告: $1" >&2; }

# 書き込み（--apply）は照合から記録までをロックで直列にする（同じ端末での並行実行の重複を防ぐ）。
# 取れなければ起票しない。残ったロックは自動で消さない（他の実行中かを人が確かめる）
if [ "${apply}" = 1 ]; then
    (umask 077 && mkdir -p -- "$(dirname -- "${state}")") || die 1 "状態ファイルの置き場所を作れない（起票も追記もしない）"
    lock="${state}.lock"
    waited=0 locked=0
    # INT・TERM・HUP（端末や ssh の切断）でもロックを解いてから、同じ信号で終わり直す（呼び出し元から見て 128+番号）。
    # exit 130 で終えると、呼び出し元の bash は Ctrl-C を子が処理したと見て先へ進むため、信号で終わり直す。
    # locked は自分で取ったときだけ 1 にする（待ち中の中断で他の実行のロックを消さない）
    unlock() { [ "${locked}" = 0 ] || rmdir -- "${lock}" 2>/dev/null || true; locked=0; }
    on_signal() { # <信号名> <128+番号>
        unlock
        trap - "$1" EXIT
        kill -s "$1" "$$"
        exit "$2" # 信号が届かなかったときの保険
    }
    trap unlock EXIT
    trap 'on_signal HUP 129' HUP
    trap 'on_signal INT 130' INT
    trap 'on_signal TERM 143' TERM
    until mkdir -- "${lock}" 2>/dev/null && locked=1; do
        [ "${waited}" -lt "${lock_wait}" ] || die 1 "状態ファイルのロックを ${lock_wait} 秒で取れない（起票も追記もしない）。他の実行が無ければ ${lock} を消す"
        sleep 1
        waited=$((waited + 1))
    done
fi

# 状態ファイルが壊れている・読めない・通常ファイルでないときは止める（rc 1）。一覧照合へ進むと、記録の窓で
# 重複しうるうえ、書き込みで中身を上書きして原因を消してしまうため。無いときだけ空として扱う
st='{"version":1,"repos":{}}'
if [ -e "${state}" ] || [ -L "${state}" ]; then
    [ -f "${state}" ] && [ ! -L "${state}" ] && [ -r "${state}" ] ||
        die 1 "状態ファイルが通常ファイルでない・読めない（起票も追記もしない）。確かめてから消して再実行する"
    [ "$(wc -c <"${state}")" -le 1048576 ] || die 1 "状態ファイルが大きすぎる（起票も追記もしない）"
    st="$(jq -c '
        if type == "object" and .version == 1 and (.repos | type) == "object"
           and all(.repos[]; type == "object" and all(.[]; type == "number" and . == floor and . >= 1 and . < 1000000000))
        then . else error("形") end' "${state}" 2>/dev/null)" && [ -n "${st}" ] ||
        die 1 "状態ファイルが壊れている（起票も追記もしない）。確かめてから消して再実行する"
fi
save_state() { # <番号>: 題名の記録を置き換える。失敗は警告に留める（issue はもう在る）
    local tmp
    tmp="$(mktemp "${state}.XXXXXX")" || { warn "状態ファイルを書けず #$1 を記録しなかった"; return 0; }
    if jq --arg r "${nwo}" --arg t "${title}" --argjson n "$1" '.repos[$r][$t] = $n' <<<"${st}" >"${tmp}" &&
        chmod 600 "${tmp}" && mv -f -- "${tmp}" "${state}"; then
        return 0
    fi
    rm -f -- "${tmp}"
    warn "状態ファイルを書けず #$1 を記録しなかった（直後の再実行は一覧の照合だけになる）"
}

# 記録した番号を GET で確かめる（番号指定の取得は作成直後でも返る）。hit 以外は一覧の照合へ進む。
# 404・410 と「対象外」（閉じた・PR・題名や repo が違う）は記録が無いのと同じ。それ以外の失敗は unsure とし、
# 一覧に無くても起票しない（取得の失敗を「無い」と読まない）
num="" unsure=0 skip=""
rec="$(jq -r --arg r "${nwo}" --arg t "${title}" '.repos[$r][$t] // empty' <<<"${st}")"
if [ -n "${rec}" ]; then
    grc=0
    got="$("${GH}" api "repos/${nwo}/issues/${rec}")" || grc=$?
    if [ "${grc}" = 0 ]; then
        chk="$(jq -r --arg t "${title}" --arg r "${nwo}" --argjson n "${rec}" '
            if type != "object" then "bad"
            elif .number == $n and .state == "open" and (has("pull_request") | not) and .title == $t
                 and ((.repository_url // "") | ascii_downcase | endswith("/repos/" + ($r | ascii_downcase))) then "hit"
            else "miss" end' <<<"${got}" 2>/dev/null)" || chk="bad"
    elif jq -e '.status == "404" or .status == "410"' <<<"${got}" >/dev/null 2>&1; then
        chk="gone"
    else
        chk="bad"
    fi
    case "${chk}" in
        hit) num="${rec}"; echo "[bench-alarm-issue] 状態ファイルの記録 #${rec} を GET で確認した（open・題名一致）" >&2 ;;
        miss) skip="${rec}"; echo "[bench-alarm-issue] 記録 #${rec} は対象外（閉じた・PR・題名や repo が違う）。一覧で照合する" >&2 ;;
        gone) skip="${rec}"; echo "[bench-alarm-issue] 記録 #${rec} は見つからない。一覧で照合する" >&2 ;;
        *) unsure=1; echo "[bench-alarm-issue] 記録 #${rec} を確かめられない。一覧で照合し、無ければ起票しない" >&2 ;;
    esac
fi

via="state"
if [ -z "${num}" ]; then
    via="list"
    # REST の一覧は検索索引を通らないが、起票直後の数秒は出ないことがある。PR は除き、タイトルの完全一致で絞る。
    # GET で対象外と分かった記録の番号は、一覧が閉じる前の状態を返しても使わない
    label_q="$(jq -rn --arg l "${LABEL}" '$l | @uri')"
    found="$("${GH}" api --paginate --slurp "repos/${nwo}/issues?state=open&labels=${label_q}&per_page=100")" ||
        die 1 "issue の一覧取得に失敗した（起票も追記もしない）"
    [ -n "${found}" ] || die 1 "issue の一覧が空出力だった（起票も追記もしない）"
    num="$(jq -r --arg t "${title}" --arg skip "${skip}" '
        if type != "array" or length == 0 then error("配列でない・0 ページ") else . end
        | [.[] | if type != "array" then error("ページが配列でない") else . end | .[]
           | select((has("pull_request") | not) and .title == $t and (.number | tostring) != $skip)]
        | sort_by(.number) | .[0].number // empty' <<<"${found}")" ||
        die 1 "一覧を解釈できない（起票も追記もしない）"
    [ -n "${num}" ] || [ "${unsure}" = 0 ] || die 1 "記録 #${rec} を確かめられず、一覧にも無い（起票も追記もしない）"
fi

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
    out="$("${GH}" issue create -R "${nwo}" --title "${title}" --label "${LABEL}" --body "${body}")" || die 1 "起票に失敗した"
    printf '%s\n' "${out}"
    # gh は作った issue の URL を出す。番号はその URL が対象リポジトリのものであるときだけ記録する
    url="$(printf '%s\n' "${out}" | tail -n 1)"
    new="${url##*/issues/}"
    if [[ "${new}" =~ ^[1-9][0-9]{0,8}$ ]] && [[ "${url}" == */"${nwo}/issues/${new}" ]]; then
        save_state "${new}"
    else
        warn "起票した issue の番号を読めず、状態ファイルに記録しなかった（直後の再実行は一覧の照合だけになる）"
    fi
else
    "${GH}" issue comment -R "${nwo}" "${num}" --body "${body}" || die 1 "コメントに失敗した"
    [ "${via}" = state ] || save_state "${num}"
fi

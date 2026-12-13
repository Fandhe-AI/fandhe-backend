#!/usr/bin/env bash
# 使い捨て VM 上でのみ実行する、切り離しジョブの本体（手元の機械では実行しない）。
# 使い方: detach.sh <名前> <timeout 秒> -- <コマンド...>
# - benches/infra/run.sh の detach が `nohup bash detach.sh ... &` で起動する。起動した ssh は待たずに戻る。
# - 状態は ~/detached/<名前>/ に残す: pid（このプロセス）・started・out.log（コマンドの出力）・rc と finished（終了後のみ）。
#   rc が無く pid も生きていなければ異常終了（VM の再起動・kill 等）として status が検出する。
# - コマンドは timeout で打ち切る（rc 124。--kill-after 30 秒後に 137）。VM の自動削除より前に終わらせるための期限。
set -euo pipefail

name="${1:-}"
tsec="${2:-}"
[[ "$name" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || { echo "名前が不正です" >&2; exit 2; }
[[ "$tsec" =~ ^[1-9][0-9]{1,6}$ ]] || { echo "timeout 秒が不正です" >&2; exit 2; }
shift 2
[[ "${1:-}" == -- ]] || { echo "-- の後にコマンドが必要です" >&2; exit 2; }
shift
(($# > 0)) || { echo "コマンドが空です" >&2; exit 2; }

dir="$HOME/detached/$name"
[[ -d "$dir" ]] || { echo "状態ディレクトリが無い: $dir" >&2; exit 2; }
echo $$ >"$dir/pid"
date +%s >"$dir/started"

rc=0
joined="$(printf '%q ' "$@")"
timeout --kill-after=30s "${tsec}s" bash -lc "$joined" >"$dir/out.log" 2>&1 </dev/null || rc=$?
date +%s >"$dir/finished"
echo "$rc" >"$dir/rc.tmp"
mv "$dir/rc.tmp" "$dir/rc"

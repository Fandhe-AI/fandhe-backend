#!/usr/bin/env bash
# 使い捨て VM 上でのみ実行する、切り離しジョブの状態表示（短い ssh で呼ぶ。手元の機械では実行しない）。
# 使い方: detach-status.sh <名前>
# 出力（key=value）: state=none|running|exited|lost、exited のとき rc=<終了コード>、続いて started・finished・直近のログ。
#   none = ジョブが無い、running = 実行中、exited = rc が記録済み、lost = rc が無いのにプロセスも無い（異常終了）
set -euo pipefail

name="${1:-}"
[[ "$name" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || { echo "名前が不正です" >&2; exit 2; }
dir="$HOME/detached/$name"
if [[ ! -d "$dir" ]]; then
  echo "state=none"
  exit 0
fi
if [[ -f "$dir/rc" ]]; then
  echo "state=exited"
  echo "rc=$(cat "$dir/rc")"
elif [[ -s "$dir/pid" ]] && kill -0 "$(cat "$dir/pid")" 2>/dev/null; then
  echo "state=running"
else
  echo "state=lost"
fi
[[ ! -f "$dir/started" ]] || echo "started=$(cat "$dir/started")"
[[ ! -f "$dir/finished" ]] || echo "finished=$(cat "$dir/finished")"
[[ ! -f "$dir/out.log" ]] || tail -n 3 "$dir/out.log" | sed 's/^/log: /'

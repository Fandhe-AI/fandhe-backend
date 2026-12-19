#!/usr/bin/env bash
# benches/infra の入口（run.sh・compare-gcp.sh）と benches/regress-dedicated.sh が source する安全装置（直接実行しない）。
# bash 3.2（macOS 標準の /bin/bash）でも動く書き方に限る。

# 資源を作る前に呼ぶ。bash 4.4 未満なら exit 2（空配列の展開・BASHPID が使えず、期限や後始末が途中で止まりうるため）
bi_require_bash() { # <ログの接頭辞>
  ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))) && return 0
  printf '[%s] エラー: bash 4.4 以上が必要です（現在: %s）。資源は作っていません。新しい bash を PATH の先頭に置いてください（macOS は brew install bash）\n' \
    "$1" "$BASH_VERSION" >&2
  exit 2
}

# 後始末の 1 段をサブシェルで実行する。段が途中で異常終了しても、呼び出し元は次の段へ進める。
# - 戻り値: 0 完走して成功 / 1 失敗、または未完走（警告を出す）
# - 完走は専用の終了コード（42 / 43）でだけ認める。異常終了の終了コードは bash の版で変わり、0 にもなりうる
bi_cleanup_step() { # <ログの接頭辞> <段の名前> <コマンド...>
  local prefix="$1" label="$2" r=0
  shift 2
  (set -u; if "$@"; then exit 42; else exit 43; fi) || r=$?
  case "$r" in
    42) return 0 ;;
    43) return 1 ;;
  esac
  printf '[%s] 警告: 後始末が完走していません（%s、rc=%s）。資源が残っている可能性があります\n' "$prefix" "$label" "$r" >&2
  return 1
}

# 後始末の最中の INT / TERM / HUP 用の trap 本体
bi_cleanup_interrupted() { # <ログの接頭辞> <終了コード>
  printf '[%s] 警告: 後始末が中断されました。資源が残っている可能性があります\n' "$1" >&2
  exit "$2"
}

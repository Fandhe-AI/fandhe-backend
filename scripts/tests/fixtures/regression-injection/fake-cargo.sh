#!/usr/bin/env bash
# run-regression-injection-tests.sh 用の偽の cargo。何もビルドせずに成功を返す。
#
# 引数の全体が `FAKE_CARGO_FAIL` と一致すれば失敗し、`FAKE_CARGO_HANG` と一致すれば
# 呼び出し元の `timeout` に止められるまで待つ。
set -uo pipefail

if [ "$*" = "${FAKE_CARGO_FAIL:-}" ]; then
    exit 101
fi
if [ "$*" = "${FAKE_CARGO_HANG:-}" ]; then
    exec sleep 999
fi
exit 0

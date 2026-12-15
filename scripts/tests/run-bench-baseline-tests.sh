#!/usr/bin/env bash
# run-bench-baseline-tests.sh: benches/baseline-2host.sh・lib/baseline_2host.py のオフライン検査（手動実行、イシュー #1091）。
# - 合成入力で CPU 窓の集計・パーサ・版の解決を確かめる。gcloud・oha・実サーバは使わない
# - 終了コード: 0 全 PASS / 1 FAIL あり
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FAIL=0
if python3 -I "${ROOT}/scripts/tests/test_bench_baseline_2host.py" -v; then echo "PASS: baseline_2host.py の単体検査"; else echo "FAIL: baseline_2host.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_pgo_bolt.py" -v; then echo "PASS: pgo_bolt.py の単体検査"; else echo "FAIL: pgo_bolt.py の単体検査"; FAIL=1; fi
if bash -n "${ROOT}/benches/pgo-bolt.sh"; then echo "PASS: pgo-bolt.sh の構文"; else echo "FAIL: pgo-bolt.sh の構文"; FAIL=1; fi
if bash -n "${ROOT}/benches/baseline-2host.sh"; then echo "PASS: baseline-2host.sh の構文"; else echo "FAIL: baseline-2host.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/baseline-2host.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: 未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: 未知サブコマンドを拒否"; fi
exit "${FAIL}"

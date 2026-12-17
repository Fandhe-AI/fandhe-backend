#!/usr/bin/env bash
# run-bench-baseline-tests.sh: benches/baseline-2host.sh・lib/baseline_2host.py のオフライン検査（手動実行、イシュー #1091）。
# - 合成入力で CPU 窓の集計・パーサ・版の解決を確かめる。gcloud・oha・実サーバは使わない
# - 終了コード: 0 全 PASS / 1 FAIL あり
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FAIL=0
if python3 -I "${ROOT}/scripts/tests/test_bench_baseline_2host.py" -v; then echo "PASS: baseline_2host.py の単体検査"; else echo "FAIL: baseline_2host.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_pgo_bolt.py" -v; then echo "PASS: pgo_bolt.py の単体検査"; else echo "FAIL: pgo_bolt.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_adr1_judge.py" -v; then echo "PASS: adr1_judge.py の単体検査（#1237）"; else echo "FAIL: adr1_judge.py の単体検査"; FAIL=1; fi
if bash -n "${ROOT}/benches/adr1-judge.sh"; then echo "PASS: adr1-judge.sh の構文"; else echo "FAIL: adr1-judge.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/adr1-judge.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: adr1-judge.sh が未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: adr1-judge.sh が未知サブコマンドを拒否"; fi
if bash "${ROOT}/benches/adr1-judge.sh" run --dry-run abc-1 --out-dir /tmp/x >/dev/null 2>&1 && ! bash "${ROOT}/benches/adr1-judge.sh" run --dry-run abc-1 --out-dir ../x >/dev/null 2>&1; then echo "PASS: adr1-judge.sh run の計画表示と引数検査"; else echo "FAIL: adr1-judge.sh run の引数検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_commit_compare.py" -v; then echo "PASS: commit_compare.py の単体検査（#1263）"; else echo "FAIL: commit_compare.py の単体検査"; FAIL=1; fi
if bash -n "${ROOT}/benches/commit-compare.sh"; then echo "PASS: commit-compare.sh の構文"; else echo "FAIL: commit-compare.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/commit-compare.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: commit-compare.sh が未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: commit-compare.sh が未知サブコマンドを拒否"; fi
CC_A="$(printf 'a%.0s' $(seq 40))"
if bash "${ROOT}/benches/commit-compare.sh" run --dry-run abc-1 --out-dir /tmp/x --a "${CC_A}" --b "${CC_A}" >/dev/null 2>&1 \
    && ! bash "${ROOT}/benches/commit-compare.sh" run --dry-run abc-1 --out-dir ../x --a "${CC_A}" --b "${CC_A}" >/dev/null 2>&1 \
    && ! bash "${ROOT}/benches/commit-compare.sh" run --dry-run abc-1 --out-dir /tmp/x --a abc --b "${CC_A}" >/dev/null 2>&1; then echo "PASS: commit-compare.sh run の計画表示と引数検査"; else echo "FAIL: commit-compare.sh run の引数検査"; FAIL=1; fi
if ! bash "${ROOT}/benches/commit-compare.sh" run --dry-run abc-1 --out-dir /tmp/x --a "${CC_A}" --b "${CC_A}" --extra "fandhe-c=${CC_A}" --extra "fandhe-c=${CC_A}" >/dev/null 2>&1 \
    && ! bash "${ROOT}/benches/commit-compare.sh" refs-check --a --output=/tmp/x --b HEAD >/dev/null 2>&1; then echo "PASS: commit-compare.sh が --extra の重複と不正なリビジョンを拒否"; else echo "FAIL: commit-compare.sh の入力検証"; FAIL=1; fi
# unpack: 来歴の sha256 と合わない成果物は非 0 で終わる（成功扱いにしない）
CC_T="$(mktemp -d)"
mkdir -p "${CC_T}/s/bin" "${CC_T}/h"
for n in fandhe-a fandhe-b actix; do echo "x${n}" >"${CC_T}/s/bin/${n}"; done
python3 -I "${ROOT}/benches/lib/commit_compare.py" write-ref --arm "fandhe-a=${CC_A}=${CC_T}/s/bin/fandhe-a" --arm "fandhe-b=${CC_A}=${CC_T}/s/bin/fandhe-b" \
    --arm "fandhe-bb=${CC_A}=${CC_T}/s/bin/fandhe-b" --arm "actix=${CC_A}=${CC_T}/s/bin/actix" --out "${CC_T}/s/build-ref.json" 2>/dev/null
echo tampered >"${CC_T}/s/bin/actix"
tar -C "${CC_T}/s" -czf "${CC_T}/h/commit-compare-bins.tar.gz" build-ref.json bin/fandhe-a bin/fandhe-b bin/actix
if ! HOME="${CC_T}/h" COMMIT_COMPARE_DIR="${CC_T}/w" bash "${ROOT}/benches/commit-compare.sh" unpack >/dev/null 2>&1; then echo "PASS: commit-compare.sh unpack が破損した成果物で失敗する"; else echo "FAIL: unpack が破損した成果物を成功扱いにする"; FAIL=1; fi
rm -rf "${CC_T}"
# 入力検証: 作業ディレクトリは絶対パス・.. なし、CC_ARMS は fandhe-b・actix を含み重複しない、再利用する worktree はクリーンであること
if ! COMMIT_COMPARE_DIR=rel bash "${ROOT}/benches/commit-compare.sh" pack >/dev/null 2>&1 \
    && ! COMMIT_COMPARE_DIR=/tmp/../x bash "${ROOT}/benches/commit-compare.sh" pack >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-b,fandhe-bb bash "${ROOT}/benches/commit-compare.sh" drive-slice fandhe-a >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-b,actix,actix bash "${ROOT}/benches/commit-compare.sh" drive-slice fandhe-a >/dev/null 2>&1; then echo "PASS: commit-compare.sh が不正な作業ディレクトリ・CC_ARMS を拒否"; else echo "FAIL: commit-compare.sh の作業ディレクトリ・CC_ARMS の検証"; FAIL=1; fi
CC_G="$(mktemp -d)"
git -C "${CC_G}" init -q && echo a >"${CC_G}/f" && git -C "${CC_G}" add f && git -C "${CC_G}" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false commit -q -m i
WORK=/nonexistent
eval "$(sed -n '/^worktree_clean()/,/^}/p' "${ROOT}/benches/commit-compare.sh")"
if worktree_clean "${CC_G}" t 2>/dev/null && { echo b >>"${CC_G}/f"; ! worktree_clean "${CC_G}" t 2>/dev/null; } && { git -C "${CC_G}" checkout -q f; echo u >"${CC_G}/untracked"; ! worktree_clean "${CC_G}" t 2>/dev/null; }; then echo "PASS: worktree_clean が未コミット変更・未追跡ファイルを拒否"; else echo "FAIL: worktree_clean"; FAIL=1; fi
rm -rf "${CC_G}"
if bash -n "${ROOT}/benches/pgo-bolt.sh"; then echo "PASS: pgo-bolt.sh の構文"; else echo "FAIL: pgo-bolt.sh の構文"; FAIL=1; fi
if bash -n "${ROOT}/benches/baseline-2host.sh"; then echo "PASS: baseline-2host.sh の構文"; else echo "FAIL: baseline-2host.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/baseline-2host.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: 未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: 未知サブコマンドを拒否"; fi
# M5 ラッパー: 空白・引用符・$ を含むバイナリパスでも、そのバイナリを引数ごと exec し、--print-limits は {} を返す
T="$(mktemp -d)"
trap 'rm -rf "${T}"' EXIT
mkdir -p "${T}/sp ace"
BIN="${T}/sp ace/b'in\$x"
# shellcheck disable=SC2016 # 生成するスクリプト側で展開させる
printf '#!/bin/sh\necho "got:$#:$1"\n' >"${BIN}"
chmod +x "${BIN}"
# shellcheck disable=SC1090
if (source "${ROOT}/benches/baseline-2host.sh"; write_m5_wrapper "${T}/wrap" "${BIN}") \
    && [ "$("${T}/wrap" a b)" = "got:2:a" ] && [ "$("${T}/wrap" --print-limits)" = "{}" ]; then
    echo "PASS: M5 ラッパーがバイナリパスをエスケープする"
else
    echo "FAIL: M5 ラッパーがバイナリパスをエスケープしない"; FAIL=1
fi
# source しただけでは振り分けを実行しない（未知のサブコマンド扱いで終了しない）
if (source "${ROOT}/benches/baseline-2host.sh") >/dev/null 2>&1; then echo "PASS: source では振り分けない"; else echo "FAIL: source で振り分けが走る"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_alloc_compare.py" -v; then echo "PASS: alloc_compare.py の単体検査（#1140）"; else echo "FAIL: alloc_compare.py の単体検査"; FAIL=1; fi
for s in alloc-compare.sh alloc-unsafe.sh; do
    if bash -n "${ROOT}/benches/${s}"; then echo "PASS: ${s} の構文"; else echo "FAIL: ${s} の構文"; FAIL=1; fi
done
if bash "${ROOT}/benches/alloc-compare.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: alloc-compare.sh が未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: alloc-compare.sh が未知サブコマンドを拒否"; fi
# S1 用ラッパー: 空白・引用符・$ を含むバイナリパスでも引数ごと exec し、不正なワーカ数・腕は拒否する
cat >"${T}/sp ace/spike" <<'SPIKE'
#!/bin/sh
echo "$*"
SPIKE
chmod +x "${T}/sp ace/spike"
if (source "${ROOT}/benches/baseline-2host.sh"; write_s1_wrapper "${T}/s1w" "${T}/sp ace/spike" a 2 1 1 arm-a) \
    && [ "$(BIND_ADDR=127.0.0.1:9 HOME=/h "${T}/s1w")" = "--arm a --workers 2 --pin --ac13 --count-requests off --stats-file /h/s1-stats-arm-a.json --stats-interval-secs 1 --bind 127.0.0.1:9" ]; then
    echo "PASS: S1 ラッパーがパスをエスケープし引数を組み立てる"
else
    echo "FAIL: S1 ラッパーの組み立てが不正"; FAIL=1
fi
for bad in "2; touch ${T}/pwned" "0" "-1" "abc" "" "10000"; do
    if (source "${ROOT}/benches/baseline-2host.sh"; write_s1_wrapper "${T}/s1bad" "${T}/sp ace/spike" a "${bad}" 0 0 arm-a) >/dev/null 2>&1; then
        echo "FAIL: S1 ラッパーが不正なワーカ数を受け付けた: ${bad}"; FAIL=1
    fi
done
if [ -e "${T}/pwned" ]; then echo "FAIL: ワーカ数経由でコマンドが実行された"; FAIL=1; else echo "PASS: S1 ラッパーが不正なワーカ数を拒否する"; fi
if (source "${ROOT}/benches/baseline-2host.sh"; write_s1_wrapper "${T}/s1bad" "${T}/sp ace/spike" evil 2 0 0 arm-a) >/dev/null 2>&1; then echo "FAIL: 不正な腕を受け付けた"; FAIL=1; else echo "PASS: S1 ラッパーが不正な腕を拒否する"; fi
if python3 -I "${ROOT}/scripts/tests/test_adr3_extra.py" -v; then echo "PASS: adr3_summary.py・adr3-extra.sh の単体検査（#1238）"; else echo "FAIL: adr3_summary.py・adr3-extra.sh の単体検査"; FAIL=1; fi
if bash -n "${ROOT}/benches/adr3-extra.sh"; then echo "PASS: adr3-extra.sh の構文"; else echo "FAIL: adr3-extra.sh の構文"; FAIL=1; fi
exit "${FAIL}"

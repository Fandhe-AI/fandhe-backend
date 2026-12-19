#!/usr/bin/env bash
# run-bench-baseline-tests.sh: benches/baseline-2host.sh・lib/baseline_2host.py のオフライン検査（ci.yml の unsafe-triage ジョブから呼ばれる。イシュー #1091）。
# - 合成入力で CPU 窓の集計・パーサ・版の解決を確かめる。gcloud・oha・実サーバは使わない
# - 終了コード: 0 全 PASS / 1 FAIL あり
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FAIL=0
if python3 -I "${ROOT}/scripts/tests/test_bench_baseline_2host.py" -v; then echo "PASS: baseline_2host.py の単体検査"; else echo "FAIL: baseline_2host.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_pgo_bolt.py" -v; then echo "PASS: pgo_bolt.py の単体検査"; else echo "FAIL: pgo_bolt.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_adr1_judge.py" -v; then echo "PASS: adr1_judge.py の単体検査（#1237）"; else echo "FAIL: adr1_judge.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_adr1_resume.py" -v; then echo "PASS: adr1-judge.sh run --resume が写したスイープを使い回す（#1320）"; else echo "FAIL: adr1-judge.sh run --resume の写したスイープ"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_adr1_perf.py" -v; then echo "PASS: adr1-judge.sh run の採取ありの回は計測の前に perf を試し採りする（#1334）"; else echo "FAIL: adr1-judge.sh の perf-setup"; FAIL=1; fi
if bash -n "${ROOT}/benches/adr1-judge.sh"; then echo "PASS: adr1-judge.sh の構文"; else echo "FAIL: adr1-judge.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/adr1-judge.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: adr1-judge.sh が未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: adr1-judge.sh が未知サブコマンドを拒否"; fi
if bash "${ROOT}/benches/adr1-judge.sh" run --dry-run abc-1 --out-dir /tmp/x >/dev/null 2>&1 && ! bash "${ROOT}/benches/adr1-judge.sh" run --dry-run abc-1 --out-dir ../x >/dev/null 2>&1; then echo "PASS: adr1-judge.sh run の計画表示と引数検査"; else echo "FAIL: adr1-judge.sh run の引数検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_commit_compare.py" -v; then echo "PASS: commit_compare.py の単体検査（#1263）"; else echo "FAIL: commit_compare.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_commit_compare_perf.py" -v; then echo "PASS: commit-compare.sh run --profile は計測の前に perf を試し採りする（#1330）"; else echo "FAIL: commit-compare.sh の perf-setup"; FAIL=1; fi
if bash -n "${ROOT}/benches/commit-compare.sh"; then echo "PASS: commit-compare.sh の構文"; else echo "FAIL: commit-compare.sh の構文"; FAIL=1; fi
if bash "${ROOT}/benches/commit-compare.sh" nonexistent >/dev/null 2>&1; then echo "FAIL: commit-compare.sh が未知サブコマンドを拒否しない"; FAIL=1; else echo "PASS: commit-compare.sh が未知サブコマンドを拒否"; fi
CC="${ROOT}/benches/commit-compare.sh"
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
# 正しい成果物なら unpack は成功し、番兵が作り直される
echo "xactix" >"${CC_T}/s/bin/actix"
python3 -I "${ROOT}/benches/lib/commit_compare.py" write-ref --arm "fandhe-a=${CC_A}=${CC_T}/s/bin/fandhe-a" --arm "fandhe-b=${CC_A}=${CC_T}/s/bin/fandhe-b" \
    --arm "fandhe-bb=${CC_A}=${CC_T}/s/bin/fandhe-b" --arm "actix=${CC_A}=${CC_T}/s/bin/actix" --out "${CC_T}/s/build-ref.json" 2>/dev/null
tar -C "${CC_T}/s" -czf "${CC_T}/h/commit-compare-bins.tar.gz" build-ref.json bin/fandhe-a bin/fandhe-b bin/actix
if HOME="${CC_T}/h" COMMIT_COMPARE_DIR="${CC_T}/w" bash "${CC}" unpack >/dev/null 2>&1 && cmp -s "${CC_T}/w/bin/fandhe-b" "${CC_T}/w/bin/fandhe-bb" \
    && HOME="${CC_T}/h" COMMIT_COMPARE_DIR="${CC_T}/w" bash "${CC}" verify-build >/dev/null 2>&1; then echo "PASS: commit-compare.sh unpack・verify-build の正常系"; else echo "FAIL: unpack・verify-build の正常系"; FAIL=1; fi
rm -rf "${CC_T}"
# 入力検証: 正常系（既定・追加の腕・既定の作業ディレクトリ）が通り、不正（相対パス・.. ・必須の腕の欠落・重複）が拒否されること
if [ "$(bash "${CC}" arms)" = "fandhe-a fandhe-b fandhe-bb actix" ] \
    && [ "$(CC_ARMS=fandhe-a,fandhe-b,fandhe-bb,fandhe-c,actix bash "${CC}" arms)" = "fandhe-a fandhe-b fandhe-bb fandhe-c actix" ] \
    && [ "$(COMMIT_COMPARE_DIR=/tmp/cc-x bash "${CC}" arms)" = "fandhe-a fandhe-b fandhe-bb actix" ]; then echo "PASS: commit-compare.sh が既定・追加の腕・絶対パスの作業ディレクトリで通る"; else echo "FAIL: commit-compare.sh の正常系（arms）"; FAIL=1; fi
if ! COMMIT_COMPARE_DIR=rel bash "${CC}" arms >/dev/null 2>&1 \
    && ! COMMIT_COMPARE_DIR=/tmp/../x bash "${CC}" arms >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-b,fandhe-bb bash "${CC}" arms >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-bb,actix bash "${CC}" arms >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-b,actix,actix bash "${CC}" arms >/dev/null 2>&1 \
    && ! CC_ARMS=fandhe-a,fandhe-b,Actix bash "${CC}" arms >/dev/null 2>&1; then echo "PASS: commit-compare.sh が不正な作業ディレクトリ・CC_ARMS を拒否"; else echo "FAIL: commit-compare.sh の作業ディレクトリ・CC_ARMS の検証"; FAIL=1; fi
# run の引数: 正常系（追加の腕 1 つ・実在する通常ファイルの --bins-tar）は通り、symlink の --bins-tar は拒否される。refs-check の正常系（HEAD）も通る
CC_R="$(mktemp -d)"
echo x >"${CC_R}/b.tgz" && ln -s "${CC_R}/b.tgz" "${CC_R}/l.tgz"
if bash "${CC}" run --dry-run abc-1 --out-dir "${CC_R}/o" --a "${CC_A}" --b "${CC_A}" --extra "fandhe-c=${CC_A}" --bins-tar "${CC_R}/b.tgz" --slices --sessions 30 >/dev/null 2>&1 \
    && ! bash "${CC}" run --dry-run abc-1 --out-dir "${CC_R}/o" --a "${CC_A}" --b "${CC_A}" --bins-tar "${CC_R}/l.tgz" >/dev/null 2>&1 \
    && bash "${CC}" refs-check --a HEAD --b HEAD >/dev/null 2>&1; then echo "PASS: commit-compare.sh run・refs-check の正常系と --bins-tar の検証"; else echo "FAIL: commit-compare.sh run・refs-check の引数検証"; FAIL=1; fi
rm -rf "${CC_R}"
CC_G="$(mktemp -d)"
git -C "${CC_G}" init -q && echo a >"${CC_G}/f" && git -C "${CC_G}" add f && git -C "${CC_G}" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false commit -q -m i
WORK=/nonexistent
eval "$(sed -n '/^worktree_clean()/,/^}/p' "${ROOT}/benches/commit-compare.sh")"
if worktree_clean "${CC_G}" t 2>/dev/null && { echo b >>"${CC_G}/f"; ! worktree_clean "${CC_G}" t 2>/dev/null; } && { git -C "${CC_G}" checkout -q f; echo u >"${CC_G}/untracked"; ! worktree_clean "${CC_G}" t 2>/dev/null; }; then echo "PASS: worktree_clean が未コミット変更・未追跡ファイルを拒否"; else echo "FAIL: worktree_clean"; FAIL=1; fi
rm -rf "${CC_G}"
eval "$(sed -n '/^slice_ok()/p' "${CC}")"
CC_L="$(mktemp -d)"
echo '{}' >"${CC_L}/s" && printf 'BL-META {"kind": "client_done"}\n' >"${CC_L}/c" && : >"${CC_L}/empty" && echo x >"${CC_L}/nodone"
if slice_ok "${CC_L}/c" "${CC_L}/s" && ! slice_ok "${CC_L}/c" "${CC_L}/empty" && ! slice_ok "${CC_L}/nodone" "${CC_L}/s" && ! slice_ok "${CC_L}/none" "${CC_L}/s"; then echo "PASS: slice_ok が完了したログだけを通す"; else echo "FAIL: slice_ok"; FAIL=1; fi
rm -rf "${CC_L}"
if python3 -I "${ROOT}/scripts/tests/test_bench_session_profile.py" -v; then echo "PASS: session_profile.py の単体検査（#1311）"; else echo "FAIL: session_profile.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_profile_compare.py" -v; then echo "PASS: profile_compare.py の単体検査（#1312）"; else echo "FAIL: profile_compare.py の単体検査"; FAIL=1; fi
if python3 -I "${ROOT}/scripts/tests/test_bench_lock_profile.py" -v; then echo "PASS: lock_profile.py の単体検査（#1320〜#1322）"; else echo "FAIL: lock_profile.py の単体検査"; FAIL=1; fi
# セッション別プロファイル（#1311）: 無効時の計画は従来と同一、--profile 指定時だけステップが増え、不正値は拒否される
ADR1="${ROOT}/benches/adr1-judge.sh"
ADR1_PLAN="$(bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x 2>&1)"
ADR1_PLAN_ON="$(bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --profile ab 2>&1)"
if [ "$(wc -l <<<"${ADR1_PLAN}")" -eq 6 ] && ! grep -q profile <<<"${ADR1_PLAN}" \
    && [ "$(wc -l <<<"${ADR1_PLAN_ON}")" -eq 8 ] && [ "$(grep -v 'perf-setup' <<<"${ADR1_PLAN_ON}" | head -6)" = "${ADR1_PLAN}" ] \
    && ! bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --profile yes >/dev/null 2>&1 \
    && ! bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --profile >/dev/null 2>&1; then echo "PASS: adr1-judge.sh run の --profile（無効時は計画が不変）"; else echo "FAIL: adr1-judge.sh run の --profile"; FAIL=1; fi
# 診断用のスイープ（#1322）: --sweep-only だけが再起動・採取を受け、判定の回の事前のスイープには渡せない。計画はビルドの 3 行が既定と同じ
SW_PLAN="$(bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --sweep-only --sweep-restart cell --sweep-profile on 2>&1)"
SW_PLAN_A="$(bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --sweep-only --sweep-profile on --sweep-tag-base 1000 2>&1)"
if [ "$(wc -l <<<"${SW_PLAN}")" -eq 7 ] && [ "$(head -3 <<<"${SW_PLAN}")" = "$(head -3 <<<"${ADR1_PLAN}")" ] \
    && grep -q 'restart=cell profile=on' <<<"${SW_PLAN}" && grep -q 'restart=off profile=on tag-base=1000' <<<"${SW_PLAN_A}" \
    && ! grep -q 'judge ->\|measure(sessions' <<<"${SW_PLAN}" && grep -q 'sweep-preflight.json' <<<"${SW_PLAN}"; then
    echo "PASS: adr1-judge.sh run --sweep-only の計画（判定・セッションを含まない）"
else
    echo "FAIL: adr1-judge.sh run --sweep-only の計画"; FAIL=1
fi
SW_BAD=0
for bad in "--sweep-restart cell" "--sweep-profile on" "--sweep-only --sweep-restart always" "--sweep-only --sweep-profile ab" "--sweep-only --profile on" \
    "--sweep-only --sweep-tag-base 1000" "--sweep-only --sweep-profile on --sweep-tag-base 900001" "--sweep-only --sweep-profile on --sweep-tag-base x"; do
    # shellcheck disable=SC2086 # 引数の組を語に分けて渡す
    if bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x ${bad} >/dev/null 2>&1; then echo "FAIL: adr1-judge.sh run が不正な組み合わせを受け付けた: ${bad}"; SW_BAD=1; FAIL=1; fi
done
[ "${SW_BAD}" = 1 ] || echo "PASS: adr1-judge.sh run が診断用スイープの不正な組み合わせを拒否する"
# MALLOC_ARENA_MAX（#1320）: 未指定の計画は不変、指定時だけ 1 行増える。不正値・値なし・--sweep-only との併用は終了コード 2
AR_PLAN="$(bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --malloc-arena-max 1 2>&1)"
AR_BAD=0
for bad in 0 65 01 -1 abc ""; do
    rc=0; bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x --malloc-arena-max "${bad}" >/dev/null 2>&1 || rc=$?
    [ "${rc}" -eq 2 ] || { echo "FAIL: adr1-judge.sh run --malloc-arena-max '${bad}' の終了コードが ${rc}"; AR_BAD=1; FAIL=1; }
done
for args in "--malloc-arena-max" "--malloc-arena-max 1 --sweep-only"; do
    rc=0
    # shellcheck disable=SC2086 # 引数の組を語に分けて渡す
    bash "${ADR1}" run --dry-run abc-1 --out-dir /tmp/x ${args} >/dev/null 2>&1 || rc=$?
    [ "${rc}" -eq 2 ] || { echo "FAIL: adr1-judge.sh run ${args} の終了コードが ${rc}"; AR_BAD=1; FAIL=1; }
done
if [ "${AR_BAD}" = 0 ] && [ "$(wc -l <<<"${AR_PLAN}")" -eq 7 ] && [ "$(head -6 <<<"${AR_PLAN}")" = "${ADR1_PLAN}" ] && grep -q 'malloc-arena-max=1' <<<"${AR_PLAN}" \
    && ! grep -q 'malloc' <<<"${ADR1_PLAN}"; then
    echo "PASS: adr1-judge.sh run の --malloc-arena-max（未指定は計画が不変、不正値は終了コード 2）"
else
    echo "FAIL: adr1-judge.sh run の --malloc-arena-max"; FAIL=1
fi
# --resume: 通常のスイープを、再起動・採取ありの要求で再利用しない（run と同じ引数の形で sweep-check を呼ぶ）
SWC="$(mktemp -d)"
printf 'BL-META {"kind":"client","args":{"sessions":0}}\nBL-META {"kind":"client_done"}\n' >"${SWC}/plain.out"
printf 'BL-META {"kind":"client","args":{"sessions":0,"restart":"cell","profile":"on","profile_tag_base":1000}}\nBL-META {"kind":"client_done"}\n' >"${SWC}/diag.out"
swc() { python3 -I "${ROOT}/benches/lib/adr1_judge.py" sweep-check --client-out "$1" --restart "$2" --profile "$3" --tag-base "$4" >/dev/null 2>&1; }
if swc "${SWC}/plain.out" off off 0 && ! swc "${SWC}/plain.out" cell off 0 && ! swc "${SWC}/plain.out" off on 0 \
    && swc "${SWC}/diag.out" cell on 1000 && ! swc "${SWC}/diag.out" cell on 2000 && ! swc "${SWC}/diag.out" off off 0; then
    echo "PASS: adr1-judge.sh run --resume が設定の違うスイープを再利用しない（sweep-check）"
else
    echo "FAIL: sweep-check"; FAIL=1
fi
rm -rf "${SWC}"
CC_PLAN="$(bash "${CC}" run --dry-run abc-1 --out-dir /tmp/x --a "${CC_A}" --b "${CC_A}" 2>&1)"
CC_PLAN_ON="$(bash "${CC}" run --dry-run abc-1 --out-dir /tmp/x --a "${CC_A}" --b "${CC_A}" --profile on 2>&1)"
if ! grep -q profile <<<"${CC_PLAN}" && [ "$(wc -l <<<"${CC_PLAN_ON}")" -eq $(($(wc -l <<<"${CC_PLAN}") + 2)) ] && ! grep -q 'perf-setup' <<<"${CC_PLAN}" && grep -q 'perf-setup' <<<"${CC_PLAN_ON}" \
    && ! bash "${CC}" run --dry-run abc-1 --out-dir /tmp/x --a "${CC_A}" --b "${CC_A}" --profile x >/dev/null 2>&1; then echo "PASS: commit-compare.sh run の --profile（無効時は計画が不変）"; else echo "FAIL: commit-compare.sh run の --profile"; FAIL=1; fi
# profile-pack: 偽の HOME 配下の実ディレクトリを tar にし、files=N sha256=H を出し、perf.data は既定で含めない
PP="$(cd "$(mktemp -d)" && pwd -P)"
mkdir -p "${PP}/bench-profile/20260101T000000Z/s0001-large-rc/fandhe"
for f in profile.json stacks.folded.gz vm.json perf.data meta.json; do echo "{}" >"${PP}/bench-profile/20260101T000000Z/s0001-large-rc/fandhe/${f}"; done
PP_OUT="$(HOME="${PP}" bash "${ROOT}/benches/baseline-2host.sh" profile-pack --out "${PP}/o.tar.gz" 2>&1)"
if grep -Eq '^files=3 sha256=[0-9a-f]{64}$' <<<"${PP_OUT}" && ! tar -tzf "${PP}/o.tar.gz" | grep -Eq 'perf.data|meta.json' \
    && [ "$(sed -n 's/.*sha256=//p' <<<"${PP_OUT}")" = "$(sha256sum "${PP}/o.tar.gz" 2>/dev/null | cut -d' ' -f1 || shasum -a 256 "${PP}/o.tar.gz" | cut -d' ' -f1)" ] \
    && ! HOME="${PP}" bash "${ROOT}/benches/baseline-2host.sh" profile-pack --out "${PP}/o.tar.gz" >/dev/null 2>&1; then echo "PASS: profile-pack の出力形式と既定の除外"; else echo "FAIL: profile-pack: ${PP_OUT}"; FAIL=1; fi
rm -rf "${PP}"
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
# セッション方式（#1321）: 計画は large-rc・c=256・4 腕・指定のセッション数で、--profile のときだけ serve --profile と回収が増える。端数・不正値は拒否
AC="${ROOT}/benches/alloc-compare.sh"
AC_PLAN="$(bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 16 2>&1)"
AC_PLAN_ON="$(bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 16 --profile on 2>&1)"
if grep -q 'sessions x16, arms=glibc,glibcaa,mimalloc,jemalloc, large-rc, c=256' <<<"${AC_PLAN}" && ! grep -q -- '--profile\|profile(' <<<"${AC_PLAN}" \
    && grep -q "serve --max-seconds [0-9]* --profile'" <<<"${AC_PLAN_ON}" && grep -q 'profile/large-rc.tar.gz' <<<"${AC_PLAN_ON}" \
    && grep -q 'sessions x40,' <<<"$(bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x 2>&1)"; then echo "PASS: alloc-compare.sh run の計画（セッション方式・--profile）"; else echo "FAIL: alloc-compare.sh run の計画"; FAIL=1; fi
if ! bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 12 >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 0 >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run abc-1 --out-dir ../x >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --profile yes >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run 'a b' --out-dir /tmp/x >/dev/null 2>&1 \
    && ! ALLOC_SESSIONS=6 bash "${AC}" drive-sessions >/dev/null 2>&1; then echo "PASS: alloc-compare.sh が端数のセッション数・不正な引数を拒否"; else echo "FAIL: alloc-compare.sh の引数検査"; FAIL=1; fi
# 寿命の上限（14400 秒）を超えるセッション数はビルド前に拒否する。境界: 採取ありは 88 まで、採取なしは 184 まで
if bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 88 --profile on >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 96 --profile on >/dev/null 2>&1 \
    && bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 184 >/dev/null 2>&1 \
    && ! bash "${AC}" run --dry-run abc-1 --out-dir /tmp/x --sessions 192 >/dev/null 2>&1; then echo "PASS: alloc-compare.sh run が寿命の上限を超えるセッション数を拒否"; else echo "FAIL: alloc-compare.sh run の寿命の上限"; FAIL=1; fi
# --profile のときだけ、計測の前に perf-setup が入る
if grep -q 'perf-setup' <<<"${AC_PLAN_ON}" && ! grep -q 'perf-setup' <<<"${AC_PLAN}" \
    && [ "$(grep -n 'perf-setup' <<<"${AC_PLAN_ON}" | cut -d: -f1)" -lt "$(grep -n 'measure(' <<<"${AC_PLAN_ON}" | cut -d: -f1)" ]; then echo "PASS: alloc-compare.sh run --profile は計測の前に perf を準備する"; else echo "FAIL: alloc-compare.sh run の perf 準備"; FAIL=1; fi
# 番兵の来歴: 4 腕とも 64 桁の 16 進で glibcaa = glibc のときだけ通す。空・欠落・重複・不一致・不正な形式は失敗
AC_T="$(mktemp -d)"
AC_H1="$(printf 'a%.0s' $(seq 64))"; AC_H2="$(printf 'b%.0s' $(seq 64))"
# shellcheck disable=SC1090 # 検査対象のスクリプトを source して関数を呼ぶ
ac_sha() { (source "${AC}" && check_build_sha "$1") >/dev/null 2>&1; }
printf '%s  glibc\n%s  glibcaa\n%s  mimalloc\n%s  jemalloc\n' "${AC_H1}" "${AC_H1}" "${AC_H2}" "${AC_H2}" >"${AC_T}/ok"
: >"${AC_T}/empty"
printf '  glibc\n  glibcaa\n%s  mimalloc\n%s  jemalloc\n' "${AC_H2}" "${AC_H2}" >"${AC_T}/blank"
printf '%s  glibc\n%s  glibcaa\n%s  mimalloc\n%s  jemalloc\n' "${AC_H1}" "${AC_H2}" "${AC_H2}" "${AC_H2}" >"${AC_T}/diff"
printf '%s  glibc\n%s  glibcaa\n%s  mimalloc\n' "${AC_H1}" "${AC_H1}" "${AC_H2}" >"${AC_T}/missing"
printf '%s  glibc\n%s  glibcaa\n%s  mimalloc\n%s  jemalloc\n' "${AC_H1:0:12}" "${AC_H1:0:12}" "${AC_H2}" "${AC_H2}" >"${AC_T}/short"
{ cat "${AC_T}/ok"; printf '%s  glibcaa\n' "${AC_H1}"; } >"${AC_T}/dup"
if ac_sha "${AC_T}/ok" && ! ac_sha "${AC_T}/empty" && ! ac_sha "${AC_T}/blank" && ! ac_sha "${AC_T}/diff" \
    && ! ac_sha "${AC_T}/missing" && ! ac_sha "${AC_T}/short" && ! ac_sha "${AC_T}/dup"; then echo "PASS: alloc-compare.sh の来歴検査（空・欠落・重複・不一致を拒否）"; else echo "FAIL: alloc-compare.sh の来歴検査"; FAIL=1; fi
rm -f "${AC_T}"/ok "${AC_T}"/empty "${AC_T}"/blank "${AC_T}"/diff "${AC_T}"/missing "${AC_T}"/short "${AC_T}"/dup && rmdir "${AC_T}"
# perf_setup（lib/perf-setup.sh）: baseline-2host.sh と alloc-compare.sh の両方が同じ関数を使い、手順を重複させない。偽の sudo で呼び出しを確かめる
PS_T="$(mktemp -d)"
printf '#!/bin/sh\necho "$*" >>"%s/log"\n' "${PS_T}" >"${PS_T}/sudo"; chmod +x "${PS_T}/sudo"
# shellcheck disable=SC2016 # 子の bash 側で展開させる
env "PATH=${PS_T}:/usr/bin:/bin" bash -c 'source "$1"; perf_setup' _ "${ROOT}/benches/lib/perf-setup.sh" 2>/dev/null
if grep -q "^apt-get install -y -qq linux-tools-$(uname -r) linux-tools-common$" "${PS_T}/log" \
    && grep -q '^sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0$' "${PS_T}/log" \
    && [ "$(grep -c 'perf_setup$' "${ROOT}/benches/baseline-2host.sh")" -eq 2 ] && grep -q '^    perf_setup$' "${ROOT}/benches/alloc-compare.sh" \
    && ! grep -q 'apt-get install.*linux-tools' "${ROOT}/benches/baseline-2host.sh" "${ROOT}/benches/alloc-compare.sh"; then echo "PASS: perf_setup の手順と共有（baseline-2host.sh・alloc-compare.sh）"; else echo "FAIL: perf_setup"; FAIL=1; fi
rm -f "${PS_T}/sudo" "${PS_T}/log" && rmdir "${PS_T}"
# perf_probe: serve と同じイベント・CPU 指定で試し採りし、失敗（権限不足等）・空のデータ・サンプル 0 件は失敗、サンプルを読み出せたときだけ成功。一時ファイルは残さない
PP_T="$(mktemp -d)"
mkdir -p "${PP_T}/ok" "${PP_T}/ng" "${PP_T}/empty" "${PP_T}/zero" "${PP_T}/tmp"
# shellcheck disable=SC2016 # 偽の perf 側で展開させる
printf '#!/bin/sh\nif [ "$1" = script ]; then echo "    0 "; exit 0; fi\necho "$*" >"%s/args"\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && { echo data >"$2"; echo old >"$2.old"; }; shift; done\n' "${PP_T}" >"${PP_T}/ok/perf"
printf '#!/bin/sh\necho "perf_event_paranoid" >&2\nexit 255\n' >"${PP_T}/ng/perf"
printf '#!/bin/sh\nexit 0\n' >"${PP_T}/empty/perf"
# サンプル 0 件: 記録は成功しデータも空でないが、perf script は何も出さずに 0 で終わる
# shellcheck disable=SC2016 # 偽の perf 側で展開させる
printf '#!/bin/sh\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && echo header >"$2"; shift; done\nexit 0\n' >"${PP_T}/zero/perf"
chmod +x "${PP_T}"/ok/perf "${PP_T}"/ng/perf "${PP_T}"/empty/perf "${PP_T}"/zero/perf
# shellcheck disable=SC2016 # 子の bash 側で展開させる
pp() { env "PATH=$1:/usr/bin:/bin" "TMPDIR=${PP_T}/tmp" bash -c 'source "$1" && perf_probe 1,2' _ "${AC}" >/dev/null 2>&1; }
if pp "${PP_T}/ok" && grep -q '^record -q -a -C 1,2 -e cpu-clock -F 499 -g -o .* -- sleep 1$' "${PP_T}/args" \
    && ! pp "${PP_T}/ng" && ! pp "${PP_T}/empty" && ! pp "${PP_T}/zero" && [ -z "$(ls -A "${PP_T}/tmp")" ]; then echo "PASS: alloc-compare.sh の perf 試し採り（失敗・空・サンプル 0 件は拒否、一時ファイルを残さない）"; else echo "FAIL: alloc-compare.sh の perf 試し採り"; FAIL=1; fi
rm -f "${PP_T}"/ok/perf "${PP_T}"/ng/perf "${PP_T}"/empty/perf "${PP_T}"/zero/perf "${PP_T}/args"
rmdir "${PP_T}"/ok "${PP_T}"/ng "${PP_T}"/empty "${PP_T}"/zero "${PP_T}"/tmp "${PP_T}"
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

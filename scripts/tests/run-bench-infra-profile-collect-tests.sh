#!/usr/bin/env bash
# benches/infra/run.sh collect-profile のオフライン・セルフテスト（イシュー #1214）。
# gcloud は偽物に差し替え、ssh は VM ごとの偽 HOME での bash -c、scp はファイルコピーにする。GCP には触れない。
# 実行: bash scripts/tests/run-bench-infra-profile-collect-tests.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RUN="${ROOT}/benches/infra/run.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
PASS=0
FAIL=0
ok() { echo "PASS: $1"; PASS=$((PASS + 1)); }
ng() { echo "FAIL: $1" >&2; FAIL=$((FAIL + 1)); }
check() { if "${@:2}"; then ok "$1"; else ng "$1"; fi; }

BIN="${TMP}/bin"
VMS="${TMP}/vms"
OUTB="${TMP}/out"
LOG="${TMP}/calls.log"
mkdir -p "${BIN}" "${VMS}/fandhe-bench-rtest-server" "${OUTB}"
cat >"${BIN}/gcloud" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"${STUB_LOG}"
args=("$@")
i=0
while ((i < ${#args[@]})); do
  case "${args[$i]}" in
    --project | --zone) i=$((i + 2)) ;;
    --quiet | --tunnel-through-iap) i=$((i + 1)) ;;
    *) break ;;
  esac
done
sub="${args[$i]} ${args[$((i + 1))]}"
rest=("${args[@]:$((i + 2))}")
case "${sub}" in
  "compute ssh")
    vm="${rest[0]}"
    cmd=""
    for a in "${rest[@]}"; do [[ "$a" == --command=* ]] && cmd="${a#--command=}"; done
    vh="${STUB_VMS}/${vm}"
    out="$(cd "${vh}" && HOME="${vh}" bash -c "${cmd}")" || exit $?
    if [[ -n "${STUB_TAR_OVERRIDE:-}" ]]; then
      cp "${STUB_TAR_OVERRIDE}" "${vh}/profile-collect.tar"
      if command -v sha256sum >/dev/null 2>&1; then th="$(sha256sum "${vh}/profile-collect.tar" | cut -d' ' -f1)"; else th="$(shasum -a 256 "${vh}/profile-collect.tar" | cut -d' ' -f1)"; fi
      out="files=${STUB_FILES:-1} sha256=${th}"
    fi
    [[ -z "${STUB_SHA_BAD:-}" ]] || out="$(sed -E 's/sha256=[0-9a-f]{64}/sha256=0000000000000000000000000000000000000000000000000000000000000000/' <<<"${out}")"
    [[ -z "${STUB_FILES_BAD:-}" ]] || out="$(sed -E 's/files=[0-9]+/files=99/' <<<"${out}")"
    printf '%s\n' "${out}"
    ;;
  "compute scp")
    [[ -z "${STUB_SCP_FAIL:-}" ]] || exit 1
    src="${rest[0]}"
    dst="${rest[1]}"
    vm="${src%%:*}"
    cp "${STUB_VMS}/${vm}/${src#*:}" "${dst}"
    ;;
  "compute instances") if [[ "${rest[*]}" == *machineType* ]]; then echo c4-standard-8; else echo STANDARD; fi ;;
esac
exit 0
STUB
chmod +x "${BIN}/gcloud"

runner() {
  env PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" STUB_VMS="${VMS}" BENCH_INFRA_OUT_BASE="${OUTB}" \
    BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b BENCH_RUN_ID=rtest "$@"
}
VMH="${VMS}/fandhe-bench-rtest-server"
DEST="${OUTB}/rtest/profile-l1"
fresh() {
  : >"${LOG}"
  rm -rf "${VMH}" "${OUTB}"
  mkdir -p "${VMH}/prof/raw/sub" "${OUTB}"
  echo '{"perf_event":"cycles:u"}' >"${VMH}/prof/raw/environment.json"
  echo '{"rps":1}' >"${VMH}/prof/raw/fandhe-w1-r1.json"
  echo 'a;b 1' >"${VMH}/prof/raw/fandhe-w1-r1.folded.txt"
  echo x >"${VMH}/prof/raw/sub/x.txt"
  echo '{}' >"${VMH}/prof/summary.json"
}

# 正常系
fresh
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "正常系: 成功" test $? -eq 0
same=1
for f in raw/environment.json raw/fandhe-w1-r1.json raw/fandhe-w1-r1.folded.txt raw/sub/x.txt summary.json; do
  [[ "$(cksum <"${VMH}/prof/${f}")" == "$(cksum <"${DEST}/${f}" 2>/dev/null)" ]] || same=0
done
check "正常系: 回収したファイルが元と一致" test "${same}" -eq 1
check "正常系: infra-config.json がある" test -f "${DEST}/infra-config.json"
check "正常系: infra-config.json に PMU 実測が入る" grep -q '"observed": "standard"' "${DEST}/infra-config.json"
check "正常系: マシン種は VM の実測値" grep -q '"server_machine": "c4-standard-8"' "${DEST}/infra-config.json"
check "正常系: 環境変数由来の項目は null" grep -q '"boot_disk_type": null' "${DEST}/infra-config.json"
check "正常系: VM 上で gzip 圧縮して梱包する（無圧縮の数 GB を IAP で運ばない）" grep -q -- "tar --null -czf" "${LOG}"
check "正常系: VM 上の tar を削除する" test ! -e "${VMH}/profile-collect.tar"
check "正常系: 一時ディレクトリが残らない" bash -c "! ls -A '${OUTB}/rtest' | grep -q '^\\.profile-l1'"

# run_id は引数の run-id で記録する（BENCH_RUN_ID 未設定・別値でも）
fresh
env -u BENCH_RUN_ID PATH="${BIN}:${PATH}" STUB_LOG="${LOG}" STUB_VMS="${VMS}" BENCH_INFRA_OUT_BASE="${OUTB}" \
  BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "BENCH_RUN_ID 未設定でも run_id は引数と一致" grep -q '"run_id": "rtest"' "${DEST}/infra-config.json"
fresh
runner BENCH_RUN_ID='x"y' bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "BENCH_RUN_ID が別値でも run_id は引数と一致" grep -q '"run_id": "rtest"' "${DEST}/infra-config.json"
fresh
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1

# 上書きしない
echo keep >"${DEST}/keep.txt"
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "回収先が既にあれば exit 2" test $? -eq 2
check "既存の回収先は変わらない" test "$(cat "${DEST}/keep.txt")" = keep

# raw が無い
fresh
rm -rf "${VMH}/prof/raw"
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "raw が無ければ非 0" test $? -ne 0
check "raw が無ければ回収先も一時ディレクトリも残らない" test ! -e "${DEST}" -a -z "$(ls -A "${OUTB}/rtest" 2>/dev/null)"

# VM の raw 内の symlink は梱包されない
fresh
ln -s /etc/hosts "${VMH}/prof/raw/link.txt"
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "symlink を含む raw でも成功" test $? -eq 0
check "回収先に symlink が無い" test -z "$(find "${DEST}" -type l)"

# 細工した tar
mk_tar() { # <名前> <種別 file|link|dir> <tar パス>
  python3 -I - "$1" "$2" "$3" <<'PY'
import sys, tarfile, io
name, kind, out = sys.argv[1:4]
with tarfile.open(out, "w:gz") as t:
    ti = tarfile.TarInfo(name)
    if kind == "file":
        data = b"x"
        ti.size = 1
        t.addfile(ti, io.BytesIO(data))
    elif kind == "link":
        ti.type = tarfile.SYMTYPE
        ti.linkname = "/etc/hosts"
        t.addfile(ti)
    else:
        ti.type = tarfile.DIRTYPE
        t.addfile(ti)
PY
}
for case in "../evil:file" "/abs/evil:file" "raw/link:link" "raw/d:dir" "etc/passwd:file"; do
  name="${case%%:*}"
  kind="${case##*:}"
  fresh
  mk_tar "${name}" "${kind}" "${TMP}/evil.tar"
  runner STUB_TAR_OVERRIDE="${TMP}/evil.tar" bash "${RUN}" collect-profile rtest prof 2>"${TMP}/err.txt" >/dev/null
  check "細工した tar（${name}, ${kind}）は非 0" test $? -ne 0
  check "細工した tar（${name}, ${kind}）は照合で拒否された" grep -q 'tar に' "${TMP}/err.txt"
  check "細工した tar（${name}, ${kind}）で何も作られない" test ! -e "${DEST}" -a ! -e "${OUTB}/evil" -a ! -e "${TMP}/evil" -a ! -e /abs/evil
  check "細工した tar（${name}, ${kind}）で一時ディレクトリが残らない" test -z "$(ls -A "${OUTB}/rtest" 2>/dev/null)"
done

# 照合失敗
fresh
runner STUB_SHA_BAD=1 bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "sha256 不一致は非 0" test $? -ne 0
check "sha256 不一致で回収先が残らない" test ! -e "${DEST}"
fresh
runner STUB_FILES_BAD=1 bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "件数不一致は非 0" test $? -ne 0
check "件数不一致で回収先が残らない" test ! -e "${DEST}"
fresh
runner STUB_SCP_FAIL=1 bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "scp 失敗は非 0" test $? -ne 0
check "scp 失敗で回収先・一時ディレクトリが残らない" test ! -e "${DEST}" -a -z "$(ls -A "${OUTB}/rtest" 2>/dev/null)"
runner bash "${RUN}" collect-profile rtest prof >/dev/null 2>&1
check "失敗後に同じコマンドを再実行できる" test $? -eq 0

# 引数の不正は gcloud を呼ばない
for bad in "../x" "/abs" "a;b"; do
  fresh
  runner bash "${RUN}" collect-profile rtest "${bad}" >/dev/null 2>&1
  check "VM パス '${bad}' は exit 2" test $? -eq 2
  check "VM パス '${bad}' で gcloud を呼ばない" test ! -s "${LOG}"
done
fresh
runner bash "${RUN}" collect-profile rtest prof admin >/dev/null 2>&1
check "役割 admin は exit 2" test $? -eq 2
check "役割 admin で gcloud を呼ばない" test ! -s "${LOG}"

# dry-run
fresh
out="$(env PATH="/usr/bin:/bin" BENCH_INFRA_OUT_BASE="${OUTB}" BENCH_GCP_PROJECT=example-proj BENCH_GCP_ZONE=asia-northeast1-b \
  bash "${RUN}" --dry-run collect-profile rtest prof 2>&1)"
check "dry-run: ssh と scp を表示" bash -c "grep -q 'compute ssh' <<<\"\${1}\" && grep -q 'compute scp' <<<\"\${1}\"" _ "${out}"
check "dry-run: 手元にファイルを作らない" test -z "$(ls -A "${OUTB}")"

if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck 警告 0" shellcheck -x "${RUN}" "${BASH_SOURCE[0]}"
else
  echo "SKIP: shellcheck 未導入"
fi
echo "== PASS=${PASS} FAIL=${FAIL}"
[[ "${FAIL}" -eq 0 ]]

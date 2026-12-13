#!/usr/bin/env bash
# m5-reconnect-spawn.sh: accept ループを worker へ spawn した reject-server（変種）と基準を、
# 診断（m5-reconnect-diag.sh）と実ハーネス（bench-reject.sh）で比べる（#1107）。
# 使い捨て VM の ~/fandhe-backend で m5-reconnect-diag.sh の後に実行する（基準のビルドを再利用する）。
# 変種はチェックアウトを一時的に書き換えてビルドし、ビルド後に戻す。出力は ~/m5diag2（と .tar.gz）。
set -euo pipefail
REPO="${HOME}/fandhe-backend"
# shellcheck disable=SC1091
source "${HOME}/.cargo/env"
ulimit -n 65536
# 診断・ハーネスの双方へ同じ CPU 割り当てを渡す（診断スクリプトも同じ環境変数を読む）。
export SRV_CPUS="${SRV_CPUS:-0,4}" LG_CPUS="${LG_CPUS:-1-3,5-7}" OBS_CPU="${OBS_CPU:-7}"
B="${HOME}/bin-base"; V="${HOME}/bin-spawn"; mkdir -p "$B" "$V"
cp "${REPO}/benches/reject/target/release/reject-server" "${REPO}/benches/reject/target/release/reject-load" "$B/"
f="${REPO}/benches/reject/src/bin/reject-server.rs"
grep -q '^    bound.run().await$' "$f"
# 書き換えた source はビルドの成否によらず戻す。
trap 'git -C "${REPO}" checkout -- benches/reject/src/bin/reject-server.rs' EXIT
sed -i 's|^    bound.run().await$|    tokio::spawn(async move { bound.run().await }).await.map_err(std::io::Error::other)?|' "$f"
cargo build --release --locked --manifest-path "${REPO}/benches/reject/Cargo.toml" >"${HOME}/build-spawn.log" 2>&1
cp "${REPO}/benches/reject/target/release/reject-server" "$V/"
cp "$B/reject-load" "$V/"
git -C "${REPO}" checkout -- benches/reject/src/bin/reject-server.rs
sha256sum "$B"/* "$V"/* >"${HOME}/bins.sha256"
D="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/m5-reconnect-diag.sh"
SEL='^(ka_401_c256|re_413_c256_[abc]|re_400_c256|re_health_c256|re_413_c1024)$'
BIN_DIR="$V" ONLY="$SEL" bash "$D" "${HOME}/m5diag2/spawn"
BIN_DIR="$B" ONLY='^(re_413_c256_tokio1|re_413_c256_[ab])$' bash "$D" "${HOME}/m5diag2/base"
for k in base spawn; do
  d="$B"; [ "$k" = spawn ] && d="$V"
  printf 'SERVER_CPUS=%s\nLOADGEN_CPUS=%s\n' "${SRV_CPUS}" "${LG_CPUS}" >"${HOME}/m5diag2/harness-$k.args"
  PATHS="gate_401 payload_too_large_413 malformed_400" CONNECTIONS_SWEEP="128 256" SERVER_CPUS="${SRV_CPUS}" LOADGEN_CPUS="${LG_CPUS}" \
    SKIP_BUILD=1 REJECT_SERVER_BIN="$d/reject-server" REJECT_LOAD_BIN="$d/reject-load" OUT_DIR="${HOME}/m5diag2/harness-$k" \
    taskset -c "${OBS_CPU}" bash "${REPO}/benches/bench-reject.sh" >"${HOME}/m5diag2/harness-$k.log" 2>&1 || echo "harness $k rc=$?" >>"${HOME}/m5diag2/errors.txt"
done
cp "${HOME}/bins.sha256" "${HOME}/m5diag2/"
# 診断スクリプトが出力ごとに作る tar は、まとめの tar に二重に入れない。
rm -f "${HOME}/m5diag2/spawn.tar.gz" "${HOME}/m5diag2/base.tar.gz"
tar -C "${HOME}" -czf "${HOME}/m5diag2.tar.gz" m5diag2
echo "完了"

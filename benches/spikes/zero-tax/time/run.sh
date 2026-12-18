#!/usr/bin/env bash
# run.sh: S3 時刻取得スパイクのパッチを一時ディレクトリへ適用し、テスト・計数・ベンチ用ビルドを行う。
# - 前提: git 管理下で実行。ネットワーク不要。作業ツリーの crates/ は変更しない
# - 終了コード: 0 成功 / 1 パッチ適用・検査・テストの失敗 / 2 使い方の誤り
# 使い方: run.sh [--base REV] [--layer base|instrument|time] [--test] [--count]
#                [--build-bench OUTDIR] [--keep]
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(git -C "$here" rev-parse --show-toplevel)"
base_rev="$(tr -d '[:space:]' <"$here/BASE_REV")"
layer="time"
do_test=0
do_count=0
bench_out=""
keep=0

usage() {
  sed -n '2,6p' "${BASH_SOURCE[0]}" >&2
  exit 2
}

while [ $# -gt 0 ]; do
  case "$1" in
    --base) [ $# -ge 2 ] || usage; base_rev="$2"; shift 2 ;;
    --layer) [ $# -ge 2 ] || usage; layer="$2"; shift 2 ;;
    --test) do_test=1; shift ;;
    --count) do_count=1; shift ;;
    --build-bench) [ $# -ge 2 ] || usage; bench_out="$2"; shift 2 ;;
    --keep) keep=1; shift ;;
    *) usage ;;
  esac
done
case "$layer" in base | instrument | time) ;; *) usage ;; esac
# テスト後に cd するため、相対パスだと出力先がずれる。解析直後に絶対パスへ揃える。
if [ -n "$bench_out" ]; then
  case "$bench_out" in /*) ;; *) bench_out="$PWD/$bench_out" ;; esac
fi

rev="$(git -C "$repo" rev-parse --verify "${base_rev}^{commit}")"

# 層ごとに適用するパッチ（00 は計数と純関数化のみで挙動不変、01 が時刻の共有）。
patches_for() {
  case "$1" in
    base) ;;
    instrument) echo "$here/00-baseline-instrument.patch" ;;
    time) echo "$here/00-baseline-instrument.patch"; echo "$here/01-share-now.patch" ;;
  esac
}

# 展開先の作成と後始末。
tmp_root="$(mktemp -d)"
cleanup() {
  if [ "$keep" -eq 1 ]; then
    echo "kept: $tmp_root" >&2
  else
    rm -rf "$tmp_root"
  fi
}
trap cleanup EXIT

# 層 $1 を $2 へ展開して適用する。適用できなければ非 0 で止める（fail-closed）。
prepare() {
  local l="$1" dir="$2" p
  mkdir -p "$dir"
  git -C "$repo" archive "$rev" | tar -x -C "$dir"
  # 展開先が別の git 作業ツリー内（TMPDIR 配下等）だと `git apply` が無言で何も当てずに 0 を返す。
  # 独立したリポジトリにして、パッチ未適用のまま通る fail-open を避ける。
  git -C "$dir" init -q
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    if ! git -C "$dir" apply --check "$p" 2>&1; then
      echo "error: $(basename "$p") が $rev に当たらない（BASE_REV の更新が必要）" >&2
      exit 1
    fi
    git -C "$dir" apply "$p"
  done < <(patches_for "$l")
  # 適用結果の確認（00 が作る入口が無ければ失敗させる）。
  if [ "$l" != base ] && [ ! -f "$dir/crates/core/src/clock.rs" ]; then
    echo "error: パッチ適用後に crates/core/src/clock.rs が無い" >&2
    exit 1
  fi
}

target="${CARGO_TARGET_DIR:-$tmp_root/target}"
# ビルドは別ディレクトリで行うため、相対パスだと取り出し元とずれる。絶対パスへ揃える。
case "$target" in /*) ;; *) target="$PWD/$target" ;; esac
export CARGO_TARGET_DIR="$target"

if [ "$layer" = base ] && [ "$do_count" -eq 1 ]; then
  echo "error: base 層には計数テストが無い（--layer instrument か time を使う）" >&2
  exit 2
fi

if [ "$do_test" -eq 1 ] || [ "$do_count" -eq 1 ]; then
  work="$tmp_root/work-$layer"
  prepare "$layer" "$work"
  cd "$work"
  if [ "$do_test" -eq 1 ]; then
    cargo fmt --all --check
    cargo clippy -p fandhe-backend-core --all-targets -- -D warnings
    # rebind_serves_connection_racing_with_swap は macOS で不定期に落ちた旧統合テスト
    # （#1307 で決定的な単体テストへ置き換えて削除）。展開した base にまだ残っている
    # ときだけ、本体から除外して最大 3 回の再試行で別に確かめる。
    flaky=rebind_serves_connection_racing_with_swap
    if grep -q "fn $flaky" crates/core/tests/rebind.rs 2>/dev/null; then
      has_flaky=1
    else
      has_flaky=0
    fi
    local_test() {
      if [ "$has_flaky" -eq 1 ]; then
        cargo test -p fandhe-backend-core "$@" -- --skip "$flaky"
      else
        cargo test -p fandhe-backend-core "$@"
      fi
    }
    local_test
    local_test --features cors
    local_test --features compression
    local_test --features cors,compression
    if [ "$has_flaky" -eq 1 ]; then
      ok=0
      for _ in 1 2 3; do
        if cargo test -p fandhe-backend-core --test rebind -- "$flaky"; then
          ok=1
          break
        fi
      done
      [ "$ok" -eq 1 ] || { echo "error: $flaky が 3 回とも失敗" >&2; exit 1; }
    fi
  fi
  if [ "$do_count" -eq 1 ]; then
    # 期待値は (接続あたり単調, リクエストあたり単調, リクエストあたり壁時計)。
    # 失敗時に実測値が left に出る。成功すれば表明値（= 下の表示）が実測と一致している。
    cargo test -p fandhe-backend-core --lib clock_reads -- --nocapture
    grep -n "const EXPECT_" crates/core/src/server.rs
  fi
  cd "$repo"
fi

if [ -n "$bench_out" ]; then
  mkdir -p "$bench_out"
  for l in base time; do
    work="$tmp_root/bench-$l"
    prepare "$l" "$work"
    (cd "$work" && cargo build --release -p fandhe-backend-core --example core-bench)
    cp "$target/release/examples/core-bench" "$bench_out/$([ "$l" = base ] && echo base || echo s3-time)"
  done
  echo "built: $bench_out/base $bench_out/s3-time"
fi

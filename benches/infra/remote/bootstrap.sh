#!/usr/bin/env bash
# 使い捨て VM 上でのみ実行する準備スクリプト（手元の機械では実行しない）。
# 使い方: bootstrap.sh <40桁のコミット SHA> <https の clone URL>
set -euo pipefail

sha="${1:-}"
url="${2:-}"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || { echo "SHA が不正です" >&2; exit 2; }
[[ "$url" =~ ^https://github\.com/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || { echo "URL が不正です" >&2; exit 2; }

export DEBIAN_FRONTEND=noninteractive
sudo apt-get update -qq
sudo apt-get install -y -qq git jq curl build-essential pkg-config ca-certificates

if [[ ! -d "$HOME/fandhe-backend/.git" ]]; then
  git clone --quiet "$url" "$HOME/fandhe-backend"
fi
cd "$HOME/fandhe-backend"
git fetch --quiet origin "$sha" || git fetch --quiet origin
git checkout --quiet --detach "$sha"

if ! command -v rustup >/dev/null 2>&1 && [[ ! -x "$HOME/.cargo/bin/rustup" ]]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
# shellcheck disable=SC1091
source "$HOME/.cargo/env"
rustup show >/dev/null # rust-toolchain.toml に従い導入される
echo "bootstrap 完了: ${sha}"

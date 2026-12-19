#!/usr/bin/env bash
# benches の各スクリプトが source する sha256 の算出（直接実行しない）。
# sha256_of <ファイル>: 16 進の sha256 だけを標準出力へ出す。Linux は sha256sum、macOS は shasum を使う
sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

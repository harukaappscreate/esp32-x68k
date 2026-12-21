#!/bin/sh
# Copyright (c) 2026 haruka_apps. MIT License.
# SingleStepTests/m68000 (MIT) を third_party/ に取得する（約 140MB、同梱しない）。
set -e
cd "$(dirname "$0")/.."
mkdir -p third_party
if [ ! -d third_party/m68000 ]; then
    git clone --depth 1 https://github.com/SingleStepTests/m68000.git third_party/m68000
fi
echo "実行: cargo run --release -p m68k --example sst --features m68k/ae-timing -- third_party/m68000/v1"

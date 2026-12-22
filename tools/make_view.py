#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Compile crates/x68k-view to WebAssembly and put it into web/pad.html.

Only needed after a change of the drawing code (crates/x68k-core/src/render.rs,
crates/x68k-frontend/src/scene.rs) or of crates/x68k-view. The page contains
the result (compressed, base64) between two markers.

Usage:
    rustup target add wasm32-unknown-unknown    # once
    python3 tools/make_view.py

With `--toolchain NAME` another Rust toolchain compiles it, and its core
library as well (for one that has no ready-made WebAssembly target).
"""

import argparse
import base64
import os
import re
import subprocess
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGE = ROOT / "web" / "pad.html"
TARGET = "wasm32-unknown-unknown"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--toolchain")
    args = ap.parse_args()
    cmd = ["cargo"] + (["+" + args.toolchain] if args.toolchain else [])
    cmd += ["build", "--release", "-p", "x68k-view", "--target", TARGET]
    if args.toolchain:
        cmd.append("-Zbuild-std=core,alloc")
    out = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    env = dict(
        os.environ,
        CARGO_TARGET_DIR=str(out),
        CARGO_PROFILE_RELEASE_STRIP="symbols",
        CARGO_PROFILE_RELEASE_LTO="fat",
        CARGO_PROFILE_RELEASE_PANIC="abort",
        # No paths of this computer in the messages of the program.
        RUSTFLAGS=f"--remap-path-prefix={ROOT}= --remap-path-prefix={Path.home()}=~",
    )
    subprocess.run(cmd, cwd=ROOT, env=env, check=True)
    wasm = (out / TARGET / "release" / "x68k_view.wasm").read_bytes()
    pack = zlib.compressobj(9, zlib.DEFLATED, -15)
    packed = base64.b64encode(pack.compress(wasm) + pack.flush()).decode()
    page = PAGE.read_text(encoding="utf-8")
    page, n = re.subn(r'(/\* view: \*/ ")[^"]*(")', lambda m: m[1] + packed + m[2], page)
    assert n == 1, "marker not found in the page"
    PAGE.write_text(page, encoding="utf-8")
    print(f"{len(wasm)} bytes of WebAssembly, {len(packed)} characters in {PAGE.name}")


if __name__ == "__main__":
    main()

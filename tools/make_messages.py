#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Draw the Japanese messages of the firmware's USB drive screen into bitmaps
and write them as Rust source (firmware/esp32s3/src/messages.rs).

The firmware shows these messages when it has no ROM files yet, so it cannot
take the characters from CGROM.DAT, and a whole font would be much larger
than the few characters that are needed.

Usage (Shinonome 0.9.11, 東雲フォント, public domain):

    python3 tools/make_messages.py --kanji16 shinonome-0.9.11/bdf/shnmk16.bdf \\
        --ank16 shinonome-0.9.11/bdf/shnm8x16r.bdf \\
        -o firmware/esp32s3/src/messages.rs
"""

import argparse

from make_cgrom import read_bdf

# The panel has room for 20 kanji or 40 ASCII characters in one line.
MESSAGES = {
    "TITLE": "USB ドライブ",
    "HINT": "BOOT 長押しで USB ドライブになります",
    "APPEARS": "パソコンに「X68K」が出ます。",
    "PUT_FILES": "ROM とフロッピーのファイルを入れて、",
    "TAKE_OUT": "パソコンで「取り出す」をしてください",
    "WAITING": "パソコンにつながるのを待っています",
    "READY": "ファイルを入れられます",
    "SAVING": "書き込み中：ケーブルを抜かないで！",
    "SAVED": "保存しました",
    "FAILED": "書き込めないところがあります",
    "STARTING": "X68000 を始めます",
    "NO_ROM": "IPLROM.DAT がまだ入っていません",
    "FORMATTING": "ドライブを準備しています",
    "NO_VOLUME": "ドライブの中身を読めません",
    "HOLD_BOOT": "BOOT ボタンを 3 秒押すと初期化します",
    "ALL_LOST": "（入っているファイルは消えます）",
}


def draw(text, kanji, ank):
    """Return (width, 16 rows as integers)."""
    rows = [0] * 16
    width = 0
    for ch in text:
        if ord(ch) < 0x80:
            w, h, bitmap = ank[ord(ch)]
        else:
            hi, lo = ch.encode("euc_jp")
            w, h, bitmap = kanji[(hi & 0x7F) << 8 | lo & 0x7F]
        assert h == 16 and w in (8, 16), ch
        for y in range(16):
            line = int.from_bytes(bitmap[y], "big") >> (len(bitmap[y]) * 8 - w)
            rows[y] = rows[y] << w | line
        width += w
    return width, rows


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--kanji16", required=True, help="16-dot JIS X 0208 font (BDF)")
    ap.add_argument("--ank16", required=True, help="8x16 ASCII font (BDF)")
    ap.add_argument("-o", "--output", required=True)
    args = ap.parse_args()
    kanji, ank = read_bdf(args.kanji16), read_bdf(args.ank16)
    out = [
        "//! Messages for the panel, as bitmaps. Made by tools/make_messages.py from",
        "//! the Shinonome fonts (public domain); do not edit.",
        "//!",
        "//! Copyright (c) 2026 haruka_apps. MIT License.",
        "",
        "/// 16 rows of `width / 8` bytes, leftmost dot first.",
        "pub struct Message {",
        "    pub width: u16,",
        "    pub bits: &'static [u8],",
        "}",
    ]
    for name, text in MESSAGES.items():
        width, rows = draw(text, kanji, ank)
        assert width <= 320, f"{name} is {width} dots wide"
        data = b"".join(r.to_bytes(width // 8, "big") for r in rows)
        out += ["", f"/// {text}", "#[rustfmt::skip]", f"pub const {name}: Message = Message {{", f"    width: {width},", "    bits: &["]
        for i in range(0, len(data), 24):
            out.append("        " + " ".join(f"0x{b:02X}," for b in data[i : i + 24]))
        out += ["    ],", "};"]
    with open(args.output, "w", encoding="utf-8") as f:
        f.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Build a substitute X68000 CGROM image (768 KB) from bitmap fonts in BDF
format, e.g. the Shinonome fonts (東雲フォント, effectively public domain).

The real CGROM is not part of Sharp's free release, so the emulator needs a
substitute for the IOCS to draw text. The IOCS reads glyphs directly from
$F00000-$FBFFFF, so the glyphs must sit at the same offsets as in the real
ROM:

    16x16 kanji   $00000   32 bytes/glyph (2 bytes x 16 rows)
    8x8   ANK     $3A000    8 bytes/glyph
    8x16  ANK     $3A800   16 bytes/glyph
    12x12         $3B800   24 bytes/glyph
    12x24 ANK     $3D000   48 bytes/glyph (2 bytes x 24 rows)
    24x24 kanji   $40000   72 bytes/glyph

16x16 kanji are stored by JIS row ("ku") and cell ("ten"). Rows 1-7 occupy
lines 0-6, line 7 is reserved and rows 16-84 occupy lines 8-76; rows 8-15
have no glyphs. (Layout as documented by x68k-stackchan,
docs and tools/make_cgrom.py, MIT License.)

Bits are MSB = leftmost dot; multi-byte rows are big endian (the byte with
the leftmost dot first), which is also the order of BDF BITMAP lines.

Usage (Shinonome 0.9.11):

    python3 tools/make_cgrom.py --kanji16 shinonome-0.9.11/bdf/shnmk16.bdf \\
        --ank16 shinonome-0.9.11/bdf/shnm8x16r.bdf -o roms/CGROM.DAT

`shnm8x16r.bdf` is the JIS X 0201 (roman + half-width katakana) font, which
the function key line at the bottom of the screen needs. The generated
image is for your own use; do not commit it.
"""

import argparse
import sys

CGROM_SIZE = 0xC0000
KANJI16 = 0x00000
ANK8 = 0x3A000
ANK16 = 0x3A800
ANK24 = 0x3D000


def kanji16_offset(ku, ten):
    if not 1 <= ten <= 94:
        return None
    if 1 <= ku <= 7:
        line = ku - 1
    elif 16 <= ku <= 84:
        line = ku - 16 + 8
    else:
        return None
    return KANJI16 + (line * 94 + (ten - 1)) * 32


def read_bdf(path):
    """Return {encoding: (width, height, [row bytes...])}."""
    glyphs = {}
    enc = None
    bbx = (0, 0)
    bitmap = None
    with open(path, encoding="latin-1") as f:
        for raw in f:
            line = raw.strip()
            if line.startswith("ENCODING "):
                enc = int(line.split()[1])
            elif line.startswith("BBX "):
                p = line.split()
                bbx = (int(p[1]), int(p[2]))
            elif line == "BITMAP":
                bitmap = []
            elif line == "ENDCHAR":
                if bitmap is not None and enc is not None and enc >= 0:
                    glyphs[enc] = (bbx[0], bbx[1], bitmap)
                enc, bitmap = None, None
            elif bitmap is not None and line:
                bitmap.append(bytes.fromhex(line))
    return glyphs


def put(image, offset, rows, width_bytes, height):
    """Write `height` rows of `width_bytes` bytes, padding/cropping."""
    for y in range(height):
        row = rows[y] if y < len(rows) else b""
        row = (row + bytes(width_bytes))[:width_bytes]
        image[offset + y * width_bytes : offset + (y + 1) * width_bytes] = row


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--kanji16", help="16x16 JIS X 0208 BDF (e.g. shnmk16.bdf)")
    ap.add_argument("--ank16", help="8x16 JIS X 0201 BDF (e.g. shnm8x16r.bdf)")
    ap.add_argument("--ank24", help="12x24 JIS X 0201 BDF (optional, e.g. shnm12x24r.bdf)")
    ap.add_argument("-o", "--output", required=True)
    a = ap.parse_args()
    if not (a.kanji16 or a.ank16):
        ap.error("give at least --kanji16 or --ank16")

    image = bytearray(CGROM_SIZE)
    if a.ank16:
        n = 0
        for code, (w, h, rows) in read_bdf(a.ank16).items():
            if 0 <= code < 256:
                put(image, ANK16 + code * 16, rows, 1, 16)
                # 8x8: every other row of the 8x16 glyph (rough substitute).
                put(image, ANK8 + code * 8, rows[::2], 1, 8)
                n += 1
        print(f"8x16 ANK: {n} glyphs", file=sys.stderr)
    if a.ank24:
        n = 0
        for code, (w, h, rows) in read_bdf(a.ank24).items():
            if 0 <= code < 256:
                put(image, ANK24 + code * 48, rows, 2, 24)
                n += 1
        print(f"12x24 ANK: {n} glyphs", file=sys.stderr)
    if a.kanji16:
        n, skipped = 0, 0
        for code, (w, h, rows) in read_bdf(a.kanji16).items():
            off = kanji16_offset((code >> 8) - 0x20, (code & 0xFF) - 0x20)
            if off is None:
                skipped += 1
                continue
            put(image, off, rows, 2, 16)
            n += 1
        print(f"16x16 kanji: {n} glyphs ({skipped} outside the CGROM layout)", file=sys.stderr)
    with open(a.output, "wb") as f:
        f.write(image)
    print(f"wrote {a.output} ({len(image)} bytes)", file=sys.stderr)


if __name__ == "__main__":
    main()

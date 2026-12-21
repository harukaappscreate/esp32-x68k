#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# Copyright (c) 2026 haruka_apps
"""Join the firmware image and the FAT16 image into one file to write at 0x0.

Either pass a merged firmware image from espflash (bootloader, partition table
and app):

    espflash save-image --chip esp32s3 --flash-size 16mb \\
        --partition-table partitions.csv --merge --skip-padding \\
        <firmware.elf> firmware_merged.bin
    python3 tools/make_all_image.py firmware_merged.bin x68k_fs.img -o x68k_all.bin

Or pass the separate pieces (bootloader, partition table CSV or binary, and
app binary):

    python3 tools/make_all_image.py \\
        --bootloader firmware/esp32s3/bootloader.bin \\
        --partition-table firmware/esp32s3/partitions.csv \\
        firmware/esp32s3/x68k_app.bin x68k_fs.img -o firmware/esp32s3/x68k_all.bin

The FAT16 part comes from tools/make_flashfs.py. The result is padded with
0xFF up to the start of the `x68k` partition and the FAT16 image follows.
"""

import argparse
import hashlib
import struct
import sys

X68K_OFFSET = 0x310000  # start of the `x68k` partition in partitions.csv
PT_OFFSET = 0x8000
APP_OFFSET = 0x10000
PT_SIZE = 0x1000

TYPE_MAP = {
    "app": 0x00,
    "data": 0x01,
}

SUBTYPE_MAP = {
    "factory": 0x00,
    "phy": 0x01,
    "nvs": 0x02,
    "fat": 0x81,
    **{f"ota_{i}": 0x10 + i for i in range(16)},
}


def parse_int(s: str) -> int:
    return int(s.strip(), 0)


def build_partition_table(text: str) -> bytes:
    entries = bytearray()
    for lineno, raw in enumerate(text.splitlines(), 1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        parts = [p.strip() for p in line.split(",")]
        if len(parts) < 5:
            raise ValueError(f"partitions.csv line {lineno}: expected at least 5 columns")
        name, type_s, subtype_s, off_s, sz_s = parts[:5]
        flags_s = parts[5] if len(parts) > 5 else ""
        t = TYPE_MAP[type_s] if type_s in TYPE_MAP else parse_int(type_s)
        st = SUBTYPE_MAP[subtype_s] if subtype_s in SUBTYPE_MAP else parse_int(subtype_s)
        off = parse_int(off_s)
        sz = parse_int(sz_s)
        if not flags_s:
            flags = 0
        elif flags_s == "encrypted":
            flags = 1
        else:
            flags = parse_int(flags_s)
        name_b = name.encode("ascii")[:16].ljust(16, b"\x00")
        entries += struct.pack("<2sBBII16sI", b"\xaa\x50", t, st, off, sz, name_b, flags)
    md5_entry = b"\xeb\xeb" + b"\xff" * 14 + hashlib.md5(entries).digest()
    table = bytes(entries) + md5_entry
    if len(table) > PT_SIZE:
        raise ValueError(f"partition table ({len(table)} bytes) exceeds {PT_SIZE} bytes")
    return table + b"\xff" * (PT_SIZE - len(table))


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument(
        "firmware",
        help="merged firmware image from `espflash save-image --merge --skip-padding`, "
        "or app binary (placed at 0x10000) when --bootloader and --partition-table are given",
    )
    p.add_argument("fs", help="FAT16 image from tools/make_flashfs.py")
    p.add_argument("-o", "--output", required=True)
    p.add_argument("--offset", type=lambda s: int(s, 0), default=X68K_OFFSET)
    p.add_argument("--bootloader", help="2nd-stage bootloader binary (placed at 0x0)")
    p.add_argument("--partition-table", help="partition table binary or ESP-IDF partitions.csv (placed at 0x8000)")
    a = p.parse_args()

    if bool(a.bootloader) != bool(a.partition_table):
        print("--bootloader and --partition-table must be specified together", file=sys.stderr)
        return 1

    if a.bootloader and a.partition_table:
        bl = open(a.bootloader, "rb").read()
        if bl[:1] != b"\xe9":
            print("bootloader image does not start with ESP image magic 0xE9", file=sys.stderr)
            return 1
        if len(bl) > PT_OFFSET:
            print(f"bootloader image ({len(bl)} bytes) exceeds 0x{PT_OFFSET:x}", file=sys.stderr)
            return 1

        pt_raw = open(a.partition_table, "rb").read()
        if pt_raw[:2] == b"\xaa\x50":
            pt = pt_raw
        else:
            pt = build_partition_table(pt_raw.decode("utf-8"))
        if len(pt) > APP_OFFSET - PT_OFFSET:
            print(f"partition table ({len(pt)} bytes) exceeds 0x{APP_OFFSET - PT_OFFSET:x}", file=sys.stderr)
            return 1

        app = open(a.firmware, "rb").read()
        if app[:1] != b"\xe9":
            print("app image does not start with ESP image magic 0xE9", file=sys.stderr)
            return 1
        fw = (
            bl
            + b"\xff" * (PT_OFFSET - len(bl))
            + pt
            + b"\xff" * (APP_OFFSET - PT_OFFSET - len(pt))
            + app
        )
    else:
        fw = open(a.firmware, "rb").read()
        if fw[:1] != b"\xe9" or fw[PT_OFFSET:PT_OFFSET + 2] != b"\xaa\x50":
            print("firmware image does not start with a bootloader and a partition table at 0x8000", file=sys.stderr)
            return 1

    fs = open(a.fs, "rb").read()
    if len(fw) > a.offset:
        print(f"firmware image ({len(fw)} bytes) runs past 0x{a.offset:x}", file=sys.stderr)
        return 1
    out = fw + b"\xff" * (a.offset - len(fw)) + fs
    with open(a.output, "wb") as f:
        f.write(out)
    print(f"wrote {a.output}: {len(out)} bytes (firmware {len(fw)}, fs {len(fs)} at 0x{a.offset:x})")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Build the image of the ESP32-S3 "x68k" data partition: an MBR with one
FAT16 volume holding IPLROM.DAT, CGROM.DAT and floppy images.

The same volume can later be exposed over USB as a mass storage device, so
the layout is a standard FAT16 disk that PCs can mount.

Usage:
    python3 tools/make_flashfs.py -o x68k_fs.img roms/IPLROM.DAT roms/CGROM.DAT roms/HUMAN302.XDF

Write it to the board (offset = start of the x68k partition, see
firmware/esp32s3/partitions.csv):
    espflash write-bin 0x310000 x68k_fs.img

Floppy images are inserted in name order: the first into drive 0, the
second into drive 1. By default the image is cut after the last file (the
rest of the partition is free space), which makes flashing faster; use
--full to write the whole partition.
"""

import argparse
import os
import struct
import sys
import time

SECTOR = 512
PART_START = 32  # sectors (16 KB) before the FAT volume
CLUSTER_SECTORS = 4  # 2 KB clusters -> FAT16 for a 13 MB volume
ROOT_ENTRIES = 512
DEFAULT_PART_SIZE = 0xCF0000  # must match partitions.csv


def dos_name(path):
    base = os.path.basename(path).upper()
    if "." in base:
        name, ext = base.rsplit(".", 1)
    else:
        name, ext = base, ""
    ok = set("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-!#$%&'()@^`{}~")
    if not name or len(name) > 8 or len(ext) > 3 or any(c not in ok for c in name + ext):
        sys.exit(f"{path}: file name must be 8.3 (letters, digits, _ -)")
    return name.ljust(8).encode() + ext.ljust(3).encode()


def dos_datetime(t):
    lt = time.localtime(t)
    d = ((max(lt.tm_year, 1980) - 1980) << 9) | (lt.tm_mon << 5) | lt.tm_mday
    tm = (lt.tm_hour << 11) | (lt.tm_min << 5) | (lt.tm_sec // 2)
    return d, tm


def layout(total_sectors):
    """Return (reserved, fat_sectors, root_sectors, clusters)."""
    root_sectors = ROOT_ENTRIES * 32 // SECTOR
    fat_sectors = 1
    for _ in range(10):
        for rsv in range(1, 9):
            # Align the data region to 4 KB (8 sectors) from the start of
            # the partition, so that clusters never straddle flash sectors.
            data_start = PART_START + rsv + 2 * fat_sectors + root_sectors
            if data_start % 8 == 0:
                break
        clusters = (total_sectors - rsv - 2 * fat_sectors - root_sectors) // CLUSTER_SECTORS
        need = (clusters + 2) * 2
        fat_sectors_new = (need + SECTOR - 1) // SECTOR
        if fat_sectors_new == fat_sectors:
            break
        fat_sectors = fat_sectors_new
    if not 4085 <= clusters < 65525:
        sys.exit(f"volume too small or too large for FAT16 ({clusters} clusters)")
    return rsv, fat_sectors, root_sectors, clusters


def build(files, part_size, full):
    vol_sectors = part_size // SECTOR - PART_START
    if vol_sectors >= 65536:
        sys.exit("partition too large for this simple FAT16 layout")
    rsv, fat_sectors, root_sectors, clusters = layout(vol_sectors)
    cluster_bytes = CLUSTER_SECTORS * SECTOR
    data_start = rsv + 2 * fat_sectors + root_sectors  # in volume sectors

    fat = [0] * (clusters + 2)
    fat[0], fat[1] = 0xFFF8, 0xFFFF
    root = bytearray(root_sectors * SECTOR)
    label = b"X68K       "
    root[0:11] = label
    root[11] = 0x08
    entry = 1
    next_cluster = 2
    contents = []  # (cluster, bytes)
    names = set()
    for path in files:
        data = open(path, "rb").read()
        name = dos_name(path)
        if name in names:
            sys.exit(f"duplicate name {path}")
        names.add(name)
        n = (len(data) + cluster_bytes - 1) // cluster_bytes
        if next_cluster + n > clusters + 2:
            sys.exit("files do not fit in the partition")
        first = next_cluster if n else 0
        for i in range(n):
            c = next_cluster + i
            fat[c] = c + 1 if i < n - 1 else 0xFFFF
        if n:
            contents.append((first, data))
        next_cluster += n
        d, tm = dos_datetime(os.path.getmtime(path))
        e = bytearray(32)
        e[0:11] = name
        e[11] = 0x20
        struct.pack_into("<HHHHHHHI", e, 14, tm, d, d, 0, tm, d, first, len(data))
        root[entry * 32 : entry * 32 + 32] = e
        entry += 1
        print(f"  {name[:8].decode().strip()}.{name[8:].decode().strip():3} {len(data):9} bytes, cluster {first}", file=sys.stderr)

    used_end = (PART_START + data_start + (next_cluster - 2) * CLUSTER_SECTORS) * SECTOR
    size = part_size if full else min(part_size, (used_end + 4095) // 4096 * 4096)
    img = bytearray(size)

    # MBR with one FAT16 partition.
    p = bytearray(16)
    p[4] = 0x04 if vol_sectors < 65536 else 0x06
    struct.pack_into("<II", p, 8, PART_START, vol_sectors)
    img[446:462] = p
    img[510:512] = b"\x55\xaa"

    # Boot sector / BPB.
    bs = bytearray(SECTOR)
    bs[0:3] = b"\xeb\x3c\x90"
    bs[3:11] = b"MSWIN4.1"
    struct.pack_into(
        "<HBHBHHBHHHII", bs, 11, SECTOR, CLUSTER_SECTORS, rsv, 2, ROOT_ENTRIES, vol_sectors, 0xF8, fat_sectors, 32, 2, PART_START, 0
    )
    bs[36] = 0x80
    bs[38] = 0x29
    struct.pack_into("<I", bs, 39, int(time.time()) & 0xFFFFFFFF)
    bs[43:54] = label
    bs[54:62] = b"FAT16   "
    bs[510:512] = b"\x55\xaa"
    base = PART_START * SECTOR
    img[base : base + SECTOR] = bs

    fat_bytes = struct.pack(f"<{len(fat)}H", *fat)
    for i in range(2):
        off = base + (rsv + i * fat_sectors) * SECTOR
        img[off : off + len(fat_bytes)] = fat_bytes
    off = base + (rsv + 2 * fat_sectors) * SECTOR
    img[off : off + len(root)] = root
    for first, data in contents:
        off = base + (data_start + (first - 2) * CLUSTER_SECTORS) * SECTOR
        img[off : off + len(data)] = data
    return img, clusters, next_cluster - 2


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="+")
    ap.add_argument("-o", "--output", required=True)
    ap.add_argument("--part-size", type=lambda s: int(s, 0), default=DEFAULT_PART_SIZE)
    ap.add_argument("--full", action="store_true", help="write the whole partition, not only the used part")
    a = ap.parse_args()
    img, clusters, used = build(a.files, a.part_size, a.full)
    with open(a.output, "wb") as f:
        f.write(img)
    print(f"wrote {a.output}: {len(img)} bytes ({used}/{clusters} clusters used)", file=sys.stderr)


if __name__ == "__main__":
    main()

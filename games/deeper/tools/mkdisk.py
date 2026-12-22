#!/usr/bin/env python3
# Make a bootable 2HD floppy image (XDF) from the boot sector and the game.
# Copyright (c) 2026 haruka_apps. MIT License.
#
# Layout: boot sector at cylinder 0 head 0 sector 1 (offset 0); the game
# image from cylinder 0 head 1 sector 1 (offset 8192) on, 8 KB per track
# side. The number of 8 KB chunks is written into the boot sector.
import struct
import sys

XDF_SIZE = 77 * 2 * 8 * 1024
CHUNK = 8 * 1024


def main():
    boot_path, game_path, out_path = sys.argv[1:4]
    # Bytes that have to be there before the program starts; it loads the
    # rest itself.
    first = int(sys.argv[4], 0) - 0x10000 if len(sys.argv) > 4 else None
    boot = bytearray(open(boot_path, "rb").read())
    game = open(game_path, "rb").read()
    if len(boot) > 1024:
        sys.exit(f"boot sector is {len(boot)} bytes (> 1024)")
    chunks = (len(game) + CHUNK - 1) // CHUNK
    if CHUNK + chunks * CHUNK > XDF_SIZE:
        sys.exit("game does not fit on the floppy")
    if (0x10000 + chunks * CHUNK) > 0xF0000:
        sys.exit("game image overlaps the stack")
    struct.pack_into(">H", boot, 2, chunks if first is None else (first + CHUNK - 1) // CHUNK)
    img = bytearray(XDF_SIZE)
    img[: len(boot)] = boot
    img[CHUNK : CHUNK + len(game)] = game
    open(out_path, "wb").write(img)
    print(f"{out_path}: game {len(game)} bytes in {chunks} chunks")


if __name__ == "__main__":
    main()

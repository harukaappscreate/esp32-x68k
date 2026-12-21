# PENGUIN STRIKE - build with an m68k cross gcc (e.g. Ubuntu gcc-m68k-linux-gnu).
# Copyright (c) 2026 haruka_apps. MIT License.
CROSS ?= m68k-linux-gnu-
CC = $(CROSS)gcc
AS = $(CROSS)as
LD = $(CROSS)ld
OBJCOPY = $(CROSS)objcopy
PYTHON ?= python3

CFLAGS = -m68000 -mstrict-align -fno-store-merging -O2 -fomit-frame-pointer -ffreestanding -fno-builtin -fno-pic -fno-pie \
         -fno-asynchronous-unwind-tables -nostdlib -Wall -Wextra -Wno-unused-parameter \
         -Isrc -Ibuild
ASFLAGS = -m68000

# build/ is not in the repository (git keeps no empty folders).
$(shell mkdir -p build)

OBJS = build/crt0.o build/lib68k.o build/libc.o build/main.o build/sound.o build/gfx.o \
       build/assets.o build/music.o

all: build/PENGUIN.XDF

build/assets.h build/assets.c: tools/mkassets.py
	$(PYTHON) tools/mkassets.py build

build/music.h build/music.c: tools/mkmusic.py
	$(PYTHON) tools/mkmusic.py build/music.h

build/%.o: src/%.S
	$(AS) $(ASFLAGS) $< -o $@

build/%.o: src/%.c src/x68k.h src/game.h build/assets.h build/music.h
	$(CC) $(CFLAGS) -c $< -o $@

build/%.o: build/%.c build/assets.h build/music.h
	$(CC) $(CFLAGS) -c $< -o $@

build/game.elf: $(OBJS) src/link.ld
	$(LD) -z noexecstack --no-warn-rwx-segments -T src/link.ld -Map build/game.map -o $@ $(OBJS)

build/game.bin: build/game.elf
	$(OBJCOPY) -O binary $< $@

build/boot.bin: build/boot.o
	$(LD) -Ttext=0x2000 -e boot --oformat binary $< -o $@

build/PENGUIN.XDF: build/boot.bin build/game.bin tools/mkdisk.py
	$(PYTHON) tools/mkdisk.py build/boot.bin build/game.bin $@

clean:
	rm -rf build/*

.PHONY: all clean

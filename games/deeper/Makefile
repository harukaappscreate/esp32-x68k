# DEEPER - build with an m68k cross gcc (e.g. Ubuntu gcc-m68k-linux-gnu) and
# Python 3 with numpy.
# Copyright (c) 2026 haruka_apps. MIT License.
CROSS ?= m68k-linux-gnu-
CC = $(CROSS)gcc
AS = $(CROSS)as
LD = $(CROSS)ld
OBJCOPY = $(CROSS)objcopy
HOSTCC ?= cc
PYTHON ?= python3

CFLAGS = -m68000 -mstrict-align -fno-store-merging -O2 -fomit-frame-pointer -ffreestanding -fno-builtin -fno-pic -fno-pie \
         -fno-asynchronous-unwind-tables -nostdlib -Wall -Wextra -Wno-unused-parameter \
         -Isrc -Ibuild
ASFLAGS = -m68000

# build/ is not in the repository (git keeps no empty folders).
$(shell mkdir -p build)

OBJS = $(addprefix build/,crt0.o main.o title.o game.o input.o gfx.o clip.o draw.o view.o world.o fighter.o metal.o wobble.o \
       back.o sound.o ship.o city.o metal_data.o music.o art.o back_data.o art_data.o lib68k.o libc.o)
MADE = build/ship.c build/city.c build/art.h build/metal_data.h build/music.h build/back.h
HEADERS = src/x68k.h src/deeper.h build/art.h build/metal_data.h build/music.h build/back.h

all: build/DEEPER.XDF
.SECONDARY:

build/visible: tools/visible.c
	$(HOSTCC) -O3 -o $@ $< -lm

build/%.c: tools/mk%.py tools/world.py build/visible
	$(PYTHON) $< build build/visible
build/font.bin: tools/mkfont.py
	$(PYTHON) tools/mkfont.py $@
build/art.h: tools/mkart.py build/font.bin
	$(PYTHON) tools/mkart.py build build/font.bin
build/metal_data.h: tools/mkmetal.py
	$(PYTHON) tools/mkmetal.py build
build/music.h: tools/mkmusic.py
	$(PYTHON) tools/mkmusic.py build
build/back.h: tools/mkback.py tools/world.py
	$(PYTHON) tools/mkback.py build

build/%.o: src/%.S $(MADE)
	$(AS) $(ASFLAGS) $< -o $@
build/%.o: src/%.c $(HEADERS)
	$(CC) $(CFLAGS) -c $< -o $@
build/back_data.o: build/back.h
	$(CC) $(CFLAGS) -c build/back.c -o $@
build/%_data.o: build/%_data.h
	$(CC) $(CFLAGS) -c build/$*_data.c -o $@
build/%.o: build/%.h
	$(CC) $(CFLAGS) -c build/$*.c -o $@
build/%.o: build/%.c src/deeper.h
	$(CC) $(CFLAGS) -c $< -o $@

build/game.elf: $(OBJS) src/link.ld
	$(LD) -z noexecstack --no-warn-rwx-segments -T src/link.ld -Map build/game.map -o $@ $(OBJS)

build/game.bin: build/game.elf
	$(OBJCOPY) -O binary $< $@

build/boot.bin: build/boot.o
	$(LD) -Ttext=0x2000 -e boot --oformat binary $< -o $@

build/DEEPER.XDF: build/boot.bin build/game.bin tools/mkdisk.py
	$(PYTHON) tools/mkdisk.py build/boot.bin build/game.bin $@ 0x`$(CROSS)nm build/game.elf | sed -n 's/ . __later_start$$//p'`

clean:
	rm -rf build/*

.PHONY: all clean

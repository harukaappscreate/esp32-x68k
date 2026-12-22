# BG TEST - build with an m68k cross gcc (e.g. Ubuntu gcc-m68k-linux-gnu).
# The start-up code, the disk tool and the font come from PENGUIN STRIKE.
# Copyright (c) 2026 haruka_apps. MIT License.
CROSS ?= m68k-linux-gnu-
CC = $(CROSS)gcc
AS = $(CROSS)as
LD = $(CROSS)ld
OBJCOPY = $(CROSS)objcopy
PYTHON ?= python3
P = ../penguin-strike

CFLAGS = -m68000 -mstrict-align -fno-store-merging -O2 -fomit-frame-pointer -ffreestanding -fno-builtin -fno-pic -fno-pie \
         -fno-asynchronous-unwind-tables -fdata-sections -nostdlib -Wall -Wextra -Wno-unused-parameter \
         -I$(P)/src -Ibuild
ASFLAGS = -m68000

$(shell mkdir -p build)

OBJS = build/crt0.o build/lib68k.o build/libc.o build/main.o build/assets.o

all: build/BGTEST.XDF

build/assets.h build/assets.c: $(P)/tools/mkassets.py
	$(PYTHON) $< build

build/%.o: $(P)/src/%.S
	$(AS) $(ASFLAGS) $< -o $@

build/libc.o: $(P)/src/libc.c
	$(CC) $(CFLAGS) -c $< -o $@

build/%.o: src/%.c build/assets.h
	$(CC) $(CFLAGS) -c $< -o $@

build/%.o: build/%.c build/assets.h
	$(CC) $(CFLAGS) -c $< -o $@

build/bgtest.bin: $(OBJS) $(P)/src/link.ld
	$(LD) -z noexecstack --no-warn-rwx-segments --gc-sections -u _start -T $(P)/src/link.ld -o build/bgtest.elf $(OBJS)
	$(OBJCOPY) -O binary build/bgtest.elf $@

build/boot.bin: $(P)/src/boot.S
	sed 's/PENGUIN STRIKE \/ haruka_apps/BG TEST \/ haruka_apps/' $< | $(AS) $(ASFLAGS) -o build/boot.o -
	$(LD) -Ttext=0x2000 -e boot --oformat binary build/boot.o -o $@

build/BGTEST.XDF: build/boot.bin build/bgtest.bin $(P)/tools/mkdisk.py
	$(PYTHON) $(P)/tools/mkdisk.py build/boot.bin build/bgtest.bin $@

clean:
	rm -rf build/*

.PHONY: all clean

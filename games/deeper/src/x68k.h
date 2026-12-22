/* X68000 hardware registers and IOCS calls used by the program.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * IOCS call numbers follow the public-domain iocs.h of the PROJECT C
 * Library (as kept in NetBSD/x68k). Register addresses follow the
 * published X68000 hardware documentation. */
#ifndef X68K_H
#define X68K_H

typedef unsigned char u8;
typedef signed char s8;
typedef unsigned short u16;
typedef signed short s16;
typedef unsigned long u32;
typedef signed long s32;

#define REG8(a) (*(volatile u8 *)(a))
#define REG16(a) (*(volatile u16 *)(a))

/* CRTC */
#define CRTC_R(n) REG16(0xE80000 + (n) * 2)
/* Video controller */
#define GR_PAL ((volatile u16 *)0xE82000) /* 256 graphic colours */
#define TX_PAL ((volatile u16 *)0xE82200) /* text block 0 + sprite blocks 1-15 */
#define VC_R0 REG16(0xE82400)
#define VC_R1 REG16(0xE82500)
#define VC_R2 REG16(0xE82600)
/* MFP general purpose input: bit 4 = V-DISP (1 while the picture is drawn) */
#define MFP_GPIP REG8(0xE88001)
/* YM2151 */
#define OPM_ADDR REG8(0xE90001)
#define OPM_DATA REG8(0xE90003)
/* 8255: port A = joystick 1 (active low) */
#define PPI_A REG8(0xE9A001)
/* Sprites (CYNTHIA) */
#define SP_REG ((volatile u16 *)0xEB0000)
#define SP_CTRL(n) REG16(0xEB0800 + (n) * 2)
#define PCG ((volatile u16 *)0xEB8000)
/* Graphic VRAM, 256-colour mode: page 0 and page 1, 512 x 512 words */
#define GVRAM0 ((volatile u16 *)0xC00000)
#define GVRAM1 ((volatile u16 *)0xC80000)
/* Text VRAM planes: 1024 x 1024 dots, 128 bytes per line */
#define TVRAM(p) ((volatile u8 *)(0xE00000 + (u32)(p) * 0x20000))

/* 16 x 16 -> 32 bit signed multiply (gcc would call __mulsi3 for some
 * of these). */
static inline s32 muls16(s16 a, s16 b) {
    s32 r = a;
    __asm__("muls.w %1,%0" : "+d"(r) : "dmi"(b));
    return r;
}

#define NOINLINE __attribute__((noinline))

/* ---- IOCS (trap #15, call number in d0) ---- */

static inline int iocs0(int no) {
    register int d0 __asm__("d0") = no;
    __asm__ volatile("trap #15" : "+d"(d0) : : "d1", "d2", "a0", "a1", "memory", "cc");
    return d0;
}

static inline int iocs1(int no, int arg1) {
    register int d0 __asm__("d0") = no;
    register int d1 __asm__("d1") = arg1;
    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1) : : "d2", "a0", "a1", "memory", "cc");
    return d0;
}

#define IOCS_B_KEYINP 0x00
#define IOCS_B_KEYSNS 0x01
#define IOCS_BITSNS 0x04
#define IOCS_CRTMOD 0x10
#define IOCS_B_CUROFF 0x1F
#define IOCS_G_CLR_ON 0x90
#define IOCS_SP_INIT 0xC0
#define IOCS_SP_ON 0xC1

/* Keyboard matrix group (8 keys per group) */
static inline int key_group(int g) { return iocs1(IOCS_BITSNS, g) & 0xFF; }

#endif

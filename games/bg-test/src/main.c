/* BG TEST - checks the BG planes of the X68000 sprite controller.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * Five pages, each shown for about 8 seconds. Button A of the joystick,
 * SPACE or RETURN goes on at once.
 *   1  8x8 patterns: flips, two planes, sprite priorities
 *   2  the same planes, scrolling (and wrapping around)
 *   3  16x16 patterns of the 512-dot modes (one plane)
 *   4  scroll changed in mid-screen by raster interrupts
 *   5  the text plane and the graphics in front of the BG
 * Everything is drawn from registers and memory described in the published
 * X68000 hardware documentation. */
#include "x68k.h"

extern const u8 font8[]; /* 8x8, codes 32-127 (from PENGUIN STRIKE) */

#define BG0_NAMES ((volatile u16 *)0xEBE000)
#define BG1_NAMES ((volatile u16 *)0xEBC000)
/* $EB0808: sprites and BG on, BG0 at $EBE000, BG1 at $EBC000 */
#define CTRL_BOTH (0x0200 | 1 << 3 | 1 << 1 | 1)
#define CTRL_BG0 (0x0200 | 1 << 1 | 1)

#define RGB(r, g, b) ((u16)((g) << 11 | (r) << 6 | (b) << 1))
#define HFLIP 0x4000
#define VFLIP 0x8000
#define NAME(pat, pal) ((u16)((pal) << 8 | (pat)))

/* 8x8 patterns, one character per dot ('.' = transparent). */
enum { T_EMPTY, T_FLAG, T_FRAME, T_STRIPE, T_SOLID, T_BRICK, T_DOTS, T_COUNT };
static const char tiles[T_COUNT][65] = {
    [T_EMPTY] = "................................................................",
    [T_FLAG] = "33333333"
               "31111113"
               "31333333"
               "31111333"
               "31333333"
               "31333223"
               "31333223"
               "33333333",
    [T_FRAME] = "44444444"
                "4......4"
                "4......4"
                "4......4"
                "4......4"
                "4......4"
                "4......4"
                "44444444",
    [T_STRIPE] = "11....22"
                 "1....22."
                 "....22.."
                 "...22..."
                 "..22...."
                 ".22....1"
                 "22....11"
                 "2....11.",
    [T_SOLID] = "55555555"
                "55555555"
                "55555555"
                "55555555"
                "55555555"
                "55555555"
                "55555555"
                "55555555",
    [T_BRICK] = "1111111."
                "1222223."
                "1222223."
                "3333333."
                "........"
                "111.1111"
                "223.1222"
                "333.3333",
    [T_DOTS] = "........"
               ".66....."
               ".66....."
               "........"
               "........"
               ".....77."
               ".....77."
               "........",
};

/* 16x16 patterns; numbers 8 and up do not overlap the 8x8 ones above. */
enum { P_BALL = 8, P_ARROW = 9, P_EMPTY = 10 };
static const char ball[257] = "......1111......"
                              "....11222211...."
                              "...1222222221..."
                              "..122332222221.."
                              ".12233322222221."
                              ".12233222222221."
                              "1222222222222221"
                              "1222222222222221"
                              "1222222222222221"
                              "1222222222222221"
                              ".12222222222221."
                              ".12222222222221."
                              "..122222222221.."
                              "...1222222221..."
                              "....11222211...."
                              "......1111......";
/* A different colour in each quarter shows the order of the four cells. */
static const char arrow[257] = "1111111122222222"
                               "1......12......2"
                               "1.4444.12..4...2"
                               "1.4.44.12..44..2"
                               "1.44.4.12.4444.2"
                               "1.4444.12..44..2"
                               "1......12..4...2"
                               "1111111122222222"
                               "3333333355555555"
                               "3......35......5"
                               "3..44..35.4....5"
                               "3.4..4.35.4....5"
                               "3.4..4.35.4....5"
                               "3..44..35.4444.5"
                               "3......35......5"
                               "3333333355555555";

static u16 pack(const char *s) {
    u16 v = 0, i;
    for (i = 0; i < 4; i++) v = v << 4 | (s[i] == '.' ? 0 : s[i] - '0');
    return v;
}

static void define_patterns(void) {
    u16 t, y, h;
    for (t = 0; t < T_COUNT; t++)
        for (y = 0; y < 8; y++)
            for (h = 0; h < 2; h++) PCG[t * 16 + y * 2 + h] = pack(tiles[t] + y * 8 + h * 4);
    for (t = 0; t < 2; t++) {
        const char *s = t ? arrow : ball;
        volatile u16 *d = PCG + (P_BALL + t) * 64;
        for (y = 0; y < 16; y++)
            for (h = 0; h < 4; h++) d[(h >> 1) * 32 + y * 2 + (h & 1)] = pack(s + y * 16 + h * 4);
    }
}

/* Palette block b, dots 1-7. Block 0 is the text. */
static const u16 colours[8][8] = {
    {0, RGB(31, 31, 31), RGB(31, 31, 0), RGB(0, 31, 31), 0, 0, 0, 0},
    {0, RGB(31, 31, 31), RGB(31, 0, 0), RGB(0, 0, 20), RGB(0, 24, 0), RGB(16, 0, 16), RGB(31, 20, 0), RGB(0, 20, 31)},
    {0, RGB(31, 31, 31), RGB(31, 0, 0), RGB(20, 0, 0), RGB(31, 24, 0), RGB(0, 16, 16), RGB(31, 20, 0), RGB(0, 20, 31)},
    {0, RGB(31, 31, 31), RGB(31, 0, 0), RGB(0, 16, 0), RGB(0, 24, 31), RGB(16, 16, 0), RGB(31, 20, 0), RGB(0, 20, 31)},
    {0, RGB(31, 31, 31), RGB(31, 0, 0), RGB(14, 0, 18), RGB(31, 12, 20), RGB(8, 8, 20), RGB(31, 20, 0), RGB(0, 20, 31)},
    {0, RGB(8, 14, 31), RGB(4, 7, 20), RGB(2, 3, 12), RGB(20, 24, 31), RGB(6, 6, 12), RGB(12, 16, 31), RGB(6, 10, 24)},
    {0, RGB(31, 24, 16), RGB(22, 12, 6), RGB(12, 5, 2), RGB(31, 31, 20), RGB(12, 6, 6), RGB(28, 16, 8), RGB(18, 10, 6)},
    {0, RGB(0, 0, 0), RGB(31, 6, 6), RGB(31, 26, 26), 0, 0, 0, 0},
};

static void wait_vblank(void) {
    while (!(MFP_GPIP & 0x10)) {
    }
    while (MFP_GPIP & 0x10) {
    }
}

static void text_clear(void) {
    u32 p, i;
    for (p = 0; p < 4; p++) {
        volatile u32 *t = (volatile u32 *)TVRAM(p);
        for (i = 0; i < 512 * 32; i++) t[i] = 0;
    }
}

static void print(int col, int row, const char *s, int color) {
    u32 at = (u32)row * 8 * 128 + col;
    for (; *s; s++, at++) {
        const u8 *g = &font8[(*s - 32) * 8];
        u16 p, y;
        for (p = 0; p < 2; p++) {
            volatile u8 *t = TVRAM(p) + at;
            for (y = 0; y < 8; y++, t += 128) *t = color >> p & 1 ? g[y] : 0;
        }
    }
}

static void fill(volatile u16 *names, int x, int y, int w, int h, u16 name) {
    int i, j;
    for (j = y; j < y + h; j++)
        for (i = x; i < x + w; i++) names[(j & 63) * 64 + (i & 63)] = name;
}

static void sprite(int n, int x, int y, u16 name, int priority) {
    SP_REG[n * 4] = x + 16;
    SP_REG[n * 4 + 1] = y + 16;
    SP_REG[n * 4 + 2] = name;
    SP_REG[n * 4 + 3] = priority;
}

static void bg_scroll(int plane, int x, int y) {
    SP_CTRL(plane * 2) = x & 0x3FF;
    SP_CTRL(plane * 2 + 1) = y & 0x3FF;
}

/* A new screen with everything off and empty. */
static void setup(int crtmod, int page) {
    static char title[] = "BG TEST 0/5";
    u16 i, j;
    iocs1(IOCS_CRTMOD, crtmod);
    iocs0(IOCS_G_CLR_ON);
    iocs0(IOCS_B_CUROFF);
    iocs0(IOCS_SP_INIT);
    SP_CTRL(4) = 0;
    for (i = 0; i < 0x4000; i++) PCG[i] = 0;
    for (i = 0; i < 128; i++) sprite(i, -16, -16, 0, 0);
    define_patterns();
    for (i = 0; i < 8; i++)
        for (j = 0; j < 16; j++) TX_PAL[i * 16 + j] = j < 8 ? colours[i][j] : 0;
    for (i = 0; i < 256; i++) GR_PAL[i] = 0;
    text_clear();
    CRTC_R(10) = 0;
    CRTC_R(11) = 0;
    bg_scroll(0, 0, 0);
    bg_scroll(1, 0, 0);
    title[8] = '0' + page;
    print(1, 1, title, 1);
    VC_R1 = 0x12E4; /* text, then sprites and BG, then graphics */
    VC_R2 = 0x0060; /* text, sprites and BG */
}

/* Key or button pressed since the last call? */
static int go_on(void) {
    static u8 last = 1;
    u8 now = 0, pressed;
    if (!(PPI_A & 0x20)) now = 1;           /* button A */
    if (key_group(6) & 0x20) now = 1;       /* SPACE */
    if (key_group(3) & 0x20) now = 1;       /* RETURN */
    while (iocs0(IOCS_B_KEYSNS)) now |= 2 | (iocs0(IOCS_B_KEYINP), 0);
    pressed = now && !last;
    last = now;
    return pressed;
}

#define PAGE_FRAMES (61 * 8)

/* Pages 1 and 2 share this picture. */
static void planes_picture(void) {
    static const u16 flips[4] = {0, HFLIP, VFLIP, HFLIP | VFLIP};
    int i;
    for (i = 0; i < 4; i++) {
        fill(BG0_NAMES, 2 + i * 4, 5, 2, 2, NAME(T_FLAG, 1 + i) | flips[i]);
        fill(BG1_NAMES, 18 + i * 3, 5, 2, 2, NAME(T_FLAG, 1 + i) | flips[i]);
    }
    /* BG1: bands of solid and striped patterns. BG0: a lattice over it. */
    fill(BG1_NAMES, 2, 12, 28, 2, NAME(T_SOLID, 5));
    fill(BG1_NAMES, 2, 14, 28, 2, NAME(T_STRIPE, 5));
    fill(BG0_NAMES, 2, 11, 28, 6, NAME(T_FRAME, 2));
    fill(BG1_NAMES, 0, 24, 32, 6, NAME(T_BRICK, 6));
    fill(BG0_NAMES, 0, 26, 32, 2, NAME(T_DOTS, 1));
    /* Balls behind both planes, between them and in front of both. */
    for (i = 0; i < 6; i++) sprite(i, 24 + i * 38, i & 1 ? 100 : 108, NAME(P_BALL, 7), 1 + i % 3);
    /* Overlapping: the lower number is in front, even when it is behind the
     * planes and the other one is not. */
    sprite(6, 100, 198, NAME(P_BALL, 7), 1);
    sprite(7, 108, 202, NAME(P_ARROW, 3), 3);
}

static void page_planes(void) {
    int f;
    setup(10, 1);
    planes_picture();
    print(2, 3, "N   H   V   HV", 2);
    print(2, 8, "BG0             BG1", 3);
    print(3, 18, "1    2    3    1    2    3", 2);
    print(2, 21, "SPRITE PRIORITY", 3);
    SP_CTRL(4) = CTRL_BOTH;
    for (f = 0; f < PAGE_FRAMES && !go_on(); f++) wait_vblank();
}

static void page_scroll(void) {
    int f;
    setup(10, 2);
    planes_picture();
    fill(BG1_NAMES, 32, 0, 32, 64, NAME(T_STRIPE, 5));
    fill(BG0_NAMES, 0, 34, 64, 28, NAME(T_DOTS, 1));
    print(14, 1, "SCROLL", 3);
    SP_CTRL(4) = CTRL_BOTH;
    for (f = 0; f < PAGE_FRAMES && !go_on(); f++) {
        wait_vblank();
        bg_scroll(0, f, f * 2);
        bg_scroll(1, -f, 0);
    }
}

static void page_large(void) {
    static const u16 flips[4] = {0, HFLIP, VFLIP, HFLIP | VFLIP};
    int f, i;
    setup(8, 3); /* 512 x 512 */
    fill(BG0_NAMES, 0, 0, 64, 64, NAME(P_EMPTY, 0)); /* 0 is not empty when read as 16x16 */
    for (i = 0; i < 4; i++) fill(BG0_NAMES, 2 + i * 4, 4, 2, 2, NAME(P_ARROW, 1 + i) | flips[i]);
    fill(BG0_NAMES, 2, 12, 28, 6, NAME(P_ARROW, 2));
    fill(BG0_NAMES, 0, 22, 32, 2, NAME(P_BALL, 7));
    fill(BG0_NAMES, 32, 0, 32, 64, NAME(P_ARROW, 3));
    fill(BG1_NAMES, 0, 0, 64, 64, NAME(P_BALL, 4)); /* must not be seen */
    for (i = 0; i < 6; i++) sprite(i, 40 + i * 74, 230, NAME(P_BALL, 7), 1 + i % 3);
    print(4, 6, "N       H       V       HV", 2);
    print(5, 38, "1        2        3        1        2        3", 2);
    print(20, 1, "16X16 PATTERNS (512 DOTS)", 3);
    SP_CTRL(4) = CTRL_BOTH; /* BG1 is asked for, but does not exist here */
    for (f = 0; f < PAGE_FRAMES && !go_on(); f++) {
        wait_vblank();
        /* Still for the first half, then moving. */
        if (f > PAGE_FRAMES / 2) bg_scroll(0, f - PAGE_FRAMES / 2, 0);
    }
}

/* ---- raster interrupts ---- */

#define IOCS_CRTCRAS 0x6D
#define FIRST_LINE 40 /* R6 of this mode; two rasters per line */
#define BANDS 4
static const u16 band_line[BANDS + 1] = {32, 96, 160, 208, 0};
static volatile u16 band, band_x[BANDS + 1];

__attribute__((used)) static void raster_body(void) {
    u16 b = band;
    if (b < BANDS) {
        SP_CTRL(0) = band_x[b + 1];
        band = ++b;
        if (b < BANDS) CRTC_R(9) = FIRST_LINE + band_line[b] * 2;
    }
}
__asm__(".globl raster_irq\n"
        "raster_irq:\n"
        "	movem.l	%d0-%d2/%a0-%a1,-(%sp)\n"
        "	jsr	raster_body\n"
        "	movem.l	(%sp)+,%d0-%d2/%a0-%a1\n"
        "	rte\n");
extern void raster_irq(void);

static int crtc_ras(int line, void (*handler)(void)) {
    register int d0 __asm__("d0") = IOCS_CRTCRAS;
    register int d1 __asm__("d1") = line;
    register void *a1 __asm__("a1") = (void *)handler;
    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "memory", "cc");
    return d0;
}

static void page_raster(void) {
    int f, i;
    setup(10, 4);
    print(14, 1, "RASTER", 3);
    fill(BG0_NAMES, 0, 0, 64, 4, NAME(T_SOLID, 5)); /* this bar must stand still */
    fill(BG0_NAMES, 24, 1, 6, 2, NAME(T_FLAG, 1));
    fill(BG0_NAMES, 0, 4, 64, 8, NAME(T_BRICK, 6));
    fill(BG0_NAMES, 0, 12, 64, 8, NAME(T_STRIPE, 2));
    fill(BG0_NAMES, 0, 20, 64, 6, NAME(T_FRAME, 3));
    for (i = 0; i < 64; i += 8) { /* something to follow with the eyes */
        fill(BG0_NAMES, i, 4, 2, 8, NAME(T_FLAG, 1));
        fill(BG0_NAMES, i, 12, 2, 8, NAME(T_FLAG, 3));
        fill(BG0_NAMES, i, 20, 2, 6, NAME(T_FLAG, 2));
    }
    fill(BG0_NAMES, 0, 26, 64, 6, NAME(T_SOLID, 5)); /* and this one */
    fill(BG0_NAMES, 24, 28, 6, 2, NAME(T_FLAG, 4));
    band = BANDS;
    i = crtc_ras(FIRST_LINE + band_line[0] * 2, raster_irq);
    if (i) print(1, 3, "INTERRUPT IN USE", 2);
    SP_CTRL(4) = CTRL_BG0;
    for (f = 0; f < PAGE_FRAMES && !go_on(); f++) {
        wait_vblank();
        SP_CTRL(0) = 0;
        band_x[1] = f & 0x1FF;
        band_x[2] = (f * 2) & 0x1FF;
        band_x[3] = -f & 0x1FF;
        band_x[4] = 0;
        band = 0;
        CRTC_R(9) = FIRST_LINE + band_line[0] * 2;
    }
    crtc_ras(0, 0); /* off */
}

static void page_layers(void) {
    volatile u16 *g = GVRAM0;
    int f, x, y;
    setup(10, 5);
    GR_PAL[1] = RGB(0, 14, 0);
    GR_PAL[2] = RGB(28, 14, 0);
    for (y = 0; y < 256; y++)
        for (x = 0; x < 256; x++) g[(u32)y * 512 + x] = (y & 32) ? 1 + ((x >> 5) & 1) : 0;
    fill(BG0_NAMES, 2, 6, 28, 20, NAME(T_FRAME, 4));
    fill(BG1_NAMES, 6, 9, 20, 14, NAME(T_STRIPE, 5));
    print(5, 12, "TEXT IS ALWAYS IN FRONT", 1);
    print(14, 1, "LAYER ORDER", 3);
    VC_R2 = 0x006F;
    SP_CTRL(4) = CTRL_BOTH;
    for (f = 0; f < PAGE_FRAMES && !go_on(); f++) {
        wait_vblank();
        if (f == 0) print(2, 28, "BG IN FRONT OF GRAPHICS", 2);
        if (f == PAGE_FRAMES / 2) {
            print(2, 28, "GRAPHICS IN FRONT OF BG", 2);
            VC_R1 = 0x21E4; /* graphics 1, sprites and BG 2, text 0 */
        }
    }
}

int main(void) {
    for (;;) {
        page_planes();
        page_scroll();
        page_large();
        page_raster();
        page_layers();
    }
}

/* DEEPER - screen: two graphic pages (256 x 256, 256 colours), one shown while
 * the other one is drawn; the text screen behind them; sprites in front.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"
#include "sine.h"

volatile u16 ticks, flip_wanted;
u16 frame_time;
void (*blank_hook)(void);

static u16 back;             /* page being drawn: 0 or 1 */
static u16 last_flip;
static s16 sky_next[2], sky_now[2];
static u16 sprites[2][64][4]; /* being collected / to be shown */
static u16 count[2], shown;

/* Two ways to use the graphic memory: pages 0 and 1 in turn, or page 0 only,
 * its left and its right half in turn, with a still picture of 512 x 512 dots
 * in page 1 behind it. */
static u8 pictured;
s16 picture_x, picture_y;

#define CRTC_OP REG16(0xE80480)
#define MARK(p) (((p) ? GVRAM1 : GVRAM0)[255 * 512 + 255])

/* Empty the hidden page with the clearing circuit of the CRTC: it needs up
 * to one picture on a real machine, but no time of the 68000. */
static void clear_start(void) {
    MARK(back) = 0xFF;
    CRTC_R(21) = back ? 0x000C : 0x0003;
    CRTC_OP = 2;
}

/* Called by the interrupt at the start of every vertical blank. */
void vsync(void) {
    ticks++;
    if (flip_wanted) {
        u16 i, n;
        volatile u32 *d = (volatile u32 *)SP_REG;
        const u32 *s = (const u32 *)sprites[1];
        if (pictured) {
            CRTC_R(12) = CRTC_R(14) = back ? 256 : 0;
        } else {
            VC_R2 = back ? 0x006C : 0x0063; /* text, sprites and this page */
            CRTC_R(10) = sky_now[0];
            CRTC_R(11) = sky_now[1];
        }
        n = count[1];
        for (i = 0; i < n; i++) {
            *d++ = *s++;
            *d++ = *s++;
        }
        for (; i < shown; i++) {
            d[1] = 0;
            d += 2;
        }
        shown = n;
        back ^= 1;
        frame_time = ticks - last_flip;
        last_flip = ticks;
        if (!pictured) clear_start();
        flip_wanted = 0;
    }
    if (pictured) {
        CRTC_R(16) = CRTC_R(18) = picture_x & 511;
        CRTC_R(17) = CRTC_R(19) = picture_y & 511;
    }
    if (blank_hook) blank_hook();
    sound_tick();
}

void frame_begin(void) {
    u16 start;
    while (flip_wanted) {}
    if (pictured) {
        /* What was drawn here is wiped out by whoever drew it. */
        draw_page = (u32)GVRAM0 + (back ? 512 : 0);
        return;
    }
    start = ticks;
    /* The last dot of the page tells when the clearing circuit is done. */
    while (MARK(back)) {
        if ((u16)(ticks - start) > 3) { /* no such circuit here */
            volatile u32 *p = (volatile u32 *)(back ? GVRAM1 : GVRAM0);
            u16 x, y;
            for (y = 0; y < 256; y++, p += 256)
                for (x = 0; x < 128; x++) p[x] = 0;
        }
    }
    draw_page = (u32)(back ? GVRAM1 : GVRAM0);
}

/* Everything that is on the screen comes from the text screen at first. */
static void blank_screen(void) {
    u16 i;
    while (flip_wanted) {}
    VC_R2 = 0x0060;
    for (i = 12; i < 20; i++) CRTC_R(i) = 0;
    for (i = 0; i < shown; i++) SP_REG[i * 4 + 3] = 0;
    count[0] = shown = 0;
}

void screen_pages(void) {
    blank_screen();
    pictured = 0;
    back = 1;
    CRTC_R(21) = 0x000F;
    CRTC_OP = 2;
}

void screen_picture(void) {
    blank_screen();
    pictured = 1;
    back = 1;
    picture_x = picture_y = 128;
}

u8 screen_hidden(void) { return back; }

void frame_end(void) {
    u16 i;
    for (i = 0; i < count[0]; i++) {
        u16 *d = sprites[1][i], *s = sprites[0][i];
        d[0] = s[0];
        d[1] = s[1];
        d[2] = s[2];
        d[3] = s[3];
    }
    count[1] = count[0];
    count[0] = 0;
    sky_now[0] = sky_next[0];
    sky_now[1] = sky_next[1];
    flip_wanted = 1;
}

void sky(s16 x, s16 y) {
    sky_next[0] = x & 1023;
    sky_next[1] = y & 1023;
}

s16 sin14(u16 a) {
    u16 i = a >> 8;
    s16 s = sine[i], n = sine[(i + 1) & 255];
    return (s16)((s << 7) + ((s16)(n - s) * (s16)((a & 255) >> 1)));
}
s16 cos14(u16 a) { return sin14(a + 16384); }

void sprite(s16 x, s16 y, u16 pattern, u16 attr) {
    u16 *s;
    if (count[0] >= 64 || x <= -16 || y <= -16 || x >= 256 || y >= 256) return;
    s = sprites[0][count[0]++];
    s[0] = x + 16;
    s[1] = y + 16;
    s[2] = attr | pattern;
    s[3] = 3;
}

/* Characters on BG layer 0: 8 x 8 dots, patterns 0-95. Its map is in the last
 * quarter of the pattern memory, so that there is room for 192 patterns. */
#define BG0 ((volatile u16 *)0xEBE000)
void hud(int col, int row, const char *s, int palette) {
    volatile u16 *p = BG0 + row * 64 + col;
    while (*s) *p++ = (u16)(palette << 8 | (*s++ - 32));
}
void hud_number(int col, int row, u32 v, int digits, int palette) {
    volatile u16 *p = BG0 + row * 64 + col;
    static const u32 ten[] = {1, 10, 100, 1000, 10000, 100000};
    while (digits--) {
        u16 n = 16;
        while (v >= ten[digits]) {
            v -= ten[digits];
            n++;
        }
        *p++ = (u16)(palette << 8 | n);
    }
}
void hud_clear(void) {
    u16 i;
    for (i = 0; i < 32 * 64; i++) BG0[i] = 0;
}

/* The sky over the city, dusk above and haze below, 512 x 512 dots at 512,
 * 512: only bands of colour with mixed borders, some stars, and far houses. */
static void city_sky(void) {
    static const u8 mix[8] = {0x00, 0x22, 0x55, 0x77, 0x00, 0x88, 0x55, 0xDD}; /* by quarter, even and odd lines */
    u16 y, p, x;
    u32 r = 99;
    for (y = 0; y < 512; y++) {
        /* Colours 1 (top) to 9 (horizon at 256), then 10-14 downwards. */
        u16 v, c, q;
        u32 lines[4];
        if (y < 256) v = 4 + (y * y >> 11);
        else if (y < 320) v = 40 + ((y - 256) >> 2);
        else v = 56;
        c = v >> 2;
        q = v & 3;
        for (p = 0; p < 4; p++) {
            u32 m = mix[(y & 1) << 2 | q], a, b;
            m |= m << 8;
            m |= m << 16;
            a = c >> p & 1 ? ~m : 0;
            b = (c + 1) >> p & 1 ? m : 0;
            lines[p] = a | b;
        }
        for (p = 0; p < 4; p++) {
            volatile u32 *t = (volatile u32 *)(TVRAM(p) + (u32)(512 + y) * 128 + 64);
            for (x = 0; x < 16; x++) t[x] = lines[p];
        }
        if (y < 200 && (y & 3) == 0) {
            u16 at;
            r = r * 69069 + 1;
            at = (r >> 16) & 255;
            for (p = 0; p < 4; p++) {
                volatile u8 *t = TVRAM(p) + (u32)(512 + y) * 128 + 64 + (at >> 3);
                t[0] |= 0x80 >> (at & 7);
                t[32] |= 0x80 >> (at & 7);
            }
        }
    }
    /* Houses against the horizon: colour 10. */
    for (x = 0; x < 32; x++) {
        u16 h;
        r = r * 69069 + 1;
        h = 3 + ((r >> 20) & 15) + ((r >> 25) & 3) * ((r >> 28) & 3);
        for (y = 256 - h; y < 256; y++)
            for (p = 0; p < 4; p++) {
                volatile u8 *t = TVRAM(p) + (u32)(512 + y) * 128 + 64 + x;
                t[0] = t[32] = 10 >> p & 1 ? 0xFF : 0;
            }
    }
}

void video_init(void) {
    u16 i, x, y, p;
    const u16 *s;
    volatile u16 *d;

    iocs1(IOCS_CRTMOD, 10); /* 256 x 256, 256 colours, 2 pages */
    iocs0(IOCS_G_CLR_ON);
    iocs0(IOCS_B_CUROFF);
    iocs0(IOCS_SP_INIT);
    SP_CTRL(4) = 0; /* display off while the patterns are written */
    for (i = 0; i < 256; i++) GR_PAL[i] = 0;
    for (i = 0; i < 256; i++) TX_PAL[i] = i < 16 ? 0 : art_palette[i & 255];
    s = art_patterns;
    d = PCG;
    for (i = 0; i < ART_PATTERNS * 64; i++) *d++ = *s++;
    for (i = 0; i < 128; i++) SP_REG[i * 4 + 3] = 0;
    hud_clear();
    iocs0(IOCS_SP_ON);
    SP_CTRL(0) = SP_CTRL(1) = SP_CTRL(2) = SP_CTRL(3) = 0;
    SP_CTRL(4) = 0x0203; /* sprites and BG layer 0 */

    /* The sky (512 x 256) four times, then the rings (320 x 288). */
    for (p = 0; p < 4; p++) {
        const u32 *q = (const u32 *)(art_sky + p * 16384);
        volatile u32 *t = (volatile u32 *)TVRAM(p);
        for (y = 0; y < 256; y++) {
            for (x = 0; x < 16; x++) {
                u32 v = *q++;
                t[x] = t[x + 16] = v;
                t[x + 32 * 256] = t[x + 32 * 256 + 16] = v;
            }
            t += 32;
        }
        q = (const u32 *)(art_rings + p * 11520);
        t = (volatile u32 *)TVRAM(p) + 32 * 512;
        for (y = 0; y < 288; y++) {
            for (x = 0; x < 10; x++) t[x] = *q++;
            t += 32;
        }
    }

    city_sky();

    VC_R1 = 0x09E4; /* sprites, then graphics (page 0 before 1), then text */
    VC_R2 = 0x0063;
    for (i = 12; i < 20; i++) CRTC_R(i) = 0;

    inverse[1] = 32767;
    for (i = 2; i < 258; i++) inverse[i] = (s16)((32768 + (i >> 1)) / i);
    for (i = 101; i < 16384; i++) view_reciprocal[i] = (s16)(((u32)FOCUS * 32768 + i) / ((u32)i * 2));
    back = 1;
    count[0] = count[1] = shown = 0;
}

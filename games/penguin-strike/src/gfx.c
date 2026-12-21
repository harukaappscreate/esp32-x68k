/* PENGUIN STRIKE - video: sprites, text, graphic pages and scrolling terrain.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * Screen: 256 x 256, 256 colours, 2 graphic pages (IOCS _CRTMOD 10).
 *   graphic page 0 (front): terrain, drawn row by row ahead of the scroll
 *                           (and the title logo)
 *   graphic page 1 (back):  star field
 *   text:                   score and messages (in front of everything)
 *   sprites:                between text and graphics
 * The BG layers of the sprite controller are not used. */
#include "game.h"

u16 idle_count;

/* ------------------------------------------------------------------ setup */

void video_init(void) {
    u16 i;
    const u8 *s;
    volatile u16 *d;

    iocs1(IOCS_CRTMOD, 10); /* 256 x 256, 256 colours, 2 pages */
    iocs0(IOCS_G_CLR_ON);
    iocs0(IOCS_B_CUROFF);
    iocs0(IOCS_SP_INIT);
    SP_CTRL(4) = 0; /* display off while the patterns are written */

    for (i = 0; i < GR_PAL_COUNT; i++) GR_PAL[i] = gr_palette[i];
    for (i = GR_PAL_COUNT; i < 256; i++) GR_PAL[i] = 0;
    for (i = 0; i < 7 * 16; i++) TX_PAL[i] = tx_palette[i];

    /* Sprite patterns. */
    s = pcg_data;
    d = PCG;
    for (i = 0; i < NUM_PATTERNS * 64; i++) {
        *d++ = ((u16)s[0] << 8) | s[1];
        s += 2;
    }
    /* All sprites off. */
    for (i = 0; i < 128; i++) SP_REG[i * 4 + 3] = 0;
    iocs0(IOCS_SP_ON);
    SP_CTRL(4) = 0x0200; /* sprites on, BG layers off */

    /* Text in front, then sprites, then graphics; page 0 before page 1. */
    VC_R1 = 0x12E4;
    VC_R2 = 0x006F; /* text, sprites, graphic pages 0 and 1 */
    CRTC_R(10) = 0; /* text scroll */
    CRTC_R(11) = 0;
    scroll_set(0, 0);
    text_clear();
}

void wait_vblank(void) {
    u16 n = 0;
    while (!(MFP_GPIP & 0x10)) n++; /* in a blank already: wait for the picture */
    while (MFP_GPIP & 0x10) n++;    /* picture: wait for the blank */
    idle_count = n;
}

/* Page 0 uses scroll registers R12-R15, page 1 R16-R19 (both 4-bit halves
 * of each 8-bit page get the same values). */
void scroll_set(u16 near_y, u16 far_y) {
    CRTC_R(12) = 0;
    CRTC_R(13) = near_y & 511;
    CRTC_R(14) = 0;
    CRTC_R(15) = near_y & 511;
    CRTC_R(16) = 0;
    CRTC_R(17) = far_y & 511;
    CRTC_R(18) = 0;
    CRTC_R(19) = far_y & 511;
}

/* ---------------------------------------------------------------- sprites */

u16 spr_buf[128 * 4];
u16 spr_n;
static u16 prev_nspr;

/* Call right after wait_vblank(). */
void spr_flush(void) {
    volatile u32 *d = (volatile u32 *)SP_REG;
    const u32 *s = (const u32 *)spr_buf;
    u16 i;
    for (i = 0; i < spr_n; i++) {
        *d++ = *s++;
        *d++ = *s++;
    }
    for (; i < prev_nspr; i++) {
        d[1] = 0;
        d += 2;
    }
    prev_nspr = spr_n;
}

/* ------------------------------------------------------------------- text */

void text_clear_row(int row) {
    u16 p, y, x;
    for (p = 0; p < 4; p++) {
        volatile u32 *t = (volatile u32 *)(TVRAM(p) + (u32)row * 8 * 128);
        for (y = 0; y < 8; y++) {
            for (x = 0; x < 8; x++) t[x] = 0;
            t += 32;
        }
    }
}

void text_clear(void) {
    int r;
    for (r = 0; r < 32; r++) text_clear_row(r);
}

void text_print(int col, int row, const char *s, int color) {
    u32 base = (u32)row * 8 * 128 + col;
    while (*s && col < 32) {
        int c = *s++;
        const u8 *g = &font8[((c < 32 || c > 127) ? 0 : c - 32) * 8];
        u16 p, y;
        for (p = 0; p < 4; p++) {
            volatile u8 *t = TVRAM(p) + base;
            u8 on = (color >> p) & 1;
            for (y = 0; y < 8; y++) {
                *t = on ? g[y] : 0;
                t += 128;
            }
        }
        base++;
        col++;
    }
}

void text_number(int col, int row, const u8 *digits, int n, int color) {
    char buf[12];
    int i;
    for (i = 0; i < n && i < 11; i++) buf[i] = '0' + digits[i];
    buf[i] = 0;
    text_print(col, row, buf, color);
}

/* ---------------------------------------------------------- graphic pages */

void gr_clear_page(int page) {
    volatile u32 *p = (volatile u32 *)(page ? GVRAM1 : GVRAM0);
    u16 y, x;
    for (y = 0; y < 512; y++) {
        for (x = 0; x < 128; x++) p[x] = 0;
        p += 256;
    }
}

static void gr_block(volatile u16 *page, int x, int y, int s, u16 c) {
    int i, j;
    for (j = 0; j < s; j++) {
        volatile u16 *p = page + (u32)((y + j) & 511) * 512 + x;
        for (i = 0; i < s; i++) p[i] = c;
    }
}

/* Big letters on page 0: shadow, outline, then a vertical gradient. */
static void big_text(int x0, int y0, const char *s, int sc) {
    int pass;
    for (pass = 0; pass < 3; pass++) {
        const char *q = s;
        int x = x0;
        while (*q) {
            const u8 *g = &font8[(*q - 32) * 8];
            int gy, gx;
            for (gy = 0; gy < 7; gy++) {
                for (gx = 0; gx < 7; gx++) {
                    if (!(g[gy] & (0x80 >> gx))) continue;
                    if (pass == 0) {
                        gr_block(GVRAM0, x + gx * sc + 3, y0 + gy * sc + 3, sc, 57);
                    } else if (pass == 1) {
                        gr_block(GVRAM0, x + gx * sc - 1, y0 + gy * sc - 1, sc + 2, 56);
                    } else {
                        gr_block(GVRAM0, x + gx * sc, y0 + gy * sc, sc, 40 + gy * 2 + (gx > 3));
                    }
                }
            }
            x += 8 * sc;
            q++;
        }
    }
}

void gr_title_logo(void) {
    big_text(44, 40, "PENGUIN", 3);
    big_text(56, 72, "STRIKE", 3);
}

/* ------------------------------------------------------------- star field */

void stars_init(void) {
    volatile u16 *pg = GVRAM1;
    u16 i;
    /* Faint nebula: dithered ellipses. */
    static const s16 neb[][5] = {
        {60, 80, 50, 34, 8}, {190, 200, 60, 40, 10}, {90, 330, 44, 60, 8},
        {200, 430, 56, 36, 10}, {30, 470, 40, 30, 9}, {150, 40, 30, 22, 7},
    };
    for (i = 0; i < sizeof(neb) / sizeof(neb[0]); i++) {
        s16 cx = neb[i][0], cy = neb[i][1], rx = neb[i][2], ry = neb[i][3];
        u16 col = neb[i][4];
        s16 y, x;
        for (y = -ry; y <= ry; y++) {
            /* Half widths of the ellipse and of its solid core on this row. */
            u16 ay = (u16)(y < 0 ? -y : y);
            u16 k = (u16)((u32)ay * 32 / (u16)ry);
            s16 hw = (s16)((u32)rx * circ_tab[32 * 33 + k] / 32);
            /* Core: an inner ellipse at 70% of the size. */
            u16 k2 = (u16)((u32)ay * 46 / (u16)ry);
            s16 core = k2 > 32 ? -1 : (s16)((u32)rx * circ_tab[32 * 33 + k2] * 11 / (16 * 32));
            volatile u16 *row = pg + (u32)((cy + y) & 511) * 512;
            for (x = -hw; x <= hw; x++) {
                s16 px = cx + x;
                if ((u16)px > 255) continue;
                if ((x < -core || x > core) && ((x + y) & 1)) continue;
                row[px] = col;
            }
        }
    }
    for (i = 0; i < 260; i++) {
        u16 x = rnd() & 255, y = rnd() & 511, k = rnd() & 15;
        u16 c = k < 7 ? 1 : k < 11 ? 2 : k < 13 ? 6 : k < 14 ? 5 : 3;
        pg[(u32)y * 512 + x] = c;
        if (k == 15) { /* a few bright crosses */
            pg[(u32)y * 512 + x] = 4;
            if (x > 0) pg[(u32)y * 512 + x - 1] = 2;
            if (x < 255) pg[(u32)y * 512 + x + 1] = 2;
            pg[(u32)((y + 1) & 511) * 512 + x] = 2;
            pg[(u32)((y - 1) & 511) * 512 + x] = 2;
        }
    }
}

/* ---------------------------------------------------------------- terrain */

enum { F_NONE, F_ROCK, F_PLATE, F_GIRDER };

typedef struct {
    u8 kind, seed;
    s16 x0, x1;        /* screen columns (inclusive) */
    s16 cx, r, kr;     /* rock: centre column, radius, light factor */
    u16 wb, wt;        /* world rows, bottom and top (inclusive) */
    u16 cy;            /* rock centre row */
} Feature;

#define NFEAT 12
static Feature feat[NFEAT];
static u16 drawn_to;   /* next world row to draw */
static u16 next_spawn; /* world row of the next feature */

void terrain_reset(void) {
    u16 i;
    for (i = 0; i < NFEAT; i++) feat[i].kind = F_NONE;
    drawn_to = 0;
    next_spawn = 280;
}

static Feature *feat_alloc(void) {
    u16 i;
    for (i = 0; i < NFEAT; i++)
        if (feat[i].kind == F_NONE) return &feat[i];
    return 0;
}

static void spawn(u16 w, u16 section) {
    Feature *f;
    if (section == 1) { /* asteroid field */
        f = feat_alloc();
        if (f) {
            s16 r = 7 + (rnd() & 15);
            if ((rnd() & 3) == 0) r += 8;
            f->kind = F_ROCK;
            f->r = r;
            f->kr = (s16)(1024 / r);
            f->cx = (s16)(rnd() & 255);
            f->cy = w + r;
            f->wb = w;
            f->wt = w + 2 * r;
            f->seed = (u8)rnd();
        }
        next_spawn = w + 22 + (rnd() & 31);
    } else if (section == 2) { /* colony hull */
        f = feat_alloc();
        if (f) {
            u16 k = rnd() & 7;
            if (k < 2) {
                f->kind = F_GIRDER;
                f->x0 = 0;
                f->x1 = 255;
                f->wb = w;
                f->wt = w + 11;
                next_spawn = w + 40 + (rnd() & 31);
            } else {
                s16 width = 48 + (rnd() & 63) + (k > 5 ? 48 : 0);
                s16 x0 = (s16)((rnd() & 1) ? 0 : 256 - width);
                if (k == 4) x0 = 64 + (rnd() & 63);
                f->kind = F_PLATE;
                f->x0 = x0;
                f->x1 = x0 + width - 1;
                if (f->x1 > 255) f->x1 = 255;
                f->wb = w;
                f->wt = w + 48 + (rnd() & 63);
                f->seed = (u8)rnd();
                next_spawn = w + 24 + (rnd() & 47);
            }
        } else {
            next_spawn = w + 16;
        }
    } else {
        next_spawn = w + 32;
    }
}

static void draw_rock_row(volatile u16 *row, Feature *f, u16 w) {
    s16 ly = (s16)(w - f->cy);
    s16 ay = ly < 0 ? -ly : ly;
    s16 hw, dx, x;
    if (ay > f->r) return;
    hw = circ_tab[f->r * 33 + ay];
    for (dx = -hw; dx <= hw; dx++) {
        u16 c;
        x = f->cx + dx;
        if ((u16)x > 255) continue;
        if (dx == -hw || dx == hw || ay == f->r) {
            c = 16;
        } else {
            s16 b = (s16)(((s16)(ly - dx) * f->kr) >> 8);
            if (b < -3) b = -3;
            if (b > 4) b = 4;
            c = (u16)(19 + b);
            if ((((u16)x * 7 + w * 13 + f->seed) & 31) == 0) c -= 2;
        }
        row[x] = c;
    }
}

static void draw_plate_row(volatile u16 *row, Feature *f, u16 w) {
    u16 ly = w - f->wb, h = f->wt - f->wb + 1;
    u16 pat[16];
    u16 i, base;
    volatile u16 *p;
    s16 n;
    u8 lamp = (f->seed >> 2) & 3;
    if (ly == 0 || ly == h - 1) {
        base = ly == 0 ? 24 : 27;
        for (i = 0; i < 16; i++) pat[i] = base;
    } else if ((ly & 15) == 0) {
        for (i = 0; i < 16; i++) pat[i] = 28;
    } else if ((ly & 15) == 15) {
        for (i = 0; i < 16; i++) pat[i] = 26;
    } else {
        for (i = 0; i < 16; i++) pat[i] = 25;
        pat[0] = 28;
        pat[1] = 26;
        if ((ly & 15) == 8 && (f->seed & 1)) pat[5] = pat[6] = pat[9] = pat[10] = 31;
        if ((ly & 31) == 20 && lamp) pat[8] = lamp == 1 ? 29 : 30;
        if ((f->seed & 2) && ly > 2 && ly < 9) /* hazard stripes */
            for (i = 0; i < 16; i++)
                if ((i + ly) & 8) pat[i] = 32 + ((i + ly) & 1);
    }
    p = row + f->x0;
    n = f->x1 - f->x0 + 1;
    i = 0;
    while (n-- > 0) *p++ = pat[i++ & 15];
    row[f->x0] = 27;
    row[f->x1] = 24;
}

static void draw_girder_row(volatile u16 *row, Feature *f, u16 w) {
    u16 ly = w - f->wb;
    u16 pat[16];
    u16 x, i;
    if (ly == 0 || ly == 11 || ly == 1 || ly == 10) {
        u16 c = ly == 0 ? 24 : ly == 11 ? 26 : 25;
        u32 c2 = ((u32)c << 16) | c;
        volatile u32 *r32 = (volatile u32 *)row;
        for (x = 0; x < 128; x++) r32[x] = c2;
        return;
    }
    for (i = 0; i < 16; i++) {
        u16 a = (i + ly) & 15, b = (i - ly) & 15;
        pat[i] = (a == 0 || b == 0) ? 25 : (a == 1 || b == 1) ? 24 : 0;
    }
    for (x = 0; x < 256; x++) {
        u16 c = pat[x & 15];
        if (c) row[x] = c;
    }
}

static void draw_row(u16 w, u16 section) {
    volatile u16 *row = GVRAM0 + (u32)((255 - w) & 511) * 512;
    volatile u32 *r32 = (volatile u32 *)row;
    u16 i;
    for (i = 0; i < 128; i++) r32[i] = 0;
    while (next_spawn <= w) spawn(next_spawn, section);
    for (i = 0; i < NFEAT; i++) {
        Feature *f = &feat[i];
        if (f->kind == F_NONE) continue;
        if (w > f->wt) {
            f->kind = F_NONE;
            continue;
        }
        if (w < f->wb) continue;
        if (f->kind == F_ROCK) draw_rock_row(row, f, w);
        else if (f->kind == F_PLATE) draw_plate_row(row, f, w);
        else draw_girder_row(row, f, w);
    }
}

/* Make sure every row up to the top of the screen (plus a margin) exists. */
void terrain_step(u16 scroll_t, u16 section) {
    u16 need = scroll_t + 258;
    u16 n = 0;
    while (drawn_to <= need && n < 300) {
        draw_row(drawn_to, section);
        drawn_to++;
        n++;
    }
}

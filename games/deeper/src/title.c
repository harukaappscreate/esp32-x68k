/* DEEPER - the title: six letters made of boxes, turning in front of the sky.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"

/* Letters on a grid of 5 x 7, in rectangles x0 y0 x1 y1. */
static const s8 parts[][5] = {
    {0, 0, 0, 1, 7}, {0, 1, 0, 4, 1}, {0, 1, 6, 4, 7}, {0, 4, 1, 5, 6},                  /* D */
    {1, 0, 0, 1, 7}, {1, 1, 0, 5, 1}, {1, 1, 3, 4, 4}, {1, 1, 6, 5, 7},                  /* E */
    {2, 0, 0, 1, 7}, {2, 1, 0, 5, 1}, {2, 1, 3, 4, 4}, {2, 1, 6, 5, 7},                  /* E */
    {3, 0, 0, 1, 7}, {3, 1, 0, 4, 1}, {3, 1, 3, 4, 4}, {3, 4, 1, 5, 3},                  /* P */
    {4, 0, 0, 1, 7}, {4, 1, 0, 5, 1}, {4, 1, 3, 4, 4}, {4, 1, 6, 5, 7},                  /* E */
    {5, 0, 0, 1, 7}, {5, 1, 0, 4, 1}, {5, 1, 3, 4, 4}, {5, 4, 1, 5, 3}, {5, 3, 4, 4, 5}, {5, 4, 5, 5, 7}, /* R */
};
#define PARTS (sizeof(parts) / sizeof(parts[0]))
static s16 points[PARTS * 4][3];
static struct point table[PARTS * 4];
static struct coordinate coordinates[80];
static const struct view view = {table, coordinates};
static u16 polygons[PARTS * 8], list[PARTS + 1];
static s16 front[(PARTS + 1) * 14], display[(PARTS * 2 + 2) * 14];

void title_enter(void) {
    static u8 ready;
    u16 i, k;
    if (!ready) {
        for (i = 0; i < PARTS; i++) {
            const s8 *p = parts[i];
            s16 x = p[0] * 76 - 220;
            const s16 xs[2] = {x + p[1] * 12, x + p[3] * 12}, ys[2] = {p[2] * 14 - 49, p[4] * 14 - 49};
            for (k = 0; k < 4; k++) {
                points[i * 4 + k][0] = xs[k == 1 || k == 2];
                points[i * 4 + k][1] = ys[k >> 1];
                points[i * 4 + k][2] = 0;
                polygons[i * 8 + 4 + k] = (i * 4 + k) * 16;
            }
            polygons[i * 8] = 3;
            polygons[i * 8 + 1] = 1;
            polygons[i * 8 + 2] = 38;
            polygons[i * 8 + 3] = 0;
            list[i + 1] = i * 16;
        }
        list[0] = PARTS;
        view_points((struct view *)&view, (const s16(*)[3])points, PARTS * 4);
        ready = 1;
    }
    screen_pages();
    for (i = 0; i < 256; i++) GR_PAL[i] = ship.palette[i];
}

static s16 *letters(s16 *d, u16 t) {
    s16 a = sine[(t >> 1) & 255] * 40, s = sin14(a), c = cos14(a);
    s16 *p = d, *end;
    u16 i;
    view_matrix[0][0] = c;
    view_matrix[0][1] = (s16)(sine[(t >> 2) & 255]) * 8;
    view_matrix[0][2] = s;
    view_matrix[1][0] = 0;
    view_matrix[1][1] = 16384;
    view_matrix[1][2] = (s16)(sine[((t >> 1) + 64) & 255]) * 40;
    view_matrix[2][0] = view_matrix[2][1] = 0;
    view_matrix[2][2] = 16384;
    view_offset[0] = 0;
    view_offset[1] = -200;
    view_offset[2] = 1900 + (t < 60 ? (60 - t) * 100 : 0);
    view_stamp++;
    end = collect(&view, polygons, list, d);
    for (i = 0; p < end; p += 4 + p[1] * 2 + 2, i++) p[0] = 32 + (sine[(t * 2 - (p[2] & 255)) & 255] >> 4);
    return end;
}

void title_frame(u16 t) {
    s16 *d, *s, *end;
    static const u8 name[8] = {0, 1, 2, 3, 4, 5, 0, 1};
    u16 i;
    sky(t >> 1, 0);
    for (i = 0; i < 8; i++) {
        s16 x = 64 + i * 16 - (i > 2 ? 6 : 0) + 3, late = t < 90 + i * 8 ? (90 + i * 8 - t) * 4 : 0;
        if (late < 200) sprite(x + late, 154 + (sine[(t * 3 - i * 20) & 255] >> 6), ART_KANJI + name[i], 0x900);
    }
    /* A dark copy behind makes them thick. */
    end = letters(front, t);
    d = display;
    for (s = front; s < end;) {
        s16 n = s[1] + 2;
        *d++ = 66 + (drum_kick >> 1);
        *d++ = s[1];
        for (s += 2; n--; s += 2) {
            *d++ = s[0] > 253 ? 256 : s[0] + 3;
            *d++ = s[1] > 253 ? 256 : s[1] + 3;
        }
    }
    for (s = front; s < end;) *d++ = *s++;
    *d = 0;
    frame_begin();
    polygons_draw(display);
}

/* DEEPER - the scenes made of polygons: the camera follows its rails, and
 * tools/world.py has worked out what can be seen from where.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"

static struct point points[1280];
static struct coordinate coordinates[640];
static const struct view view = {points, coordinates};
static s16 display[4096];
static const struct world *now;

#define DUST 18
static s16 dust[DUST][3];

void world_open(const struct world *w) {
    u16 i;
    u32 r = 12345;
    now = w;
    for (i = 0; i < w->n_coordinates; i++) {
        coordinates[i].value = w->coordinates[i];
        coordinates[i].stamp = 0;
    }
    for (i = 0; i < w->n_points; i++) {
        points[i].at[0] = w->points[i][0];
        points[i].at[1] = w->points[i][1];
        points[i].at[2] = w->points[i][2];
        points[i].stamp = 0;
    }
    view_stamp = 1;
    for (i = 0; i < DUST; i++) {
        u16 k;
        for (k = 0; k < 3; k++) {
            r = r * 69069 + 1;
            dust[i][k] = (s16)(r >> 16);
        }
    }
    for (i = 0; i < 256; i++) GR_PAL[i] = w->palette[i];
}

static void camera(const struct camera *c) {
    u16 r;
    for (r = 0; r < 3; r++) {
        const s16 *m = c->m + r * 3;
        view_matrix[0][r] = m[0];
        view_matrix[1][r] = m[1];
        view_matrix[2][r] = m[2];
        view_offset[r] = (s16)((32768 - muls16(m[0], c->pos[0]) - muls16(m[1], c->pos[1]) - muls16(m[2], c->pos[2])) >> 14);
    }
}

/* Specks that pass by: they are what makes the speed visible. */
static void specks(const struct camera *c) {
    u16 i;
    for (i = 0; i < DUST; i++) {
        s16 v[3], w[3];
        u16 k;
        for (k = 0; k < 3; k++) v[k] = (s16)((dust[i][k] - (c->pos[k] >> 2)) & 1023) - 512;
        w[2] = (s16)((muls16(c->m[6], v[0]) + muls16(c->m[7], v[1]) + muls16(c->m[8], v[2])) >> 12);
        if (w[2] < 300 || w[2] > 2047) continue;
        w[0] = (s16)((muls16(c->m[0], v[0]) + muls16(c->m[1], v[1]) + muls16(c->m[2], v[2])) >> 12);
        w[1] = (s16)((muls16(c->m[3], v[0]) + muls16(c->m[4], v[1]) + muls16(c->m[5], v[2])) >> 12);
        k = view_reciprocal[w[2] >> 1];
        sprite((s16)(muls16(w[0], k) >> 15) + 120, (s16)(muls16(w[1], k) >> 15) + 120, ART_DUST + (w[2] >> 9), 0x100);
    }
}

/* With every hit of the snare something blows up somewhere. */
static struct { u16 point, start; } fire[3];
static u8 seen_snares, next_fire;

static void explosions(const u16 *list, u16 n, u8 often) {
    static u16 r = 1;
    u16 i;
    if (snares != seen_snares) {
        seen_snares = snares;
        for (i = 0; i < 6 && often; i++) {
            const u16 *p;
            u16 k;
            r = r * 25173 + 13849;
            p = (const u16 *)((const u8 *)now->polygons + list[(u16)(((u32)(r >> 4) * n) >> 12)]);
            k = p[4] >> 4;
            if (points[k].code || points[k].stamp != view_stamp || points[k].z > 7000 || points[k].z < 900) continue;
            if (++next_fire >= 3) next_fire = 0;
            fire[next_fire].point = k;
            fire[next_fire].start = ticks;
            if (--often == 0) break;
        }
    }
    for (i = 0; i < 3; i++) {
        u16 k = fire[i].point, age = ticks - fire[i].start;
        if (age >= 20 || points[k].stamp != view_stamp || points[k].code) continue;
        explosion_draw(points[k].x, points[k].y, age);
    }
}

void world_frame(u16 step, s16 sky_x, s16 sky_y, u8 often) {
    const struct camera *c;
    const u16 *l;
    s16 *d;

    if (step >= now->steps) step = now->steps - 1;
    c = &now->flight[step];
    if (sky_x) sky(sky_x + (c->sky_x & 255), c->sky_y > 128 ? sky_y + 128 : c->sky_y < -128 ? sky_y - 128 : sky_y + c->sky_y);
    else sky(c->sky_x, c->sky_y);
    camera(c);
    game_hud();
    specks(c);
    view_stamp++;
    l = now->lists + c->list;
    d = collect(&view, now->polygons, l, display);
    explosions(l + 1, l[0], often);
    fighter_draw(d, 0);
    frame_begin();
    polygons_draw(display);
}

void space_frame(u16 t) {
    sky(t >> 1, 0);
    camera(now->flight);
    specks(now->flight + ((t >> 1) & 511));
    fighter_draw(display, 0);
    frame_begin();
    polygons_draw(display);
}

/* In the vertical blank: lights that run, the glow of gun and engines. */
void world_blank(u16 t, s16 brighter) {
    static const u16 run[RUN_COUNT] = {0xFFFE, 0xE73E, 0x9BA4, 0x9BA4};
    static u16 on;
    static s16 glow = 99;
    u16 i;
    s16 g;
    if (!(t & 1)) {
        volatile u16 *p = GR_PAL + RUN_FIRST;
        if (++on >= RUN_COUNT) on = 0;
        for (i = 0; i < RUN_COUNT; i++) {
            s16 k = i - on;
            if (k < 0) k += RUN_COUNT;
            *p++ = run[k] ? run[k] : 0x5296;
        }
    }
    g = (sine[(t * 5) & 255] >> 5) + (drum_kick >> 2) + brighter;
    if (g == glow) return;
    glow = g;
    for (i = 0; i < GLOW_COUNT; i++) {
        s16 k = i + g;
        if (k < 0) k = 0;
        GR_PAL[GLOW_FIRST + i] = k >= GLOW_COUNT ? FLASH : now->palette[GLOW_FIRST + k];
    }
}

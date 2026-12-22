/* DEEPER - the fighter of the player, and explosions.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"

#define STEEL(n) 1, 1 + (n)
#define DARK(n) 41, 41 + (n)
#define RED(n) 65, 65 + (n)
#define GLOW(n) 89, 89 + (n)
#define P(n) ((n) * 16)

static const s16 points[][3] = {
    {0, -3, 96},                                                    /* 0 nose */
    {-8, 5, 30}, {8, 5, 30}, {-10, -7, 20}, {10, -7, 20},           /* 1-4 middle */
    {-10, 9, -46}, {10, 9, -46}, {-11, -8, -48}, {11, -8, -48},     /* 5-8 tail */
    {0, 15, -6},                                                    /* 9 cockpit */
    {-78, -14, -52}, {78, -14, -52}, {-80, -12, -20}, {80, -12, -20}, /* 10-13 wing tips */
    {-20, 34, -64}, {20, 34, -64}, {-12, 4, -18}, {12, 4, -18},     /* 14-17 fins */
    {-7, 5, -50}, {7, 5, -50}, {7, -5, -50}, {-7, -5, -50},         /* 18-21 engine */
};
/* From far to near as seen from behind, clockwise. Only those that face the
 * camera are drawn. */
static const u16 polygons[] = {
    3, STEEL(25), 2, P(3), P(7), P(10), P(12),     /* wings from above */
    3, STEEL(29), 2, P(4), P(13), P(11), P(8),
    3, DARK(8), 2, P(3), P(12), P(10), P(7),       /* wings from below */
    3, DARK(10), 2, P(4), P(8), P(11), P(13),
    3, DARK(6), 2, P(3), P(7), P(8), P(4),         /* belly */
    2, RED(8), 2, P(0), P(3), P(4),
    3, STEEL(27), 2, P(1), P(3), P(7), P(5),       /* sides */
    3, STEEL(33), 2, P(2), P(6), P(8), P(4),
    2, STEEL(29), 2, P(0), P(1), P(3),
    2, STEEL(35), 2, P(0), P(4), P(2),
    2, STEEL(39), 2, P(0), P(2), P(1),             /* top */
    2, GLOW(4), 2, P(1), P(2), P(9),
    2, STEEL(31), 2, P(1), P(9), P(5),
    2, STEEL(37), 2, P(2), P(6), P(9),
    2, STEEL(35), 2, P(9), P(6), P(5),
    2, RED(16), 2, P(16), P(5), P(14),             /* fins */
    2, RED(12), 2, P(16), P(14), P(5),
    2, RED(12), 2, P(17), P(6), P(15),
    2, RED(16), 2, P(17), P(15), P(6),
    3, DARK(9), 2, P(5), P(6), P(8), P(7),         /* tail */
    3, GLOW(13), 2, P(18), P(19), P(20), P(21),
};
#define POINTS (sizeof(points) / sizeof(points[0]))
#define POLYGONS 21

static struct point table[POINTS];
static struct coordinate coordinates[POINTS * 3];
static struct view view = {table, coordinates};
static u16 list[POLYGONS + 1];

void fighter_init(void) {
    u16 i, at = 0;
    view_points(&view, points, POINTS);
    list[0] = POLYGONS;
    for (i = 0; i < POLYGONS; i++) {
        list[i + 1] = at * 2;
        at += 5 + polygons[at];
    }
}

/* Scenes that need the colours for themselves leave the last 24. */
u16 fighter_colour(u16 c) {
    if (c < 41) return 232 + (c >> 2);
    if (c < 65) return 243 + ((c - 41) >> 2);
    if (c < 89) return 249 + ((c - 65) >> 3);
    return 252 + ((c - 89) >> 2);
}

void fighter_palette(void) {
    u16 i;
    for (i = 1; i < 105; i++) GR_PAL[fighter_colour(i)] = ship.palette[i];
}

/* Adds the polygons to the display list at d. */
s16 *fighter_draw(s16 *d, u8 few_colours) {
    s16 s, c, shift = player.vx >> 3, tilt = -2400 - player.vy * 40, *end, a;
    if (player.dead > 60 || (player.blink & 4)) {
        d[0] = 0;
        return d;
    }
    a = player.vx * 60 + (sine[(ticks * 2) & 255] << 2);
    s = sin14((u16)a);
    c = cos14((u16)a);
    view_matrix[0][0] = c;
    view_matrix[0][1] = s;
    view_matrix[0][2] = 0;
    view_matrix[1][0] = s;
    view_matrix[1][1] = -c;
    view_matrix[1][2] = tilt;
    view_matrix[2][0] = player.vx * 40;
    view_matrix[2][1] = tilt;
    view_matrix[2][2] = 16000;
    view_offset[0] = player.x * 4 + 2;
    view_offset[1] = player.y * 4 + 2;
    view_offset[2] = PLAYER_Z * 4;
    view_stamp++;
    end = collect(&view, polygons, list, d);
    for (; d < end; d += 4 + d[1] * 2 + 2) {
        if (d[0] < 41) d[0] += shift;
        if (few_colours) d[0] = fighter_colour(d[0]);
    }
    return end;
}

/* Explosion of 32 x 32 dots around x, y; age in pictures. */
void explosion_draw(s16 x, s16 y, u16 age) {
    u16 p;
    if (age >= 20) return;
    p = ART_FIRE + (age / 5) * 4;
    sprite(x - 16, y - 16, p, 0x200);
    sprite(x, y - 16, p + 1, 0x200);
    sprite(x - 16, y, p + 2, 0x200);
    sprite(x, y, p + 3, 0x200);
}

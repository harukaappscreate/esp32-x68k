/* DEEPER - scenes 3 and 5 and the way back: a still picture whose colours
 * move, with a few polygons in front.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "back.h"
#include "art.h"

static s16 display[2][900]; /* what is in the two halves of page 0 */

/* Wipe out what was drawn here two pictures ago: the same again, with a
 * colour whose lower half is 0. */
static void wipe(u8 which) {
    s16 *d;
    for (d = display[which]; d[0]; d += 4 + d[1] * 2 + 2) d[0] = 0x100;
    polygons_draw(display[which]);
    display[which][0] = 0;
}

static void clear_front(void) {
    volatile u32 *p = (volatile u32 *)GVRAM0;
    u32 n = 512 * 64;
    while (n--) {
        *p++ = 0;
        *p++ = 0;
        *p++ = 0;
        *p++ = 0;
    }
    display[0][0] = display[1][0] = 0;
}

/* ------------------------------------------------------------- the tunnel */

static u8 backwards;
static u16 place;      /* rings passed, * 16 */
static u8 gates_until;

/* Walls that close a part of the tunnel. */
#define P(n) ((n) * 16)
static const s16 gate_points[][3] = {
    {-125, -300, 0}, {125, -300, 0}, {300, -125, 0}, {300, 125, 0}, {125, 300, 0}, {-125, 300, 0}, {-300, 125, 0}, {-300, -125, 0}, /* 0-7 */
    {-30, -300, 0}, {-30, 300, 0}, {-52, -300, 0}, {-52, 300, 0},   /* 8-11: a wall on the left */
    {-300, -44, 0}, {300, -44, 0}, {300, 44, 0}, {-300, 44, 0},     /* 12-15: a bar */
    {-300, -30, 0}, {300, -30, 0}, {300, 30, 0}, {-300, 30, 0},     /* 16-19 */
    {-70, -70, 0}, {70, -70, 0}, {70, 70, 0}, {-70, 70, 0},         /* 20-23: a hole */
    {-86, -86, 0}, {86, -86, 0}, {86, 86, 0}, {-86, 86, 0},         /* 24-27 */
};
static const u16 gate_polygons[] = {
    5, 225, 229, 1, P(0), P(8), P(9), P(5), P(6), P(7),   /* 0: left half */
    3, 225, 231, 1, P(8), P(9), P(11), P(10),             /* 20 */
    3, 225, 229, 1, P(12), P(13), P(14), P(15),           /* 36: bar */
    3, 225, 231, 1, P(16), P(17), P(18), P(19),           /* 52 */
    3, 225, 229, 1, P(0), P(1), P(21), P(20),             /* 68: all but the middle */
    3, 225, 228, 1, P(1), P(2), P(3), P(21),              /* 84 */
    3, 225, 228, 1, P(21), P(3), P(4), P(22),             /* 100 */
    3, 225, 229, 1, P(22), P(4), P(5), P(23),             /* 116 */
    3, 225, 228, 1, P(23), P(5), P(6), P(7),              /* 132 */
    3, 225, 228, 1, P(23), P(7), P(0), P(20),             /* 148 */
    3, 225, 231, 1, P(24), P(25), P(21), P(20),           /* 164: its frame */
    3, 225, 231, 1, P(21), P(25), P(26), P(22),           /* 180 */
    3, 225, 231, 1, P(23), P(22), P(26), P(27),           /* 196 */
    3, 225, 231, 1, P(24), P(20), P(23), P(27),           /* 212 */
};
static const u16 gate_lists[3][11] = {
    {2, 0, 20},
    {2, 36, 52},
    {10, 68, 84, 100, 116, 132, 148, 164, 180, 196, 212},
};
static struct point gate_table[28];
static struct coordinate gate_coordinates[60];
static struct view gate_view = {gate_table, gate_coordinates};

#define GATES 4
static struct { u8 kind, on; s16 z; u16 turn; s16 spin; } gate[GATES];

static void identity(u16 turn, s16 z) {
    s16 s = sin14(turn), c = cos14(turn);
    view_matrix[0][0] = c;
    view_matrix[0][1] = s;
    view_matrix[0][2] = 0;
    view_matrix[1][0] = -s;
    view_matrix[1][1] = c;
    view_matrix[1][2] = 0;
    view_matrix[2][0] = view_matrix[2][1] = 0;
    view_matrix[2][2] = 16384;
    view_offset[0] = view_offset[1] = 2;
    view_offset[2] = z;
}

void tunnel_enter(u8 back) {
    static u8 ready;
    const u8 *r = back_tunnel;
    u16 y, x, i;
    if (!ready) view_points(&gate_view, gate_points, 28);
    ready = 1;
    screen_picture();
    backwards = back;
    place = 0;
    gates_until = 0;
    for (i = 0; i < GATES; i++) gate[i].on = 0;
    clear_front();
    for (y = 0; y < 256; y++) {
        volatile u16 *a = GVRAM1 + (u32)(256 + y) * 512 + 256, *b = GVRAM1 + (u32)(255 - y) * 512 + 256;
        volatile u16 *c = a, *d = b;
        for (x = 0; x < 256;) {
            u16 n = *r++, v = *r++;
            x += n;
            while (n--) {
                *a++ = v;
                *b++ = v;
                *--c = v;
                *--d = v;
            }
        }
    }
    for (i = 0; i < 7; i++) {
        /* The gates: from the dark to a bright edge. */
#define RGB(r, g, b) ((g) << 11 | (r) << 6 | (b) << 1)
        static const u16 steel[7] = {RGB(3, 3, 6), RGB(6, 6, 10), RGB(10, 10, 15), RGB(14, 15, 21), RGB(19, 20, 26), RGB(25, 26, 30), RGB(31, 20, 6)};
        GR_PAL[225 + i] = steel[i];
    }
    GR_PAL[0] = 0;
    fighter_palette();
    tunnel_blank(0);
    VC_R2 = 0x004F; /* sprites and both pages; no text */
}

static void step_gates(u16 t) {
    u16 i;
    static const u8 order[] = {0, 2, 1, 0, 2, 1, 1, 0};
    if (backwards || t > 56 * BEAT || t < 6 * BEAT) {
        if (t < 6 * BEAT) gates_until = 0;
    } else if (t / (4 * BEAT) != gates_until) {
        gates_until = t / (4 * BEAT);
        for (i = 0; i < GATES; i++)
            if (!gate[i].on) {
                u16 k = gates_until;
                gate[i].on = 1;
                gate[i].kind = order[k & 7];
                gate[i].z = 4000;
                gate[i].turn = k * 12000;
                gate[i].spin = gate[i].kind == 2 ? 0 : k & 1 ? 90 : -90;
                if (k < 4) gate[i].spin = 0;
                break;
            }
    }
    for (i = 0; i < GATES; i++) {
        s16 was = gate[i].z;
        if (!gate[i].on) continue;
        gate[i].z -= frame_ticks * 26;
        gate[i].turn += frame_ticks * gate[i].spin;
        if (was >= PLAYER_Z && gate[i].z < PLAYER_Z) {
            /* Where is the fighter, seen from the gate? */
            s16 s = sin14(gate[i].turn), c = cos14(gate[i].turn);
            s16 x = (s16)((muls16(player.x, c) + muls16(player.y, s)) >> 14);
            s16 y = (s16)((muls16(player.y, c) - muls16(player.x, s)) >> 14);
            u8 hit = gate[i].kind == 0 ? x < -4 : gate[i].kind == 1 ? y < 58 && y > -58 : x > 80 || x < -80 || y > 80 || y < -80;
            if (hit) game_hurt();
            else game_score(500);
        }
        if (gate[i].z < 80) gate[i].on = 0;
    }
}

/* The demo knows the way through the next gate. */
u8 tunnel_way(s16 *x, s16 *y) {
    u16 i, best = 0xFFFF;
    s16 z = 2600;
    for (i = 0; i < GATES; i++)
        if (gate[i].on && gate[i].z > PLAYER_Z - 40 && gate[i].z < z) {
            z = gate[i].z;
            best = i;
        }
    if (best == 0xFFFF) return 0;
    {
        u16 a = gate[best].turn + (u16)((z - PLAYER_Z) / 26) * gate[best].spin;
        s16 s = sin14(a), c = cos14(a), gx = gate[best].kind == 0 ? 90 : 0, gy = gate[best].kind == 1 ? 100 : 0;
        *x = (s16)((muls16(gx, c) - muls16(gy, s)) >> 14);
        *y = (s16)((muls16(gx, s) + muls16(gy, c)) >> 14);
        if (gate[best].kind == 1 && *y > 95) *x += *x > 0 ? 20 : -20;
    }
    return 1;
}

void tunnel_frame(u16 t) {
    s16 *d;
    s16 z = 32767;
    u8 which, i, k;
    game_hud();
    step_gates(t);
    picture_x = 128 - player.x / 3 + (sine[(t >> 1) & 255] >> 2);
    picture_y = 128 - player.y / 3 + (sine[(t * 3 >> 2) & 255] >> 3);
    if (backwards && !(t & 3)) game_burst(256 - picture_x + 0 + (sine[(t * 37) & 255] >> 3), 256 - picture_y + (sine[(t * 91) & 255] >> 3), t & 4);
    frame_begin();
    which = screen_hidden();
    wipe(which);
    d = display[which];
    /* From far to near. */
    for (k = 0; k < GATES; k++) {
        s16 far = 0;
        u8 at = 255;
        for (i = 0; i < GATES; i++)
            if (gate[i].on && gate[i].z < z && gate[i].z > far) {
                far = gate[i].z;
                at = i;
            }
        if (at == 255) break;
        z = far;
        identity(gate[at].turn, far * 4);
        view_stamp++;
        d = collect(&gate_view, gate_polygons, gate_lists[gate[at].kind], d);
    }
    fighter_draw(d, 1);
    polygons_draw(display[which]);
}

void tunnel_blank(u16 t) {
    volatile u16 *p = GR_PAL + 1;
    const u16 *shade = back_shades[backwards][0];
    u16 ring, i, row;
    static u16 last;
    if (t & 1) return;
    i = t - last;
    last = t;
    if (i > 8) i = 2;
    place += backwards ? -(s16)(i * 9) : (s16)(i * (6 + (drum_kick >> 1)));
    row = place >> 4;
    for (ring = 0; ring < TUNNEL_RINGS; ring++, shade += 16) {
        const u8 *w = back_walls[(row + ring) & 63];
        for (i = 0; i < 8; i++) *p++ = shade[*w++];
    }
}

/* --------------------------------------------------------------- the core */

#define CORE_HP 80
#define CORE_Z 1500
static s16 core_hp, core_flash;
static u16 core_dead;
static const s16 core_points[12][3] = {
    {-273, 442, 0}, {273, 442, 0}, {-273, -442, 0}, {273, -442, 0}, {0, -273, 442}, {0, 273, 442},
    {0, -273, -442}, {0, 273, -442}, {442, 0, -273}, {442, 0, 273}, {-442, 0, -273}, {-442, 0, 273},
};
static const u8 core_faces[20][3] = {
    {0, 11, 5}, {0, 5, 1}, {0, 1, 7}, {0, 7, 10}, {0, 10, 11}, {1, 5, 9}, {5, 11, 4}, {11, 10, 2}, {10, 7, 6}, {7, 1, 8},
    {3, 9, 4}, {3, 4, 2}, {3, 2, 6}, {3, 6, 8}, {3, 8, 9}, {4, 9, 5}, {2, 4, 11}, {6, 2, 10}, {8, 6, 7}, {9, 8, 1},
};
static struct point core_table[12];
static struct coordinate core_coordinates[36];
static struct view core_view = {core_table, core_coordinates};
static u16 core_polygons[20 * 7], core_list[21];

void core_enter(void) {
    static u8 ready;
    const u8 *s = back_fractal;
    u16 x, y, i;
    if (!ready) {
        view_points(&core_view, core_points, 12);
        core_list[0] = 20;
        for (i = 0; i < 20; i++) {
            u16 *p = core_polygons + i * 7;
            core_list[i + 1] = i * 14;
            p[0] = 2;
            p[1] = 200;
            p[3] = 2;
            /* The other way round: clockwise on the screen. */
            p[4] = P(core_faces[i][0]);
            p[5] = P(core_faces[i][2]);
            p[6] = P(core_faces[i][1]);
        }
        ready = 1;
    }
    screen_picture();
    clear_front();
    for (y = 0; y < FRACTAL_SIZE / 2; y++) {
        volatile u16 *a = GVRAM1 + (u32)(64 + y) * 512 + 64, *b = GVRAM1 + (u32)(447 - y) * 512 + 448;
        for (x = 0; x < FRACTAL_SIZE; x++) {
            u16 v = *s++;
            *a++ = v;
            *--b = v;
        }
    }
    core_hp = CORE_HP;
    core_flash = 0;
    core_dead = 0;
    GR_PAL[0] = 0;
    fighter_palette();
    core_blank(0);
    core_blank(1);
    VC_R2 = 0x004F;
    game_bar(CORE_HP, CORE_HP);
}

u8 core_frame(u16 t) {
    s16 *d, hx, hy, size, x, y, z;
    u16 i, a = t * 210, b = t * 330;
    s16 sa = sin14(a), ca = cos14(a), sb = sin14(b), cb = cos14(b);
    u8 which;
    game_hud();
    picture_x = 128 - player.x / 5 + (sine[(t >> 1) & 255] >> 2);
    picture_y = 128 - player.y / 5 + (sine[((t >> 1) + 64) & 255] >> 2);
    x = sine[(t * 2) & 255] >> 1;
    y = (sine[(t * 3) & 255] >> 2) - 10;
    z = CORE_Z;
    if (!core_dead) {
        i = game_shots_at(x, y, z - 200, 190, 150, &hx, &hy);
        if (i) {
            s16 k = view_reciprocal[(z - 400) >> 1];
            core_hp -= i;
            core_flash = 3;
            game_burst(128 + (s16)(muls16(hx, k) >> 15), 128 + (s16)(muls16(hy, k) >> 15), 1);
            sound_effect(SE_HIT);
            game_score(50);
            game_bar(core_hp > 0 ? core_hp : 0, CORE_HP);
            if (core_hp <= 0) {
                core_dead = t | 1;
                game_score(20000);
                sound_effect(SE_BIG);
            }
        }
        /* It throws rings of fire, and aims now and then. */
        if (drum_kick == 11 || drum_kick == 10) {
            static u8 turn;
            turn += 19;
            game_bullet(x, y, z - 300, sine[turn] >> 1, sine[(turn + 64) & 255] >> 2, 13);
            game_bullet(x, y, z - 300, -(sine[turn] >> 1), -(sine[(turn + 64) & 255] >> 2), 13);
        }
        if (drum_snare == 11) game_bullet(x, y, z - 300, 0, 0, 0);
    } else {
        z += (t - core_dead) * 4;
        if (!(t & 3)) game_burst(128 + (sine[(t * 41) & 255] >> 2), 118 + (sine[(t * 73) & 255] >> 2), 0);
        if (!(t & 15)) sound_effect(SE_BIG);
    }
    frame_begin();
    which = screen_hidden();
    wipe(which);
    d = display[which];
    /* Turning about two axes; it beats with the drum. */
    size = 11000 + drum_kick * 300;
    ca = (s16)(muls16(ca, size) >> 14);
    sa = (s16)(muls16(sa, size) >> 14);
    view_matrix[0][0] = ca;
    view_matrix[0][1] = (s16)(muls16(sa, sb) >> 14);
    view_matrix[0][2] = -(s16)(muls16(sa, cb) >> 14);
    view_matrix[1][0] = 0;
    view_matrix[1][1] = (s16)(muls16(cb, size) >> 14);
    view_matrix[1][2] = (s16)(muls16(sb, size) >> 14);
    view_matrix[2][0] = sa;
    view_matrix[2][1] = -(s16)(muls16(ca, sb) >> 14);
    view_matrix[2][2] = (s16)(muls16(ca, cb) >> 14);
    view_offset[0] = x * 4;
    view_offset[1] = y * 4;
    view_offset[2] = z * 4;
    /* Light: from the left above, behind us; and the fire inside. */
    for (i = 0; i < 20; i++) {
        const s16 *p = core_points[core_faces[i][0]], *q = core_points[core_faces[i][1]], *r = core_points[core_faces[i][2]];
        s16 n[3], l;
        u16 k;
        for (k = 0; k < 3; k++) n[k] = (p[k] + q[k] + r[k]) >> 2;
        l = (s16)((muls16(n[0], view_matrix[0][0] + view_matrix[0][1] + view_matrix[0][2]) +
                   muls16(n[1], view_matrix[1][0] + view_matrix[1][1] + view_matrix[1][2]) +
                   muls16(n[2], view_matrix[2][0] + view_matrix[2][1] + view_matrix[2][2])) >> 16);
        l = 11 - (l >> 3) + (core_flash ? 7 : 0);
        if (l < 0) l = 0;
        if (l > 31) l = 31;
        core_polygons[i * 7 + 2] = 200 + l;
    }
    view_stamp++;
    if (!core_dead || t - core_dead < 100) d = collect(&core_view, core_polygons, core_list, d);
    fighter_draw(d, 1);
    polygons_draw(display[which]);
    return core_dead && t - core_dead > 120;
}

void core_blank(u16 t) {
    u16 i;
    static u16 flow;
    if (t & 1) {
        /* The crystal: from the dark through violet to white. */
        volatile u16 *p = GR_PAL + 200;
        if (core_flash) core_flash--;
        for (i = 0; i < 32; i++) {
            u16 g = i < 14 ? 0 : (i - 14) * 2 - (i > 30 ? 1 : 0), r = i < 24 ? 2 + i : 31, b = 4 + i > 31 ? 31 : 4 + i;
            if (g > 31) g = 31;
            *p++ = g << 11 | r << 6 | b << 1;
        }
        return;
    }
    flow += 1 + (drum_kick >> 2);
    if (flow >= FRACTAL_COLOURS) flow -= FRACTAL_COLOURS;
    {
        const u16 *s = back_flow + flow;
        volatile u16 *p = GR_PAL + 1;
        for (i = 0; i < FRACTAL_COLOURS; i++) *p++ = *s++;
    }
}

/* DEEPER - scene 4: the liquid metal.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "metal_data.h"
#include "art.h"

struct wobble { s16 m[9], radius, distance, x, y; };
extern s16 wave_table[3][32][4];
void wobble(const s16 (*points)[6], u32 pairs, s16 (*out)[4], const struct wobble *how);
void mesh_draw(const s16 *faces, const s16 (*points)[4]);

static s16 out[METAL_POINTS][4];
static struct wobble how;

#define METAL_HP 150
static s16 hp;
static u16 dead;

void metal_enter(void) {
    fighter_palette();
    hp = METAL_HP;
    dead = 0;
    game_bar(hp, hp);
}

#define M14(a, b) ((s16)(muls16(a, b) >> 14))

static void turn_matrix(s16 *m, u16 a, u16 b, u16 c) {
    s16 sa = sin14(a), ca = cos14(a), sb = sin14(b), cb = cos14(b), sc = sin14(c), cc = cos14(c);
    s16 ss = M14(sa, sb), cs = M14(ca, sb);
    m[0] = M14(cb, cc);
    m[1] = M14(ss, cc) - M14(ca, sc);
    m[2] = M14(cs, cc) + M14(sa, sc);
    m[3] = M14(cb, sc);
    m[4] = M14(ss, sc) + M14(ca, cc);
    m[5] = M14(cs, sc) - M14(sa, cc);
    m[6] = -sb;
    m[7] = M14(sa, cb);
    m[8] = M14(ca, cb);
}

/* Radius and slopes along each wave. size: * 256 of the radius */
static void waves(u16 t, const s16 *size) {
    u16 k, i;
    static const u8 speed[3] = {3, 5, 4};
    for (k = 0; k < 3; k++) {
        const s16 *w = metal_waves[k];
        s16 *o = wave_table[k][0];
        s16 x = (s16)((muls16(how.m[0], w[0]) + muls16(how.m[1], w[1]) + muls16(how.m[2], w[2])) >> 14);
        s16 y = (s16)((muls16(how.m[3], w[0]) + muls16(how.m[4], w[1]) + muls16(how.m[5], w[2])) >> 14);
        s16 r = (s16)(muls16(how.radius, size[k]) >> 7);
        s16 slope = (s16)(muls16(size[k], w[3]) >> 8);
        u8 a = (u8)(t * speed[k]);
        /* slope * direction, 1.0 = 64 */
        x = (s16)(muls16(x, slope) >> 9);
        y = (s16)(muls16(y, slope) >> 9);
        for (i = 0; i < 32; i++, a += 8) {
            s16 s = sine[a], c = sine[(u8)(a + 64)];
            o[0] = (s16)(muls16(s, r) >> 8);
            o[1] = -(s16)((muls16(c, x) * 4) >> 16);
            o[2] = -(s16)((muls16(c, y) * 4) >> 16);
            o += 4;
        }
    }
}

u8 metal_frame(u16 t) {
    static s16 display[512];
    static u16 last_dent;
    static u8 dent, turn;
    s16 size[3], *d, hx, hy, wx, wy;
    u16 n, a = t * 3;

    /* All of it is as far away as it looks: at 1400. */
    how.x = 128 + (sine[(t * 2) & 255] >> 2);
    how.y = 118 + (sine[(t * 3) & 255] >> 3);
    /* The heart shows as a bright eye that wanders over the surface. */
    wx = (how.x - 128) * 7 + sine[a & 255];
    wy = (how.y - 128) * 7 + (sine[(a * 2 + 64) & 255] >> 1);
    if (!dead) {
        s16 k = view_reciprocal[1400 >> 1];
        n = game_shots_at(wx, wy, 1400, 56, 50, &hx, &hy) * 4;
        if (n) game_burst(128 + (s16)(muls16(hx, k) >> 15), 128 + (s16)(muls16(hy, k) >> 15), 0);
        else {
            n = game_shots_at((how.x - 128) * 7, (how.y - 128) * 7, 1400, 360, 330, &hx, &hy);
            if (n) game_burst(128 + (s16)(muls16(hx, k) >> 15), 128 + (s16)(muls16(hy, k) >> 15), 1);
        }
        if (n) {
            hp -= n;
            dent = 20;
            sound_effect(SE_HIT);
            game_score(n * 30);
            if (hp <= 0) {
                hp = 0;
                dead = t | 1;
                game_score(10000);
                sound_effect(SE_BIG);
            }
            game_bar(hp, METAL_HP);
        }
        if (drum_snare >= 10 && (turn ^= 1)) game_bullet((how.x - 128) * 7, (how.y - 128) * 7, 1500, 0, 0, 0);
        if (drum_kick >= 10 && hp < METAL_HP * 2 / 3) {
            static u8 at;
            at += 41;
            game_bullet((how.x - 128) * 7, (how.y - 128) * 7, 1500, sine[at] >> 1, sine[(at + 64) & 255] >> 2, 14);
            game_bullet((how.x - 128) * 7, (how.y - 128) * 7, 1500, -(sine[at] >> 1), -(sine[(at + 64) & 255] >> 2), 14);
        }
        n = view_reciprocal[1400 >> 1];
        sprite(128 + (s16)(muls16(wx, n) >> 15) - 8, 128 + (s16)(muls16(wy, n) >> 15) - 8,
               ART_ENEMIES + ART_PER_ENEMY + 32 + ((t >> 3) & 1), 0x400);
    } else {
        dent = 60;
        if (!(t & 3)) game_burst(how.x + (sine[(t * 41) & 255] >> 1), how.y + (sine[(t * 73) & 255] >> 1), 0);
        if (!(t & 15)) sound_effect(SE_BIG);
    }
    n = t - last_dent;
    last_dent = t;
    dent = dent > n ? dent - n : 0;

    turn_matrix(how.m, t * 190, t * 260, t * 90);
    how.radius = 610 + drum_kick * 5;
    if (dead) how.radius = 610 - (t - dead) * 4;
    how.distance = 2200;
    size[0] = 26 + (dent >> 1);
    size[1] = 18 + drum_snare + (dent >> 1);
    size[2] = 8 + drum_kick * 2 + dent;
    waves(t, size);
    sky(32 + (sine[(t + 64) & 255] >> 3), SKY_RINGS_Y + 16 + (sine[(t * 2) & 255] >> 3));
    wobble(metal_points, METAL_POINTS / 2, out, &how);
    game_hud();
    d = display;
    fighter_draw(d, 1);
    frame_begin();
    mesh_draw(metal_faces, (const s16(*)[4])out);
    polygons_draw(display);
    return dead && t - dead > 100;
}

void metal_blank(u16 t) {
    const u32 *s;
    volatile u32 *d;
    u16 i;
    if (t < 3) {
        /* Out of the white of the gun. */
        for (i = 0; i < 16; i++) TX_PAL[i] = 0xFFFE;
        return;
    }
    if (t & 1) {
        const u16 *r = metal_rings[drum_kick >> 1] + (14 - ((t >> 1) % 15));
        for (i = 0; i < 15; i++) TX_PAL[i + 1] = r[i];
        TX_PAL[0] = 0;
        return;
    }
    if (t & 2) return;
    s = (const u32 *)(metal_ramps[hp > METAL_HP * 2 / 3 ? 0 : hp > METAL_HP / 3 ? 1 : 2] + ((t >> 1) & 255 & ~1));
    d = (volatile u32 *)GR_PAL;
    for (i = 0; i < 29; i++) {
        *d++ = *s++;
        *d++ = *s++;
        *d++ = *s++;
        *d++ = *s++;
    }
    GR_PAL[0] = 0;
}

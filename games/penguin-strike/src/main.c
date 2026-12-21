/* PENGUIN STRIKE - a one-stage vertical shooter for the X68000.
 * Title -> demo play (autopilot) -> title, or a real game from the title.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * Positions are in 1/16 dots (s16). Angles are 0..255 (0 = right,
 * 64 = down). The game logic is deterministic, so the demo plays the same
 * way every time. */
#include "game.h"

/* ----------------------------------------------------------------- utils */

static u16 rng = 0x2D7B;
u16 rnd(void) {
    rng ^= rng << 7;
    rng ^= rng >> 9;
    rng ^= rng << 8;
    return rng;
}

static s16 sin8(u8 a) { return sintab[a]; }
static s16 cos8(u8 a) { return sintab[(u8)(a + 64)]; }
static s16 iabs(s16 v) { return v < 0 ? -v : v; }

/* Angle of tan = num/den for 0 <= num <= den, 0..32. */
static u8 oct_angle(u16 num, u16 den) {
    u8 lo = 0, hi = 32;
    u32 n = (u32)num << 8;
    while (lo < hi) {
        u8 mid = (lo + hi + 1) >> 1;
        if ((u32)(u16)tantab[mid] * (u16)den <= n) lo = mid;
        else hi = mid - 1;
    }
    return lo;
}

static u8 atan2i(s16 dy, s16 dx) {
    u16 ax = (u16)iabs(dx), ay = (u16)iabs(dy);
    u8 a;
    if (!ax && !ay) return 64;
    if (ax >= ay) a = oct_angle(ay, ax);
    else a = 64 - oct_angle(ax, ay);
    if (dx < 0) a = 128 - a;
    if (dy < 0) a = (u8)(256 - a);
    return a;
}

/* ---------------------------------------------------------------- objects */

#define MAX_SHOTS 24
#define MAX_BULLETS 56
#define MAX_ENEMIES 24
#define MAX_ITEMS 4
#define MAX_EXPL 24

enum { E_NONE, E_DART, E_POD, E_SAUCER, E_GUNSHIP };

typedef struct {
    s16 x, y, vx, vy;
    u8 on;
} Shot;

typedef struct {
    s16 x, y, vx, vy;
    u8 on, pat;
} Bullet;

typedef struct {
    s16 x, y, vx, vy, x0;
    s16 hp;
    u16 t;
    u8 type, pat, flash, drop, a;
} Enemy;

typedef struct {
    s16 x, y;
    u16 t;
    u8 on;
} Item;

typedef struct {
    s16 x, y; /* dots */
    u8 on, t, delay;
} Expl;

static Shot shots[MAX_SHOTS];
static Bullet bullets[MAX_BULLETS];
static Enemy enemies[MAX_ENEMIES];
static Item items[MAX_ITEMS];
static Expl expls[MAX_EXPL];

static struct {
    s16 x, y;
    u8 alive, level, lives;
    u16 invuln, respawn, fire_t;
    s8 bank;
} pl;

static struct {
    s16 x, y; /* centre, 1/16 dots */
    s16 hp;
    u16 t;
    u8 on, flash, dying, a;
} boss;

static u32 score, hiscore = 50000;
static u8 score_dirty;
static u16 stage_t, scroll_t, frame;
static u8 demo, section, deaths;
static u16 stage_state; /* 0 play, 1 warning, 2 boss, 3 clear, 4 game over */
static u16 state_t;

#define BOSS_HP 360

/* -------------------------------------------------------------- spawning */

static Enemy *new_enemy(u8 type, s16 x, s16 y) {
    u16 i;
    for (i = 0; i < MAX_ENEMIES; i++) {
        Enemy *e = &enemies[i];
        if (e->type == E_NONE) {
            e->type = type;
            e->x = e->x0 = x;
            e->y = y;
            e->vx = e->vy = 0;
            e->t = 0;
            e->pat = 0;
            e->flash = 0;
            e->drop = 0;
            e->a = 0;
            e->hp = type == E_DART ? 1 : type == E_POD ? 4 : type == E_SAUCER ? 2 : 40;
            return e;
        }
    }
    return 0;
}

static void fire(s16 x, s16 y, u8 ang, s16 spd, u8 pat) {
    u16 i;
    for (i = 0; i < MAX_BULLETS; i++) {
        Bullet *b = &bullets[i];
        if (!b->on) {
            b->on = 1;
            b->x = x;
            b->y = y;
            b->vx = (s16)((cos8(ang) * spd) >> 7);
            b->vy = (s16)((sin8(ang) * spd) >> 7);
            b->pat = pat;
            return;
        }
    }
}

static u8 aim_at_player(s16 x, s16 y) { return atan2i((s16)((pl.y - y) >> 4), (s16)((pl.x - x) >> 4)); }

static void explode(s16 xd, s16 yd, u8 delay) {
    u16 i;
    for (i = 0; i < MAX_EXPL; i++) {
        Expl *e = &expls[i];
        if (!e->on) {
            e->on = 1;
            e->x = xd;
            e->y = yd;
            e->t = 0;
            e->delay = delay;
            return;
        }
    }
}

static void drop_item(s16 x, s16 y) {
    u16 i;
    for (i = 0; i < MAX_ITEMS; i++) {
        if (!items[i].on) {
            items[i].on = 1;
            items[i].x = x;
            items[i].y = y;
            items[i].t = 0;
            return;
        }
    }
}

static void add_score(u32 v) {
    score += v;
    if (score > hiscore && !demo) hiscore = score;
    score_dirty = 1;
}

/* Stage script: waves of `count` enemies, `gap` frames apart. */
typedef struct {
    u16 t;
    u8 type, pat, count, gap;
    s16 x; /* dots */
    s8 dx; /* x step between members */
    u8 drop; /* member index that carries an item (+1), 0 = none */
} Wave;

static const Wave waves[] = {
    {150, E_DART, 0, 5, 14, 64, 0, 0},
    {330, E_DART, 0, 5, 14, 192, 0, 0},
    {520, E_POD, 0, 1, 1, 128, 0, 1},
    {600, E_SAUCER, 0, 6, 12, 40, 0, 0},
    {760, E_SAUCER, 1, 6, 12, 40, 0, 0},
    {920, E_DART, 1, 4, 18, 40, 0, 0},
    {929, E_DART, 1, 4, 18, 216, 0, 0},
    {1100, E_GUNSHIP, 0, 1, 1, 128, 0, 0},
    {1150, E_POD, 0, 2, 1, 56, 144, 2},
    {1350, E_DART, 0, 6, 12, 128, 0, 0},
    {1500, E_SAUCER, 0, 8, 10, 30, 0, 0},
    {1650, E_SAUCER, 1, 8, 10, 30, 0, 0},
    {1800, E_GUNSHIP, 0, 1, 1, 80, 0, 0},
    {1860, E_GUNSHIP, 0, 1, 1, 176, 0, 0},
    {2000, E_POD, 0, 3, 1, 40, 88, 2},
    {2150, E_DART, 1, 5, 14, 48, 0, 0},
    {2200, E_DART, 1, 5, 14, 208, 0, 0},
    {2350, E_SAUCER, 0, 6, 12, 60, 0, 0},
    {2350, E_SAUCER, 1, 6, 12, 60, 0, 0},
    {2550, E_GUNSHIP, 0, 1, 1, 128, 0, 0},
    {2600, E_DART, 0, 4, 16, 40, 0, 0},
    {2600, E_DART, 0, 4, 16, 216, 0, 0},
    {2750, E_DART, 1, 8, 10, 24, 26, 0},
    {2900, E_POD, 0, 2, 1, 80, 96, 1},
    {2950, E_SAUCER, 0, 6, 12, 50, 0, 0},
    {3050, E_GUNSHIP, 0, 1, 1, 72, 0, 0},
    {3050, E_GUNSHIP, 0, 1, 1, 184, 0, 0},
    {3300, E_DART, 1, 8, 12, 40, 0, 0},
    {3306, E_DART, 1, 8, 12, 216, 0, 0},
    {3480, E_SAUCER, 0, 7, 11, 40, 0, 0},
    {3540, E_SAUCER, 1, 7, 11, 40, 0, 0},
};
#define NWAVES (sizeof(waves) / sizeof(waves[0]))
static u16 wave_next;
static struct {
    u8 on, left, idx;
    u16 next_t;
    const Wave *w;
} active_waves[6];

static void spawn_member(const Wave *w, u8 idx) {
    s16 x = w->x + (s16)w->dx * idx;
    Enemy *e;
    if (w->type == E_SAUCER) {
        e = new_enemy(E_SAUCER, w->pat ? (272 << 4) : (-16 * 16), (s16)(w->x << 4));
        if (e) {
            e->pat = w->pat;
            e->a = w->pat ? 128 : 0;
        }
    } else {
        e = new_enemy(w->type, (s16)(x << 4), w->type == E_GUNSHIP ? (-24 * 16) : (-12 * 16));
        if (e) e->pat = w->pat;
    }
    if (e && w->drop && w->drop - 1 == idx) e->drop = 1;
    if (e && w->type == E_GUNSHIP) e->drop = 1;
    if (e && w->type == E_DART && w->pat == 1) e->a = (u8)(x < 128 ? 0 : 1);
}

static void waves_step(void) {
    u16 i;
    while (wave_next < NWAVES && waves[wave_next].t <= stage_t) {
        for (i = 0; i < 6; i++) {
            if (!active_waves[i].on) {
                active_waves[i].on = 1;
                active_waves[i].w = &waves[wave_next];
                active_waves[i].left = waves[wave_next].count;
                active_waves[i].idx = 0;
                active_waves[i].next_t = stage_t;
                break;
            }
        }
        wave_next++;
    }
    for (i = 0; i < 6; i++) {
        if (!active_waves[i].on || active_waves[i].next_t > stage_t) continue;
        spawn_member(active_waves[i].w, active_waves[i].idx++);
        active_waves[i].next_t = stage_t + active_waves[i].w->gap;
        if (--active_waves[i].left == 0) active_waves[i].on = 0;
    }
}

/* ---------------------------------------------------------------- enemies */

static NOINLINE void enemy_move(Enemy *e) {
    u16 t = e->t++;
    switch (e->type) {
    case E_DART:
        e->y += 26;
        if (e->pat == 0) {
            e->x = e->x0 + (s16)((sin8((u8)(t * 3)) * 24) >> 3);
        } else if (e->y > (90 << 4)) { /* swoop to the side */
            e->vx += e->a ? -3 : 3;
            e->x += e->vx;
        }
        if (t == 46 && (e->x0 & 16) == 0 && e->y > 0) fire(e->x, e->y + 64, aim_at_player(e->x, e->y), 38, 0);
        break;
    case E_POD:
        e->y += 12;
        e->x = e->x0 + (s16)((sin8((u8)(t * 2)) * 12) >> 3);
        break;
    case E_SAUCER:
        if (t >= 16 && t < 80) e->a += e->pat ? -2 : 2;
        e->x += (s16)((cos8(e->a) * 32) >> 7);
        e->y += (s16)((sin8(e->a) * 32) >> 7);
        if (t == 48) fire(e->x, e->y, aim_at_player(e->x, e->y), 34, 0);
        break;
    case E_GUNSHIP:
        if (t < 90) {
            e->y += 16;
        } else if (t < 560) {
            e->x = e->x0 + (s16)((sin8((u8)((t - 90) >> 1)) * 40) >> 3);
            if ((t % 50) == 0) {
                u8 a = aim_at_player(e->x, e->y);
                fire(e->x, e->y + 160, a - 16, 32, 1);
                fire(e->x, e->y + 160, a, 32, 1);
                fire(e->x, e->y + 160, a + 16, 32, 1);
            } else if ((t % 50) == 25) {
                fire(e->x - 144, e->y + 160, aim_at_player(e->x - 144, e->y), 40, 0);
                fire(e->x + 144, e->y + 160, aim_at_player(e->x + 144, e->y), 40, 0);
            }
        } else {
            e->y += 40;
        }
        break;
    }
    if (e->y > (288 << 4) || e->y < (-64 * 16) || e->x < (-48 * 16) || e->x > (304 << 4)) {
        if (e->t > 20) e->type = E_NONE;
    }
}

static u16 enemy_score(u8 type) { return type == E_DART ? 100 : type == E_POD ? 300 : type == E_SAUCER ? 200 : 2000; }

static void enemy_kill(Enemy *e) {
    s16 xd = e->x >> 4, yd = e->y >> 4;
    add_score(enemy_score(e->type));
    if (e->type == E_GUNSHIP) {
        explode(xd, yd, 0);
        explode(xd - 10, yd - 8, 4);
        explode(xd + 10, yd + 6, 8);
        explode(xd + 4, yd - 12, 12);
        se_play(SE_BIGEXPL);
    } else {
        explode(xd, yd, 0);
        se_play(SE_EXPL);
    }
    if (e->drop) drop_item(e->x, e->y);
    e->type = E_NONE;
}

/* ------------------------------------------------------------------- boss */

static void boss_start(void) {
    boss.on = 1;
    boss.x = 128 << 4;
    boss.y = -40 * 16;
    boss.hp = BOSS_HP;
    boss.t = 0;
    boss.flash = 0;
    boss.dying = 0;
    boss.a = 0;
}

static NOINLINE void boss_step(void) {
    u16 t = boss.t++;
    s16 cx = boss.x, cy = boss.y + (6 << 4); /* core */
    if (boss.dying) {
        if ((t & 7) == 0 && boss.dying < 120) {
            explode((boss.x >> 4) - 24 + (rnd() & 47), (boss.y >> 4) - 18 + (rnd() & 31), 0);
            se_play(SE_EXPL);
        }
        if (++boss.dying == 120) {
            u16 i;
            TX_PAL[0] = 0xFFFE; /* white flash, restored in run_stage */
            for (i = 0; i < 8; i++) explode((boss.x >> 4) - 20 + (rnd() & 39), (boss.y >> 4) - 16 + (rnd() & 31), i * 3);
            se_play(SE_BIGEXPL);
            boss.on = 0;
        }
        return;
    }
    if (t < 140) { /* enter */
        boss.y += t < 100 ? 16 : 8;
        return;
    }
    boss.x = (128 << 4) + (s16)(sin8((u8)(t - 140)) * 5);
    boss.y = (60 << 4) + (s16)(sin8((u8)((t - 140) >> 1)) >> 1);
    if (boss.hp > BOSS_HP * 2 / 3) {
        if ((t % 48) == 0) {
            u8 a = aim_at_player(cx, cy);
            s16 k;
            for (k = -2; k <= 2; k++) fire(cx, cy, a + k * 12, 34, 0);
        }
        if ((t % 48) == 24) {
            s16 tx = boss.x + ((t / 48) & 1 ? (24 << 4) : (-24 * 16));
            fire(tx, boss.y, aim_at_player(tx, boss.y), 44, 1);
        }
    } else if (boss.hp > BOSS_HP / 3) {
        if ((t % 7) == 0) {
            boss.a += 9;
            fire(cx, cy, boss.a, 26, 2);
            fire(cx, cy, boss.a + 85, 26, 2);
            fire(cx, cy, boss.a + 170, 26, 2);
        }
        if ((t % 64) == 32) fire(cx, cy, aim_at_player(cx, cy), 40, 1);
    } else {
        if ((t % 44) == 0) {
            u8 k;
            u8 base = (u8)(t >> 2);
            for (k = 0; k < 16; k++) fire(cx, cy, base + k * 16, 24, 2);
        }
        if ((t % 22) == 11) {
            s16 tx = boss.x + ((t / 22) & 1 ? (24 << 4) : (-24 * 16));
            u8 a = aim_at_player(tx, boss.y);
            fire(tx, boss.y, a - 10, 38, 0);
            fire(tx, boss.y, a + 10, 38, 0);
        }
    }
}

/* ----------------------------------------------------------------- player */

enum { IN_UP = 1, IN_DOWN = 2, IN_LEFT = 4, IN_RIGHT = 8, IN_START = 16 };

/* Keys come from two places: the key matrix (_BITSNS; held keys on a real
 * keyboard) and the key buffer (_B_KEYINP; never misses a short tap, such
 * as the press/release pairs a serial terminal produces). A tapped arrow
 * key moves the ship for a few frames. */
static u8 tap[4], tap_start;
static u16 last_key;

static void poll_key_buffer(void) {
    u16 guard = 0;
    while (iocs0(IOCS_B_KEYSNS) && guard++ < 16) {
        u16 k = (u16)iocs0(IOCS_B_KEYINP);
        last_key = k;
        switch (k >> 8) {
        case 0x3C: tap[0] = 8; break; /* up */
        case 0x3E: tap[1] = 8; break; /* down */
        case 0x3B: tap[2] = 8; break; /* left */
        case 0x3D: tap[3] = 8; break; /* right */
        case 0x35: case 0x2A: case 0x2B: case 0x1D: tap_start = 1; break; /* space, Z, X, return */
        }
    }
}

static u16 read_input(void) {
    u16 b = 0, i;
    u8 g5 = (u8)key_group(5), g6 = (u8)key_group(6), g7 = (u8)key_group(7);
    u8 joy = (u8)~PPI_A;
    poll_key_buffer();
    if ((g7 & 0x10) || (joy & 1) || tap[0]) b |= IN_UP;
    if ((g7 & 0x40) || (joy & 2) || tap[1]) b |= IN_DOWN;
    if ((g7 & 0x08) || (joy & 4) || tap[2]) b |= IN_LEFT;
    if ((g7 & 0x20) || (joy & 8) || tap[3]) b |= IN_RIGHT;
    if ((g6 & 0x20) || (g5 & 0x0C) || (joy & 0x60)) b |= IN_START;
    for (i = 0; i < 4; i++)
        if (tap[i]) tap[i]--;
    return b;
}

/* Start: a new press in the matrix, or a tap from the key buffer. */
static u8 start_edge(u16 in, u16 *prev) {
    u8 hit = ((in & IN_START) && !(*prev & IN_START)) || tap_start;
    tap_start = 0;
    *prev = in;
    return hit;
}

/* Demo autopilot: try 9 moves, score each by the predicted distance to
 * bullets and enemies 6, 12 and 18 frames ahead, plus the distance to a
 * target column and row. Decides every other frame. */
#define AP_N 16
static NOINLINE u16 autopilot(void) {
    static const s8 mv[9][2] = {{0, 0}, {-1, 0}, {1, 0}, {0, -1}, {0, 1}, {-1, -1}, {1, -1}, {-1, 1}, {1, 1}};
    static u16 last;
    s16 px = pl.x >> 4, py = pl.y >> 4;
    s16 tx = 128, ty = 204;
    u16 best = 0xFFFF, best_m = 0, m, i, k;
    s16 fx[3][AP_N], fy[3][AP_N];
    u16 nn = 0;
    if (stage_t & 1) return last;
    /* Target: the lowest enemy on screen, the boss, or an item. */
    {
        s16 low = -100;
        for (i = 0; i < MAX_ENEMIES; i++) {
            Enemy *e = &enemies[i];
            s16 ey;
            if (e->type == E_NONE) continue;
            ey = e->y >> 4;
            if (ey > low && ey > 0 && ey < 180) {
                low = ey;
                tx = e->x >> 4;
            }
        }
        if (boss.on && !boss.dying) tx = boss.x >> 4;
        for (i = 0; i < MAX_ITEMS; i++) {
            if (items[i].on && (items[i].y >> 4) > 60) {
                tx = items[i].x >> 4;
                ty = (items[i].y >> 4) + 10;
                if (ty < 150) ty = 150;
            }
        }
    }
    /* Threats near the player, with their positions 6/12/18 frames ahead. */
    for (i = 0; i < MAX_BULLETS && nn < AP_N; i++) {
        Bullet *b = &bullets[i];
        s16 bx, by;
        if (!b->on) continue;
        bx = b->x >> 4;
        by = b->y >> 4;
        if (iabs(bx - px) < 56 && by > py - 88 && by < py + 20) {
            s16 vx6 = (s16)(muls16(b->vx, 6) >> 4), vy6 = (s16)(muls16(b->vy, 6) >> 4);
            fx[0][nn] = bx + vx6;
            fy[0][nn] = by + vy6;
            fx[1][nn] = bx + 2 * vx6;
            fy[1][nn] = by + 2 * vy6;
            fx[2][nn] = bx + 3 * vx6;
            fy[2][nn] = by + 3 * vy6;
            nn++;
        }
    }
    for (i = 0; i < MAX_ENEMIES && nn < AP_N; i++) {
        Enemy *e = &enemies[i];
        s16 ex, ey;
        if (e->type == E_NONE) continue;
        ex = e->x >> 4;
        ey = e->y >> 4;
        if (iabs(ex - px) < 44 && ey > py - 60 && ey < py + 20) {
            fx[0][nn] = fx[1][nn] = fx[2][nn] = ex;
            fy[0][nn] = ey + 10;
            fy[1][nn] = ey + 20;
            fy[2][nn] = ey + 30;
            nn++;
        }
    }
    for (m = 0; m < 9; m++) {
        u16 cost = 0;
        s16 dx = mv[m][0], dy = mv[m][1];
        for (k = 0; k < 3; k++) {
            s16 step = (s16)(12 * (k + 1));
            s16 qx = px + dx * step, qy = py + dy * step;
            const s16 *ax = fx[k], *ay = fy[k];
            if (qx < 8) qx = 8;
            if (qx > 248) qx = 248;
            if (qy < 24) qy = 24;
            if (qy > 244) qy = 244;
            for (i = 0; i < nn; i++) {
                s16 d = iabs(ax[i] - qx) + iabs(ay[i] - qy);
                if (d < 22) cost += (u16)muls16(22 - d, 22 - d) >> k;
            }
        }
        cost += (u16)iabs(px + dx * 12 - tx) >> 1;
        cost += (u16)iabs(py + dy * 12 - ty) >> 2;
        if (cost < best) {
            best = cost;
            best_m = m;
        }
    }
    last = (mv[best_m][0] < 0 ? IN_LEFT : mv[best_m][0] > 0 ? IN_RIGHT : 0) |
           (mv[best_m][1] < 0 ? IN_UP : mv[best_m][1] > 0 ? IN_DOWN : 0);
    return last;
}

static void player_shoot(void) {
    static const s8 lv1[][3] = {{-4, 0, 0}, {4, 0, 0}};
    static const s8 lv2[][3] = {{-4, 0, 0}, {4, 0, 0}, {-6, -24, 0}, {6, 24, 0}};
    static const s8 lv3[][3] = {{-7, 0, 0}, {0, 0, 0}, {7, 0, 0}, {-6, -24, 0}, {6, 24, 0}};
    const s8 (*tab)[3] = pl.level == 1 ? lv1 : pl.level == 2 ? lv2 : lv3;
    u16 n = pl.level == 1 ? 2 : pl.level == 2 ? 4 : 5, k, i = 0;
    for (k = 0; k < n; k++) {
        for (; i < MAX_SHOTS; i++) {
            if (!shots[i].on) {
                shots[i].on = 1;
                shots[i].x = pl.x + (tab[k][0] << 4);
                shots[i].y = pl.y - (8 << 4);
                shots[i].vx = tab[k][1];
                shots[i].vy = -160;
                break;
            }
        }
    }
    se_play(SE_SHOT);
}

static void player_die(void) {
    s16 xd = pl.x >> 4, yd = pl.y >> 4;
    explode(xd, yd, 0);
    explode(xd - 6, yd - 4, 6);
    explode(xd + 6, yd + 4, 10);
    se_play(SE_DEATH);
    pl.alive = 0;
    pl.respawn = 100;
    if (pl.level > 1) pl.level--;
    deaths++;
    if (!demo || pl.lives > 1) pl.lives--;
}

static void player_step(u16 in) {
    s16 sp = 32;
    if (!pl.alive) {
        if (pl.respawn && --pl.respawn == 0) {
            if (pl.lives == 0) return;
            pl.alive = 1;
            pl.x = 128 << 4;
            pl.y = 230 << 4;
            pl.invuln = 150;
        }
        return;
    }
    if ((in & (IN_LEFT | IN_RIGHT)) && (in & (IN_UP | IN_DOWN))) sp = 23;
    if (in & IN_LEFT) pl.x -= sp;
    if (in & IN_RIGHT) pl.x += sp;
    if (in & IN_UP) pl.y -= sp;
    if (in & IN_DOWN) pl.y += sp;
    if (pl.x < (8 << 4)) pl.x = 8 << 4;
    if (pl.x > (248 << 4)) pl.x = 248 << 4;
    if (pl.y < (24 << 4)) pl.y = 24 << 4;
    if (pl.y > (244 << 4)) pl.y = 244 << 4;
    if (pl.invuln) pl.invuln--;
    if (++pl.fire_t >= 5) { /* automatic fire */
        pl.fire_t = 0;
        player_shoot();
    }
}

/* ------------------------------------------------------------- collisions */

typedef struct {
    s16 x, y;
    u16 r, r2;
    Enemy *e;
} Box;

static NOINLINE void collide(void) {
    u16 i, j, n = 0;
    s16 px = pl.x, py = pl.y;
    static Box box[MAX_ENEMIES];
    u8 boss_hit = boss.on && !boss.dying && boss.t > 120;
    for (j = 0; j < MAX_ENEMIES; j++) {
        Enemy *e = &enemies[j];
        Box *b;
        if (e->type == E_NONE || e->y < 0) continue;
        b = &box[n++];
        b->x = e->x;
        b->y = e->y;
        b->r = e->type == E_GUNSHIP ? (15 << 4) : (8 << 4);
        b->r2 = b->r << 1;
        b->e = e;
    }
    for (i = 0; i < MAX_SHOTS; i++) {
        Shot *s = &shots[i];
        s16 sx, sy;
        const Box *b;
        if (!s->on) continue;
        sx = s->x;
        sy = s->y;
        for (b = box, j = n; j; j--, b++) {
            Enemy *e;
            if ((u16)(sy - b->y + b->r) >= b->r2) continue;
            if ((u16)(sx - b->x + b->r) >= b->r2) continue;
            e = b->e;
            if (e->type == E_NONE) continue; /* killed by an earlier shot */
            s->on = 0;
            if (e->hp & 1) e->flash = 2;
            if (--e->hp <= 0) enemy_kill(e);
            else se_play(SE_HIT);
            break;
        }
        if (s->on && boss_hit) {
            if (iabs(sx - boss.x) < (26 << 4) && sy < boss.y + (22 << 4) && sy > boss.y - (20 << 4)) {
                s->on = 0;
                if ((boss.hp & 7) == 0) boss.flash = 2;
                if (--boss.hp <= 0) {
                    boss.dying = 1;
                    boss.t = 0;
                    boss_hit = 0;
                    add_score(50000);
                    for (j = 0; j < MAX_BULLETS; j++) bullets[j].on = 0;
                } else if ((boss.hp & 3) == 0) {
                    se_play(SE_HIT);
                }
            }
        }
    }
    if (!pl.alive) return;
    for (i = 0; i < MAX_ITEMS; i++) {
        Item *it = &items[i];
        if (it->on && iabs(it->x - px) < (12 << 4) && iabs(it->y - py) < (12 << 4)) {
            it->on = 0;
            if (pl.level < 3) pl.level++;
            else add_score(1000);
            se_play(SE_ITEM);
        }
    }
    if (pl.invuln) return;
    for (i = 0; i < MAX_BULLETS; i++) {
        Bullet *b = &bullets[i];
        s16 r;
        if (!b->on) continue;
        r = b->pat == 1 ? (5 << 4) : b->pat == 2 ? (4 << 4) : (3 << 4);
        if (iabs(b->x - px) < r && iabs(b->y - py) < r) {
            b->on = 0;
            player_die();
            return;
        }
    }
    for (i = 0; i < MAX_ENEMIES; i++) {
        Enemy *e = &enemies[i];
        s16 r;
        if (e->type == E_NONE) continue;
        r = e->type == E_GUNSHIP ? (16 << 4) : (9 << 4);
        if (iabs(e->x - px) < r && iabs(e->y - py) < r) {
            player_die();
            return;
        }
    }
}

/* ---------------------------------------------------------------- drawing */

#define ATTR(pal, pat) ((u16)(((pal) << 8) | (pat)))

static NOINLINE void draw_objects(void) {
    u16 i;
    spr_begin();
    for (i = 0; i < MAX_BULLETS; i++) {
        Bullet *b = &bullets[i];
        if (b->on) {
            u8 p = b->pat == 1 ? PAT_BULLET_L : b->pat == 2 ? PAT_BULLET_C : PAT_BULLET_S;
            spr_add((b->x >> 4) - 8, (b->y >> 4) - 8, ATTR(3, p));
        }
    }
    if (pl.alive && !(pl.invuln & 4)) {
        spr_add((pl.x >> 4) - 8, (pl.y >> 4) - 8, ATTR(1, (frame & 2) ? PAT_PLAYER0 : PAT_PLAYER1));
    }
    if (boss.on) {
        s16 bx = (boss.x >> 4) - 32, by = (boss.y >> 4) - 24;
        u16 pal = boss.flash ? 5 : 4;
        u16 r, c;
        if (boss.dying && (frame & 2)) pal = 5;
        for (r = 0; r < 3; r++)
            for (c = 0; c < 4; c++) spr_add(bx + c * 16, by + r * 16, ATTR(pal, PAT_BOSS0 + r * 4 + c));
    }
    for (i = 0; i < MAX_ENEMIES; i++) {
        Enemy *e = &enemies[i];
        s16 x, y;
        u16 pal;
        if (e->type == E_NONE) continue;
        x = (e->x >> 4) - 8;
        y = (e->y >> 4) - 8;
        pal = e->flash ? 5 : 2;
        switch (e->type) {
        case E_DART: spr_add(x, y, ATTR(pal, (frame & 4) ? PAT_DART0 : PAT_DART1)); break;
        case E_POD: spr_add(x, y, ATTR(pal, (frame & 8) ? PAT_POD0 : PAT_POD1)); break;
        case E_SAUCER: spr_add(x, y, ATTR(pal, (frame & 4) ? PAT_SAUCER0 : PAT_SAUCER1)); break;
        case E_GUNSHIP:
            spr_add(x - 8, y - 8, ATTR(pal, PAT_GUNSHIP0));
            spr_add(x + 8, y - 8, ATTR(pal, PAT_GUNSHIP1));
            spr_add(x - 8, y + 8, ATTR(pal, PAT_GUNSHIP2));
            spr_add(x + 8, y + 8, ATTR(pal, PAT_GUNSHIP3));
            break;
        }
        if (e->flash) e->flash--;
    }
    for (i = 0; i < MAX_ITEMS; i++)
        if (items[i].on)
            spr_add((items[i].x >> 4) - 8, (items[i].y >> 4) - 8,
                    ATTR(1, (frame & 8) ? PAT_ITEMP0 : PAT_ITEMP1));
    for (i = 0; i < MAX_SHOTS; i++)
        if (shots[i].on) spr_add((shots[i].x >> 4) - 8, (shots[i].y >> 4) - 8, ATTR(1, PAT_PSHOT));
    for (i = 0; i < MAX_EXPL; i++) {
        Expl *x = &expls[i];
        if (x->on && !x->delay) spr_add(x->x - 8, x->y - 8, ATTR(3, PAT_EXPL0 + (x->t >> 2)));
    }
    if (boss.flash) boss.flash--;
}

static NOINLINE void move_objects(void) {
    u16 i;
    for (i = 0; i < MAX_SHOTS; i++) {
        Shot *s = &shots[i];
        if (!s->on) continue;
        s->x += s->vx;
        s->y += s->vy;
        if (s->y < (-16 * 16) || s->x < (-16 * 16) || s->x > (272 << 4)) s->on = 0;
    }
    for (i = 0; i < MAX_BULLETS; i++) {
        Bullet *b = &bullets[i];
        if (!b->on) continue;
        b->x += b->vx;
        b->y += b->vy;
        if (b->x < (-8 * 16) || b->x > (264 << 4) || b->y < (-8 * 16) || b->y > (264 << 4)) b->on = 0;
    }
    for (i = 0; i < MAX_ENEMIES; i++)
        if (enemies[i].type != E_NONE) enemy_move(&enemies[i]);
    for (i = 0; i < MAX_ITEMS; i++) {
        Item *it = &items[i];
        if (!it->on) continue;
        it->t++;
        it->y += 14;
        it->x += (s16)(sin8((u8)(it->t * 3)) >> 3);
        if (it->y > (272 << 4)) it->on = 0;
    }
    for (i = 0; i < MAX_EXPL; i++) {
        Expl *x = &expls[i];
        if (!x->on) continue;
        if (x->delay) {
            x->delay--;
            continue;
        }
        x->y += 1;
        if (++x->t >= 28) x->on = 0;
    }
}

/* -------------------------------------------------------------------- HUD */

static void draw_score(void) {
    static const u32 pow10[8] = {10000000, 1000000, 100000, 10000, 1000, 100, 10, 1};
    u8 d[8], h[8];
    u16 i;
    u32 s = score, hs = hiscore;
    for (i = 0; i < 8; i++) {
        d[i] = 0;
        while (s >= pow10[i]) {
            s -= pow10[i];
            d[i]++;
        }
        h[i] = 0;
        while (hs >= pow10[i]) {
            hs -= pow10[i];
            h[i]++;
        }
    }
    text_print(0, 0, "SCORE", 2);
    text_number(6, 0, d, 8, 1);
    text_print(17, 0, "HI", 2);
    text_number(20, 0, h, 8, 1);
}

static void draw_lives(void) {
    char buf[8];
    u16 i;
    for (i = 0; i < 5; i++) buf[i] = i + 1 < pl.lives ? '@' : ' ';
    buf[5] = 0;
    text_print(0, 31, buf, 3);
    text_print(26, 31, pl.level == 1 ? "SHOT1" : pl.level == 2 ? "SHOT2" : "SHOT3", 7);
}

static void debug_out(void) {
    volatile u16 *d = DEBUG_BLOCK;
    u16 i, ne = 0, nb = 0;
    for (i = 0; i < MAX_ENEMIES; i++) ne += enemies[i].type != E_NONE;
    for (i = 0; i < MAX_BULLETS; i++) nb += bullets[i].on;
    d[0] = frame;
    d[1] = demo;
    d[2] = stage_t;
    d[3] = pl.lives;
    d[4] = pl.level;
    d[5] = (u16)boss.hp;
    d[6] = ne;
    d[7] = nb;
    d[8] = idle_count;
    d[9] = deaths;
    d[10] = (u16)(score >> 16);
    d[11] = (u16)score;
    d[12] = stage_state;
    d[13] = 0x5047;
    d[14] = last_key;
}

/* --------------------------------------------------------------- the game */

static void reset_objects(void) {
    memset(shots, 0, sizeof(shots));
    memset(bullets, 0, sizeof(bullets));
    memset(enemies, 0, sizeof(enemies));
    memset(items, 0, sizeof(items));
    memset(expls, 0, sizeof(expls));
    memset(active_waves, 0, sizeof(active_waves));
    memset(&boss, 0, sizeof(boss));
}

/* Returns when the demo or the game is over. Returns 1 if the player
 * pressed start during the demo. */
static u8 run_stage(u8 is_demo) {
    u16 in = 0, prev_in = 0xFFFF;
    demo = is_demo;
    rng = 0x2D7B; /* the same stage every time */
    frame = 0;
    reset_objects();
    score = 0;
    score_dirty = 1;
    deaths = 0;
    pl.x = 128 << 4;
    pl.y = 220 << 4;
    pl.alive = 1;
    pl.level = 1;
    pl.lives = 3;
    pl.invuln = 120;
    pl.fire_t = 0;
    stage_t = 0;
    scroll_t = 0;
    section = 0;
    wave_next = 0;
    stage_state = 0;
    state_t = 0;
    text_clear();
    terrain_reset();
    terrain_step(0, 0);
    scroll_set(0, 0);
    draw_score();
    draw_lives();
    text_print(12, 14, "STAGE 1", 1);
    if (is_demo) text_print(11, 24, "DEMO PLAY", 9);
    bgm_play(SONG_STAGE);

    for (;;) {
        wait_vblank();
        spr_flush();
        scroll_set((u16)(-(s16)scroll_t) & 511, (u16)(-(s16)(scroll_t >> 1)) & 511);
        sound_tick();
        frame++;

        /* Input. */
        if (is_demo) {
            u16 raw = read_input();
            if (start_edge(raw, &prev_in)) {
                bgm_play(SONG_NONE);
                return 1;
            }
            in = autopilot();
            if ((stage_t & 31) == 0) text_print(11, 24, (stage_t & 32) ? "         " : "DEMO PLAY", 9);
        } else {
            in = read_input();
        }

        /* Stage progress. */
        if (stage_t == 120) text_clear_row(14);
        if (stage_state == 0) {
            waves_step();
            if (stage_t == 1300) section = 1;
            if (stage_t == 2500) section = 2;
            if (stage_t == 3650) section = 3;
            if (stage_t == 3800) {
                stage_state = 1;
                state_t = 0;
                bgm_play(SONG_NONE);
                se_play(SE_WARNING);
            }
        } else if (stage_state == 1) {
            if ((state_t & 15) == 0) text_print(11, 12, (state_t & 16) ? "         " : "WARNING!!", 4);
            if (++state_t == 150) {
                text_clear_row(12);
                stage_state = 2;
                boss_start();
                bgm_play(SONG_BOSS);
            }
        } else if (stage_state == 2) {
            if (!boss.on && TX_PAL[0] != tx_palette[0]) TX_PAL[0] = tx_palette[0];
            if (!boss.on) {
                stage_state = 3;
                state_t = 0;
                bgm_play(SONG_CLEAR);
            }
        } else if (stage_state == 3) {
            if (state_t == 60) text_print(10, 12, "STAGE CLEAR", 2);
            if (state_t == 120) text_print(9, 15, "THANK YOU FOR", 1);
            if (state_t == 121) text_print(11, 17, "PLAYING!", 1);
            if (++state_t >= 420) break;
        } else if (stage_state == 4) {
            if (++state_t >= 240) break;
        }
        if (stage_t < 3650 || stage_state < 3) scroll_t++;

        player_step(in);
        move_objects();
        if (boss.on) boss_step();
        collide();
        if (!pl.alive && pl.lives == 0 && stage_state != 4) {
            stage_state = 4;
            state_t = 0;
            bgm_play(SONG_NONE);
            text_print(11, 12, "GAME OVER", 4);
        }
        draw_objects();
        terrain_step(scroll_t, section);
        if (score_dirty) {
            draw_score();
            score_dirty = 0;
        }
        if ((frame & 15) == 0) draw_lives();
        debug_out();
        stage_t++;
    }
    bgm_play(SONG_NONE);
    return 0;
}

/* Title screen. Returns 1 to start a game, 0 for the demo. */
static u8 title(void) {
    u16 t;
    u16 prev = 0xFFFF;
    text_clear();
    spr_begin();
    wait_vblank();
    spr_flush();
    gr_clear_page(0);
    gr_title_logo();
    scroll_set(0, 0);
    draw_score();
    text_print(7, 22, "(C) 2026 HARUKA_APPS", 5);
    text_print(9, 26, "Z / SPACE : START", 8);
    text_print(6, 28, "ARROW KEYS : MOVE", 8);
    text_print(6, 29, "(AUTO FIRE)", 8);
    for (t = 0; t < 400; t++) {
        u16 in;
        wait_vblank();
        sound_tick();
        frame++;
        scroll_set(0, (u16)(-(s16)(t >> 1)) & 511);
        if ((t & 31) == 0) text_print(9, 17, (t & 32) ? "              " : "PUSH SPACE KEY", 1);
        in = read_input();
        if (start_edge(in, &prev)) {
            se_play(SE_START);
            for (t = 0; t < 40; t++) {
                wait_vblank();
                sound_tick();
                text_print(9, 17, (t & 4) ? "              " : "PUSH SPACE KEY", 2);
            }
            return 1;
        }
        DEBUG_BLOCK[14] = last_key;
        DEBUG_BLOCK[13] = 0x5047;
        DEBUG_BLOCK[12] = 100;
    }
    return 0;
}

int main(void) {
    video_init();
    sound_init();
    stars_init();
    for (;;) {
        u8 start = title();
        if (!start) start = run_stage(1);
        if (start) {
            gr_clear_page(0);
            run_stage(0);
        } else {
            gr_clear_page(0);
        }
    }
    return 0;
}

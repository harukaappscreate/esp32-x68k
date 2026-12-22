/* DEEPER - the player, shots, enemies and their bullets.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * All of them live in the space of the camera, whatever the scene behind
 * them does: x to the right, y down (-160..160, -110..110 can be reached), z
 * ahead. Everything moves by the pictures (1/55.46 s) that have passed, so
 * that the speed of the game does not depend on that of the drawing. */
#include "deeper.h"
#include "art.h"

struct player player;
struct enemy enemies[ENEMIES];
u16 frame_ticks;
u32 best_score = 10000;
u8 fps_on = 1;

void fps_switch(void) {
    fps_on = !fps_on;
    hud(24, 30, fps_on ? "FPS" : "      ", 1);
}

#define SHOTS 10
#define BULLETS 10
#define BURSTS 5
static struct { s16 x, y, z; u8 on; } shot[SHOTS];
static struct { s16 x, y, z, vx, vy, vz; u8 on; } bullet[BULLETS]; /* x, y, vx, vy * 16 */
static struct { s16 x, y; u16 start; u8 on, small; } burst[BURSTS];
static u8 next_shot, next_burst;
static const struct wave *wave;
static u16 last_shot;
static u16 random_state = 1;
static u32 score_shown;
static s16 shield_shown;

static u16 rnd(void) { return random_state = random_state * 25173 + 13849; }

/* 200 / z as * 32768 */
#define SCALE(z) view_reciprocal[(u16)(z) >> 1]
#define ON_X(x, k) (128 + (s16)(muls16(x, k) >> 15))
#define ON_Y(y, k) (128 + (s16)(muls16(y, k) >> 15))

void game_new(u8 demo) {
    player.x = 0;
    player.y = 60;
    player.vx = player.vy = 0;
    player.shield = 8;
    player.hurt = player.blink = 0;
    player.score = 0;
    player.demo = demo;
    player.dead = 0;
    random_state = ticks | 1;
    score_shown = 1;
    shield_shown = -1;
}

void game_scene(const struct wave *waves) {
    u16 i;
    wave = waves;
    for (i = 0; i < ENEMIES; i++) enemies[i].type = 0;
    for (i = 0; i < SHOTS; i++) shot[i].on = 0;
    for (i = 0; i < BULLETS; i++) bullet[i].on = 0;
    for (i = 0; i < BURSTS; i++) burst[i].on = 0;
}

void game_score(u16 n) {
    player.score += n;
    if (player.score > 999990) player.score = 999990;
}

void game_burst(s16 x, s16 y, u8 small) {
    if (++next_burst >= BURSTS) next_burst = 0;
    burst[next_burst].x = x;
    burst[next_burst].y = y;
    burst[next_burst].start = ticks;
    burst[next_burst].small = small;
    burst[next_burst].on = 1;
}

void game_hurt(void) {
    if (player.blink || player.dead) return;
    sound_effect(SE_HURT);
    player.blink = 80;
    if (player.demo) return;
    if (--player.shield <= 0) {
        player.dead = 1;
        sound_effect(SE_BIG);
    }
}

void game_bullet(s16 x, s16 y, s16 z, s16 vx, s16 vy, s16 speed) {
    u16 i;
    for (i = 0; i < BULLETS; i++) {
        s16 n;
        if (bullet[i].on) continue;
        bullet[i].on = 1;
        bullet[i].x = x << 4;
        bullet[i].y = y << 4;
        bullet[i].z = z;
        if (speed) {
            bullet[i].vx = vx;
            bullet[i].vy = vy;
            bullet[i].vz = speed;
            return;
        }
        /* Arrives where the player is now. */
        bullet[i].vz = 22;
        n = (z - PLAYER_Z) / 22;
        if (n < 1) n = 1;
        bullet[i].vx = ((player.x - x) << 4) / n;
        bullet[i].vy = ((player.y - y) << 4) / n;
        return;
    }
}

u16 game_shots_at(s16 x, s16 y, s16 z, s16 rx, s16 ry, s16 *hx, s16 *hy) {
    u16 i, n = 0;
    s16 step = frame_ticks * 60;
    for (i = 0; i < SHOTS; i++) {
        s16 d;
        if (!shot[i].on || shot[i].z < z || shot[i].z - step > z + 60) continue;
        d = shot[i].x - x;
        if (d > rx || d < -rx) continue;
        d = shot[i].y - y;
        if (d > ry || d < -ry) continue;
        shot[i].on = 0;
        *hx = shot[i].x;
        *hy = shot[i].y;
        n++;
    }
    return n;
}

/* ------------------------------------------------------------- the player */

/* Goes where the next enemy will be, and out of the way of bullets. */
static u16 autopilot(u16 t) {
    s16 x = sine[(t * 2) & 255], y = 20 + (sine[(t * 3 + 40) & 255] >> 2), z = 6000;
    u16 i, b = IN_FIRE;
    for (i = 0; i < ENEMIES; i++) {
        const struct enemy *e = &enemies[i];
        if (e->type && e->z > PLAYER_Z + 250 && e->z < z) {
            z = e->z;
            x = e->x;
            y = e->y;
        }
    }
    if (tunnel_way(&x, &y)) z = 0;
    for (i = 0; i < BULLETS; i++) {
        s16 dx = player.x - (bullet[i].x >> 4), dy = player.y - (bullet[i].y >> 4);
        if (bullet[i].on && bullet[i].z < PLAYER_Z + 330 && dx < 50 && dx > -50 && dy < 40 && dy > -40)
            x = dx > 0 ? player.x + 90 : player.x - 90;
    }
    if (x > player.x + 10) b |= IN_RIGHT;
    if (x < player.x - 10) b |= IN_LEFT;
    if (y > player.y + 8) b |= IN_DOWN;
    if (y < player.y - 8) b |= IN_UP;
    return b;
}

static s16 towards(s16 v, s16 to, s16 by) {
    if (v < to) return v + by > to ? to : v + by;
    return v - by < to ? to : v - by;
}

static void step_player(u16 t) {
    u16 in, n = frame_ticks;
    if (player.dead) {
        player.y += n;
        if (player.dead < 250) player.dead += n;
        if (!(t & 3)) game_burst(ON_X(player.x, SCALE(PLAYER_Z)) + (rnd() & 31) - 16, ON_Y(player.y, SCALE(PLAYER_Z)) + (rnd() & 15) - 8, 0);
        return;
    }
    in = input();
    if (in & IN_FPS) fps_switch();
    if (player.demo) in = autopilot(t);
    /* Speeds are * 16 per picture. */
    player.vx = towards(player.vx, in & IN_LEFT ? -72 : in & IN_RIGHT ? 72 : 0, n * 9);
    player.vy = towards(player.vy, in & IN_UP ? -52 : in & IN_DOWN ? 52 : 0, n * 8);
    player.x += (player.vx * (s16)n) >> 4;
    player.y += (player.vy * (s16)n) >> 4;
    if (player.x > 160) player.x = 160;
    if (player.x < -160) player.x = -160;
    if (player.y > 100) player.y = 100;
    if (player.y < -110) player.y = -110;
    if (player.blink) player.blink = player.blink > n ? player.blink - n : 0;
    if ((in & IN_FIRE) && (u16)(t - last_shot) >= 6) {
        last_shot = t;
        if (++next_shot >= SHOTS) next_shot = 0;
        shot[next_shot].on = 1;
        shot[next_shot].x = player.x;
        shot[next_shot].y = player.y;
        shot[next_shot].z = PLAYER_Z + 60;
        sound_effect(SE_SHOT);
    }
}

/* ------------------------------------------------------------ the enemies */

static const struct { s8 hp; u8 size, pattern, palette; u16 score; } kind[] = {
    {0, 0, 0, 0, 0},
    {1, 34, 0, 3, 100}, /* dart */
    {3, 34, 1, 4, 300}, /* eye */
    {7, 46, 2, 5, 800}, /* gunship */
};

static void step_enemies(u16 t) {
    u16 i, n = frame_ticks;
    while (wave && wave->type && t >= wave->at) {
        for (i = 0; i < ENEMIES; i++) {
            struct enemy *e = &enemies[i];
            if (e->type) continue;
            e->type = wave->type;
            e->path = wave->path;
            e->hp = kind[wave->type].hp;
            e->px = wave->x;
            e->py = wave->y;
            e->z = 4000;
            e->t = 0;
            e->fired = 0;
            break;
        }
        wave++;
    }
    for (i = 0; i < ENEMIES; i++) {
        struct enemy *e = &enemies[i];
        s16 hx, hy, near;
        u16 hits;
        if (!e->type) continue;
        e->t += n;
        near = e->z;
        switch (e->path) {
        case 0: /* straight through */
            e->z -= n * 30;
            e->x = e->px;
            e->y = e->py;
            break;
        case 1: /* in waves */
            e->z -= n * 24;
            e->x = e->px + (sine[(e->t * 4) & 255] >> 1);
            e->y = e->py + (sine[(e->t * 3 + 64) & 255] >> 2);
            break;
        case 2: /* comes near, stays a while, leaves upwards */
            if (e->t < 110) e->z = 4000 - e->t * 26;
            else if (e->t > 330) {
                e->z += n * 40;
                e->py -= n * 3;
            }
            e->x = e->px + (sine[(e->t * 2) & 255] >> 1);
            e->y = e->py + (sine[(e->t * 3) & 255] >> 3);
            break;
        case 3: /* from the side, in a curve */
            e->z -= n * 22;
            e->x = (s16)(muls16(e->px, e->z - 700) >> 10);
            e->y = e->py + (sine[(e->t * 2) & 255] >> 2);
            break;
        }
        if (e->z < 260 || (e->path == 2 && e->z > 4200 && e->t > 330)) {
            e->type = 0;
            continue;
        }
        /* Shots. */
        if (e->type > 1 && e->z > 1000 && e->z < 3000 && (e->t >> 6) != e->fired) {
            e->fired = e->t >> 6;
            if (e->type == 3 || (e->fired & 1)) game_bullet(e->x, e->y, e->z, 0, 0, 0);
        }
        hits = game_shots_at(e->x, e->y, e->z, kind[e->type].size, kind[e->type].size, &hx, &hy);
        if (hits) {
            s16 k = SCALE(e->z);
            e->hp -= hits;
            if (e->hp <= 0) {
                game_score(kind[e->type].score);
                game_burst(ON_X(e->x, k), ON_Y(e->y, k), e->z > 1700);
                sound_effect(e->type == 3 ? SE_BIG : SE_EXPLODE);
                e->type = 0;
                continue;
            }
            sound_effect(SE_HIT);
            game_burst(ON_X(e->x, k), ON_Y(e->y, k), 1);
        }
        /* Into the player? */
        if (near >= PLAYER_Z - 30 && e->z <= PLAYER_Z + 30) {
            s16 dx = e->x - player.x, dy = e->y - player.y;
            if (dx < 48 && dx > -48 && dy < 34 && dy > -34) {
                game_hurt();
                game_burst(ON_X(e->x, SCALE(PLAYER_Z)), ON_Y(e->y, SCALE(PLAYER_Z)), 0);
                e->type = 0;
            }
        }
    }
}

static void draw_enemy(const struct enemy *e) {
    s16 k = SCALE(e->z), x = ON_X(e->x, k), y = ON_Y(e->y, k);
    u16 a = (u16)kind[e->type].palette << 8, p = ART_ENEMIES + kind[e->type].pattern * ART_PER_ENEMY;
    s16 z = e->type == 3 ? e->z - (e->z >> 2) : e->z;
    if (z < 850) {
        p += ((e->t >> 3) & 3) * 4 + (z < 600 ? 0 : 16);
        sprite(x - 16, y - 16, p, a);
        sprite(x, y - 16, p + 1, a);
        sprite(x - 16, y, p + 2, a);
        sprite(x, y, p + 3, a);
        return;
    }
    p += 32 + (z < 1150 ? 0 : z < 1600 ? 2 : z < 2400 ? 4 : 6) + ((e->t >> 3) & 1);
    sprite(x - 8, y - 8, p, a);
}

/* ------------------------------------------------------------ all of them */

void game_step(u16 t) {
    static u16 last;
    u16 i, n = t - last;
    if (n > 12) n = n > 60000 || n > 200 ? 1 : 12;
    if (!n) n = 1;
    last = t;
    frame_ticks = n;
    for (i = 0; i < BURSTS; i++) {
        u16 age = ticks - burst[i].start;
        if (!burst[i].on) continue;
        if (age >= 20) burst[i].on = 0;
        else if (burst[i].small) sprite(burst[i].x - 8, burst[i].y - 8, ART_SPARK + (age >> 3), 0x200);
        else explosion_draw(burst[i].x, burst[i].y, age);
    }
    step_player(t);
    /* The sights: where a shot will be at two distances. */
    if (!player.dead) {
        sprite(ON_X(player.x, SCALE(1300)) - 8, ON_Y(player.y, SCALE(1300)) - 8, ART_SIGHT, 0x100);
        sprite(ON_X(player.x, SCALE(2600)) - 8, ON_Y(player.y, SCALE(2600)) - 8, ART_SIGHT + 1, 0x100);
    }
    for (i = 0; i < BULLETS; i++) {
        s16 z = bullet[i].z, k;
        if (!bullet[i].on) continue;
        bullet[i].z -= bullet[i].vz * (s16)n;
        bullet[i].x += bullet[i].vx * (s16)n;
        bullet[i].y += bullet[i].vy * (s16)n;
        if (z >= PLAYER_Z && bullet[i].z < PLAYER_Z) {
            s16 dx = (bullet[i].x >> 4) - player.x, dy = (bullet[i].y >> 4) - player.y;
            if (dx < 40 && dx > -40 && dy < 24 && dy > -24) {
                game_hurt();
                bullet[i].on = 0;
                continue;
            }
        }
        if (bullet[i].z < 260) {
            bullet[i].on = 0;
            continue;
        }
        k = SCALE(bullet[i].z);
        sprite(ON_X(bullet[i].x >> 4, k) - 8, ON_Y(bullet[i].y >> 4, k) - 8,
               ART_SHOT + (bullet[i].z < 800 ? 0 : bullet[i].z < 1700 ? 1 : 2), 0x600);
    }
    step_enemies(t);
    for (i = 0; i < ENEMIES; i++)
        if (enemies[i].type) draw_enemy(&enemies[i]);
    for (i = 0; i < SHOTS; i++) {
        s16 k, x, y, w;
        if (!shot[i].on) continue;
        shot[i].z += 60 * n;
        if (shot[i].z > 4200) {
            shot[i].on = 0;
            continue;
        }
        k = SCALE(shot[i].z);
        x = ON_X(shot[i].x, k) - 8;
        y = ON_Y(shot[i].y, k) - 8;
        w = (s16)(muls16(30, k) >> 15);
        k = ART_SHOT + (shot[i].z < 800 ? 0 : shot[i].z < 1500 ? 1 : 2);
        sprite(x - w, y, k, 0x100);
        if (w > 1) sprite(x + w, y, k, 0x100);
    }
}

/* ---------------------------------------------------------------- display */

void game_hud(void) {
    u16 i;
    if (player.score != score_shown) {
        score_shown = player.score;
        hud_number(7, 1, score_shown, 6, 1);
    }
    if (player.shield != shield_shown) {
        shield_shown = player.shield;
        for (i = 0; i < 8; i++) hud(22 + i, 1, (s16)i < player.shield ? "\x7F" : "\x7E", player.shield > 2 ? 7 : 8);
    }
}

void game_bar(u16 n, u16 of) {
    u16 i, k = (n * 16 + of - 1) / of;
    static u16 last = 99;
    if (k == last) return;
    last = k;
    for (i = 0; i < 16; i++) hud(8 + i, 3, !of ? " " : i < k ? "\x7F" : "\x7E", 8);
}

/* DEEPER - the order of things: title, five scenes, the way back, the end.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"

extern void (*blank_hook)(void);
void title_enter(void);
void title_frame(u16 t);

static volatile u8 scene;       /* whose colours move in the vertical blank */
static volatile u16 scene_start;
static u8 left_demo;            /* a button was pressed during the demo */
static u8 coming;               /* the scene whose first picture is not shown yet */
static volatile u8 flash;       /* the screen goes from white back to normal */
volatile u16 stat[4];           /* pictures drawn, scene, time: for measuring */

enum { S_NONE, S_SHIP, S_CITY, S_TUNNEL, S_METAL, S_CORE, S_BACK, S_AWAY, S_SPACE, S_TITLE };

static void blank(void) {
    u16 t = ticks - scene_start;
    stat[1] = scene;
    stat[2] = t;
    switch (scene) {
    case S_SHIP:
    case S_AWAY:
    case S_SPACE:
    case S_TITLE:
    case S_CITY: world_blank(t, scene == S_SHIP && t > 52 * BEAT ? (t - 52 * BEAT) >> 5 : 0); break;
    case S_TUNNEL:
    case S_BACK: tunnel_blank(t); break;
    case S_METAL: metal_blank(t); break;
    case S_CORE: core_blank(t); break;
    }
}

static void interrupts_on(void) {
    /* IOCS _VDISPST: call vsync_entry at the start of every blank. */
    register int d0 __asm__("d0") = 0x6C;
    register int d1 __asm__("d1") = 0;
    register void *a1 __asm__("a1") = 0;
    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "memory", "cc");
    d0 = 0x6C;
    d1 = 1;
    a1 = (void *)vsync_entry;
    __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+a"(a1) : : "d2", "a0", "memory", "cc");
}

static void speed(void) {
    static u16 last, frames;
    frames++;
    stat[0]++;
    if ((u16)(ticks - last) >= 55) {
        if (fps_on) {
            hud(24, 30, "FPS", 1);
            hud_number(28, 30, frames, 2, 1);
        }
        frames = 0;
        last = ticks;
    }
}

/* ------------------------------------------------------- the rest of the disk */

extern u8 __later_start[], __later_end[];

/* The boot sector has loaded what the title needs. The rest follows while the
 * title is on the screen: this is called until it returns 0. */
static u16 load_more(void) {
    static u16 chunk;
    u16 end = (u16)(((u32)__later_end - 0x10000 + 8191) >> 13);
    if (!chunk) chunk = (u16)(((u32)__later_start - 0x10000 + 8191) >> 13);
    if (chunk >= end) return 0;
    {
        /* IOCS _B_READ: 8 KB, one side of a track; see boot.S. */
        u16 n = chunk + 1;
        register u32 d0 __asm__("d0") = 0x46;
        register u32 d1 __asm__("d1") = 0x9070;
        register u32 d2 __asm__("d2") = 0x03000001 | (u32)(n >> 1) << 16 | (n & 1) << 8;
        register u32 d3 __asm__("d3") = 8192;
        register void *a1 __asm__("a1") = (void *)(0x10000 + ((u32)chunk << 13));
        __asm__ volatile("trap #15" : "+d"(d0), "+d"(d1), "+d"(d2), "+d"(d3), "+a"(a1) : : "d4", "a0", "memory", "cc");
        if (d0 & 0xF8FFFF00) return 1; /* once more */
    }
    chunk++;
    return 1;
}

/* ------------------------------------------------------------- the scenes */

#define W(beat, type, path, x, y) {(beat) * BEAT, type, path, x, y}
static const struct wave ship_waves[] = {
    W(5, 1, 0, -60, -20), W(6, 1, 0, 60, -20), W(7, 1, 0, 0, 40),
    W(10, 1, 1, -80, 10), W(11, 1, 1, -80, 10), W(12, 1, 1, -80, 10), W(13, 1, 1, -80, 10),
    W(15, 2, 2, -50, -30), W(16, 2, 2, 60, 10),
    W(20, 1, 3, 200, -10), W(21, 1, 3, 200, -10), W(22, 1, 3, 200, -10),
    W(24, 1, 3, -200, 30), W(25, 1, 3, -200, 30), W(26, 1, 3, -200, 30),
    W(28, 2, 1, 30, 0), W(30, 2, 1, -30, 20),
    W(32, 1, 0, -100, 50), W(33, 1, 0, 100, 50), W(34, 1, 0, -40, -50), W(35, 1, 0, 40, -50),
    W(37, 3, 2, 0, -30), W(39, 1, 1, 60, 30), W(41, 1, 1, -60, 30),
    W(45, 1, 3, 180, 0), W(46, 1, 3, -180, 0), W(47, 1, 3, 180, 40), W(48, 1, 3, -180, 40),
    W(50, 2, 2, -70, 0), W(50, 2, 2, 70, 0), W(54, 1, 0, 0, 0), W(55, 1, 0, 0, 0), {0, 0, 0, 0, 0},
};
static const struct wave city_waves[] = {
    W(3, 1, 1, 40, 0), W(4, 1, 1, 40, 0), W(5, 1, 1, 40, 0), W(6, 1, 1, 40, 0),
    W(9, 2, 2, -80, -40), W(10, 2, 2, 80, -40), W(13, 1, 0, 0, 60), W(14, 1, 0, -90, 60), W(15, 1, 0, 90, 60),
    W(18, 1, 3, 220, 20), W(19, 1, 3, 220, 0), W(20, 1, 3, 220, -20), W(21, 1, 3, -220, 20), W(22, 1, 3, -220, 0), W(23, 1, 3, -220, -20),
    W(25, 3, 2, 30, -20), W(28, 1, 1, -70, 40), W(29, 1, 1, 70, 40),
    W(33, 2, 1, 0, 0), W(35, 2, 1, -40, 30), W(37, 2, 1, 40, -30),
    W(41, 1, 0, 80, 0), W(42, 1, 0, 40, 20), W(43, 1, 0, 0, 40), W(44, 1, 0, -40, 20), W(45, 1, 0, -80, 0),
    W(47, 3, 2, -40, -10), W(49, 3, 2, 60, 20), W(53, 1, 3, 200, 30), W(54, 1, 3, -200, 30), W(55, 1, 3, 200, -30), W(56, 1, 3, -200, -30),
    {0, 0, 0, 0, 0},
};
static const struct wave tunnel_waves[] = {
    W(2, 1, 1, 0, 0), W(3, 1, 1, 0, 0), W(4, 1, 1, 0, 0), W(10, 1, 0, 80, 20), W(14, 1, 0, -80, -20), W(18, 2, 1, 0, 0),
    W(22, 1, 1, 50, 20), W(26, 1, 1, -50, -20), W(30, 2, 1, 40, 0), W(34, 1, 0, 0, 80), W(38, 1, 0, 0, -80), W(42, 2, 1, -40, 0),
    W(46, 1, 1, 60, 0), W(50, 1, 1, -60, 0), W(56, 3, 2, 0, 0), {0, 0, 0, 0, 0},
};
static const struct wave metal_waves[] = {
    W(16, 1, 3, 200, 0), W(17, 1, 3, -200, 0), W(32, 1, 3, 200, 30), W(33, 1, 3, -200, -30), W(48, 2, 1, 80, 0), W(50, 2, 1, -80, 0),
    W(64, 1, 3, 200, 0), W(65, 1, 3, -200, 0), W(80, 2, 1, 80, 0), W(82, 2, 1, -80, 0), {0, 0, 0, 0, 0},
};
static const struct wave core_waves[] = {
    W(8, 1, 1, 90, 0), W(9, 1, 1, -90, 0), W(20, 2, 1, 70, 30), W(24, 2, 1, -70, -30), W(36, 1, 3, 200, 40), W(37, 1, 3, -200, 40),
    W(48, 3, 2, 80, -40), W(60, 1, 1, 90, 0), W(61, 1, 1, -90, 0), W(72, 2, 1, 70, 30), W(76, 2, 1, -70, -30), {0, 0, 0, 0, 0},
};

/* Stop everything, begin the next scene out of a flash. */
static void change(u8 to, u8 song) {
    while (flip_wanted) {}
    scene = S_NONE;
    game_bar(0, 0);
    if (song) sound_play(song);
    switch (to) {
    case S_SHIP:
    case S_AWAY:
    case S_SPACE:
        screen_pages();
        world_open(&ship);
        break;
    case S_CITY:
        screen_pages();
        world_open(&city);
        break;
    case S_METAL:
        screen_pages();
        metal_enter();
        break;
    case S_TUNNEL: tunnel_enter(0); break;
    case S_BACK: tunnel_enter(1); break;
    case S_CORE: core_enter(); break;
    case S_TITLE: title_enter(); break;
    }
    scene_start = ticks;
    coming = to;
}

/* After every picture. The colours behind the first one of a scene change
 * together with it. */
static void done(void) {
    frame_end();
    if (!coming) return;
    while (flip_wanted) {}
    if (coming == S_METAL || coming == S_TUNNEL || coming == S_CORE || coming == S_BACK) {
        TX_PAL[0] = coming == S_BACK ? 0xF7F0 : 0;
    } else {
        u16 i;
        const u16 *p = coming == S_CITY ? art_city : art_palette;
        for (i = 0; i < 16; i++) TX_PAL[i] = p[i];
    }
    scene = coming;
    coming = 0;
}

static void white(void) {
    u16 i;
    while (flip_wanted) {}
    scene = S_NONE;
    for (i = 0; i < 256; i++) GR_PAL[i] = i ? FLASH : 0;
    for (i = 0; i < 16; i++) TX_PAL[i] = FLASH;
}

static const char *const names[] = {
    [S_SHIP] = "THE GIANT",
    [S_CITY] = "THE SLEEPLESS VALLEY",
    [S_TUNNEL] = "THE THROAT",
    [S_METAL] = "THE LIVING METAL",
    [S_CORE] = "THE CORE",
    [S_BACK] = "GET OUT!",
    [S_AWAY] = "",
};

/* A scene, for so many beats or until its boss is destroyed. Returns 1 if
 * the game is over or the demo was interrupted. */
static u8 play(u8 which, u8 song, u16 beats, const struct wave *waves) {
    u16 t;
    u8 named = 0;
    left_demo = 0;
    game_scene(waves);
    if (!player.demo && player.shield < 8) player.shield += player.shield < 7 ? 2 : 1;
    change(which, song);
    while ((t = ticks - scene_start) < beats * BEAT) {
        u8 over = 0;
        if (named < 2 && t >= (named ? 150 : 40)) {
            const char *s = names[which];
            u16 n = 0;
            while (s[n]) n++;
            hud(16 - (n >> 1), 23, named ? "                    " + 20 - n : s, 9);
            named++;
        }
        game_step(t);
        switch (which) {
        case S_SHIP: world_frame(t >> 1, 0, 0, t > 14 * BEAT); break;
        case S_CITY: world_frame(t >> 1, SKY_CITY_X, SKY_CITY_Y, 0); break;
        case S_AWAY:
            if (t > 380) { /* the ship goes, piece by piece, then all at once */
                u16 r = (t - 380) >> 1;
                if (r > 60) r = 60;
                game_burst(128 + (s16)((sine[(t * 41) & 255] * (s16)r) >> 7), 120 + (s16)((sine[(t * 29) & 255] * (s16)r) >> 8), 0);
                if (!(t & 7)) sound_effect(SE_BIG);
            }
            world_frame(t < 380 ? 767 - (t >> 1) : 577, 0, 0, 3); break;
        case S_TUNNEL:
        case S_BACK: tunnel_frame(t); break;
        case S_METAL: over = metal_frame(t); break;
        case S_CORE: over = core_frame(t); break;
        }
        done();
        speed();
        if (player.demo && (input() & (IN_START | IN_FIRE))) return left_demo = 1;
        if (player.dead >= 200) return 1;
        if (over) break;
        if (player.demo && (which == S_METAL || which == S_CORE) && t > 32 * BEAT) break;
    }
    white();
    return 0;
}

static u8 the_end(void) {
    u16 t;
    static const char *const text[] = {"THE CORE IS SILENT", "", "THE WAY WAS LONG", "AND DEEP", "", "THANK YOU FOR PLAYING"};
    game_scene(0);
    change(S_SPACE, SONG_END);
    if (player.score > best_score) best_score = player.score;
    player.blink = 0;
    while ((t = ticks - scene_start) < 42 * 55) {
        u16 i;
        frame_ticks = 4;
        player.x = sine[(t >> 1) & 255] >> 1;
        player.y = 150 + (sine[t & 255] >> 3);
        player.vx = sine[((t >> 1) + 64) & 255] >> 2;
        player.vy = 0;
        space_frame(t);
        done();
        speed();
        for (i = 0; i < 6; i++)
            if (t > 120 + i * 90) hud(16 - (i == 0 ? 9 : i == 2 ? 8 : i == 3 ? 4 : 10), 6 + i * 2, text[i], i ? 1 : 9);
        if (t > 700) {
            hud(10, 20, "SCORE", 9);
            hud_number(16, 20, player.score, 6, 9);
        }
        if (t > 900 && (input() & (IN_START | IN_FIRE))) break;
    }
    return 0;
}

/* Returns 1 to go on from the scene where it happened. */
static u8 game_over(void) {
    u16 start, i, left = 9;
    while (flip_wanted) {}
    scene = S_NONE;
    sound_play(SONG_OVER);
    if (player.score > best_score) best_score = player.score;
    for (i = 0; i < 256; i++) GR_PAL[i] = (GR_PAL[i] >> 1) & 0x7BDE;
    for (i = 0; i < 16; i++) TX_PAL[i] = (TX_PAL[i] >> 1) & 0x7BDE;
    hud(11, 12, "GAME  OVER", 8);
    hud(8, 15, "PUSH TO CONTINUE", 1);
    start = ticks;
    while (left) {
        if ((u16)(ticks - start) >= 55) {
            left--;
            start += 55;
        }
        hud_number(15, 17, left, 1, 9);
        if ((left < 9 || (u16)(ticks - start) > 40) && (input() & (IN_START | IN_FIRE))) {
            hud_clear();
            return 1;
        }
    }
    return 0;
}

/* Returns 1 to play, 0 to show the demo. */
static u8 title(void) {
    u16 t, more = 1, ready_at = 0, held = 1;
    hud_clear();
    change(S_TITLE, SONG_TITLE);
    hud(9, 1, "BEST", 9);
    hud_number(14, 1, best_score, 6, 9);
    hud(5, 27, "(C) 2026  HARUKA_APPS", 7);
    for (;;) {
        static u16 before, drawn;
        u16 in;
        /* No hurry here: rather steady, and time for whoever runs this. */
        while ((u16)(ticks - drawn) < 3) {}
        drawn = ticks;
        t = ticks - scene_start;
        title_frame(t);
        done();
        speed();
        if (more) {
            more = load_more();
            hud(9, 23, more ? " NOW LOADING  " : "              ", 7);
            if (!more) ready_at = t;
            continue;
        }
        hud(9, 23, (t >> 4) & 1 ? "PRESS  BUTTON " : "              ", 1);
        hud(10, 25, fps_on ? "< FPS ON  >" : "< FPS OFF >", 9);
        in = input();
        if (((in & (IN_LEFT | IN_RIGHT)) && !(before & (IN_LEFT | IN_RIGHT))) || (in & IN_FPS)) {
            fps_switch();
            sound_effect(SE_HIT);
            ready_at = t;
        }
        before = in;
        if (in & (IN_START | IN_FIRE)) {
            if (!held) {
                sound_play(SONG_NONE);
                sound_effect(SE_START);
                t = ticks;
                while ((u16)(ticks - t) < 50) {}
                return 1;
            }
        } else held = 0;
        if ((u16)(t - ready_at) > 55 * 18) return 0;
    }
}

static const struct stage {
    u8 scene, song;
    u16 beats;
    const struct wave *waves;
} stages[] = {
    {S_SHIP, SONG_SHIP, 64, ship_waves},    {S_CITY, SONG_CITY, 64, city_waves}, {S_TUNNEL, SONG_TUNNEL, 64, tunnel_waves},
    {S_METAL, SONG_METAL, 144, metal_waves}, {S_CORE, SONG_CORE, 144, core_waves}, {S_BACK, SONG_ESCAPE, 24, 0},
    {S_AWAY, SONG_NONE, 24, 0},
};

static void headings(void) {
    hud_clear();
    hud(1, 1, "SCORE", 1);
    if (player.demo) hud(12, 28, "- DEMO -", 9);
    if (fps_on) hud(24, 30, "FPS", 1);
}

int main(void) {
    video_init();
    fighter_init();
    sound_init();
    blank_hook = blank;
    __asm__ volatile("move.w #0x2700,%%sr" ::: "cc");
    interrupts_on();
    __asm__ volatile("move.w #0x2000,%%sr" ::: "cc");
    for (;;) {
        u8 demo = !title(), i = 0;
        game_new(demo);
        headings();
        while (i < sizeof(stages) / sizeof(stages[0])) {
            const struct stage *s = &stages[i++];
            if (!play(s->scene, s->song, s->beats, s->waves)) continue;
            if (demo || !game_over()) break;
            game_new(0);
            headings();
            i--;
        }
        hud_clear();
        if (!player.dead && !left_demo) the_end();
    }
}

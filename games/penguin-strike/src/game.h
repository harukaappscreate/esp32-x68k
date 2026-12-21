/* PENGUIN STRIKE - shared declarations.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#ifndef GAME_H
#define GAME_H

#include "x68k.h"
#include "assets.h"

#define SCREEN_W 256
#define SCREEN_H 256

/* Debug block for the development runner (read from RAM). */
#define DEBUG_BLOCK ((volatile u16 *)0x0FE000)

/* ---- gfx.c ---- */
extern u16 idle_count;
void video_init(void);
void wait_vblank(void);
extern u16 spr_buf[128 * 4];
extern u16 spr_n;
static inline void spr_begin(void) { spr_n = 0; }
/* Add a 16x16 sprite at screen position (x, y) (top left). */
static inline void spr_add(s16 x, s16 y, u16 attr) {
    u16 *p;
    if (spr_n >= 128) return;
    if ((u16)(x + 16) >= SCREEN_W + 16 || (u16)(y + 16) >= SCREEN_H + 16) return;
    p = &spr_buf[spr_n << 2];
    p[0] = (u16)(x + 16);
    p[1] = (u16)(y + 16);
    p[2] = attr;
    p[3] = 3;
    spr_n++;
}
void spr_flush(void);
void text_clear(void);
void text_clear_row(int row);
void text_print(int col, int row, const char *s, int color);
void text_number(int col, int row, const u8 *digits, int n, int color);
void gr_clear_page(int page);
void gr_title_logo(void);
void stars_init(void);
void scroll_set(u16 near_y, u16 far_y);
/* Terrain on graphic page 0 (drawn row by row ahead of the scroll). */
void terrain_reset(void);
void terrain_step(u16 scroll_t, u16 section);

/* ---- sound.c ---- */
void sound_init(void);
void sound_tick(void);
void bgm_play(int song); /* 0 = stop */
void se_play(int se);
enum { SONG_NONE, SONG_STAGE, SONG_BOSS, SONG_CLEAR };
enum { SE_SHOT = 1, SE_HIT, SE_EXPL, SE_BIGEXPL, SE_ITEM, SE_DEATH, SE_WARNING, SE_START };

/* ---- main.c / libc.c ---- */
u16 rnd(void);
void *memset(void *d, int c, unsigned long n);
void *memcpy(void *d, const void *s, unsigned long n);

#endif

/* DEEPER - shared declarations. Copyright (c) 2026 haruka_apps. MIT License. */
#ifndef DEEPER_H
#define DEEPER_H
#include "x68k.h"

#define FOCUS 200
#define BEAT 24 /* pictures (1/55.46 s) per beat of the music */

/* ---- draw.S */
extern u32 draw_page;
extern s16 inverse[258];
void polygons_draw(const s16 *list);
void mesh_draw(const s16 *faces, const s16 (*points)[4]);

/* ---- view.S, clip.c */
struct coordinate { s16 turned[3]; u16 stamp; s16 value; };
struct point { u16 at[3], stamp; s16 x, y; u16 code; s16 z; };
struct view { struct point *points; struct coordinate *coordinates; };
extern s16 view_matrix[3][3]; /* columns: what x, y, z do to right, down, ahead */
extern s16 view_offset[3];
extern u16 view_stamp;
extern s16 view_reciprocal[16384];
void view_points(struct view *v, const s16 (*from)[3], u16 n); /* fills the tables */
s16 *collect(const struct view *v, const void *polygons, const u16 *list, s16 *out);
int clip(const struct view *v, const u16 *polygon, s16 *pts);
void vsync_entry(void);

/* ---- gfx.c */
extern volatile u16 ticks;         /* pictures shown since the start */
extern volatile u16 flip_wanted;
extern u16 frame_time;             /* pictures the last drawing took */
void video_init(void);
void vsync(void);
void screen_pages(void);           /* two pages of polygons over the text screen */
void screen_picture(void);         /* polygons over a still picture in page 1 */
extern s16 picture_x, picture_y;   /* its scroll; may change any time */
u8 screen_hidden(void);            /* which one is being drawn: 0 or 1 */
void frame_begin(void);            /* wait until the hidden page is empty */
void frame_end(void);              /* show it at the next blank */
void sky(s16 x, s16 y);            /* text screen, with the next page */
#define SKY_CITY_X 512
#define SKY_CITY_Y 640
#define SKY_RINGS_Y 512
void sprite(s16 x, s16 y, u16 pattern, u16 attr);
void hud(int col, int row, const char *s, int palette);
void hud_number(int col, int row, u32 v, int digits, int palette);
void hud_clear(void);
extern s8 sine[256];
s16 sin14(u16 a), cos14(u16 a);    /* * 16384, 65536 is a full turn */
#define FLASH 0xFFFE

/* ---- worlds: made by tools/world.py, shown by world.c */
/* Camera: position * 4, 3 rows of the rotation * 16384 (right, down,
 * ahead), direction (yaw, pitch) in dots of the sky, where the list of
 * what can be seen starts. */
struct camera { s16 pos[3], m[9], sky_x, sky_y; u32 list; };
struct world {
    const s16 *coordinates;      /* every x, every y, every z that occurs, * 8 */
    const u16 (*points)[3];      /* where they are in the table of coordinates */
    const u16 *polygons;         /* see collect() */
    const struct camera *flight; /* one step for every second picture */
    const u16 *lists;            /* per step: number of polygons, which ones */
    const u16 *palette;
    u16 n_coordinates, n_points, steps;
};
extern const struct world ship, city;
#define RUN_FIRST 113 /* lights that run along something */
#define RUN_COUNT 14
#define GLOW_FIRST 89
#define GLOW_COUNT 16
void world_open(const struct world *w);
void world_frame(u16 step, s16 sky_x, s16 sky_y, u8 explosions); /* draws; ends with frame_begin() and the polygons */
void world_blank(u16 t, s16 brighter);
void space_frame(u16 t);           /* the sky, the fighter, nothing else */

/* ---- game.c: what happens in front of the scenes, in the space of the
 * camera: x to the right, y down, z ahead */
#define PLAYER_Z 470
struct player { s16 x, y, vx, vy; s16 shield; u16 hurt, blink; u32 score; u8 demo, dead; };
extern struct player player;
#define ENEMIES 8
struct enemy { u8 type, path; s8 hp; u8 fired; s16 x, y, z, px, py; u16 t; };
extern struct enemy enemies[ENEMIES];
struct wave { u16 at; u8 type, path; s16 x, y; };
void game_new(u8 demo);
void game_scene(const struct wave *waves);       /* at the start of every scene */
void game_step(u16 t);                           /* once per picture drawn; t: pictures since the scene began */
u16 game_shots_at(s16 x, s16 y, s16 z, s16 rx, s16 ry, s16 *hx, s16 *hy); /* how many hit something there */
void game_bullet(s16 x, s16 y, s16 z, s16 vx, s16 vy, s16 speed); /* speed 0: aimed at the player */
void game_burst(s16 x, s16 y, u8 size);          /* explosion on the screen */
void game_hurt(void);
void game_score(u16 n);
void game_hud(void);
void game_bar(u16 n, u16 of);                    /* strength of a boss */
extern u16 frame_ticks;                          /* pictures since the last step */
extern u32 best_score;
extern u8 fps_on;                                /* the speed of the drawing is shown */
void fps_switch(void);

/* ---- fighter.c */
void fighter_init(void);
s16 *fighter_draw(s16 *list, u8 few_colours);
u16 fighter_colour(u16 c);         /* the 24 colours from 232 on */
void fighter_palette(void);
void explosion_draw(s16 x, s16 y, u16 age);

/* ---- input.c */
#define IN_UP 1
#define IN_DOWN 2
#define IN_LEFT 4
#define IN_RIGHT 8
#define IN_FIRE 16
#define IN_START 32
#define IN_FPS 64
u16 input(void);

/* ---- scenes */
void metal_enter(void);
u8 metal_frame(u16 t);             /* 1: it is destroyed */
void metal_blank(u16 t);
void tunnel_enter(u8 back);
void tunnel_frame(u16 t);
void tunnel_blank(u16 t);
u8 tunnel_way(s16 *x, s16 *y);     /* through the next gate; 0: there is none */
void core_enter(void);
u8 core_frame(u16 t);
void core_blank(u16 t);

/* ---- sound.c */
enum { SONG_NONE, SONG_SHIP, SONG_METAL, SONG_CITY, SONG_TUNNEL, SONG_CORE, SONG_ESCAPE, SONG_TITLE, SONG_END, SONG_OVER };
enum { SE_NONE, SE_SHOT, SE_HIT, SE_EXPLODE, SE_BIG, SE_HURT, SE_START };
void sound_init(void);
void sound_play(int song);
void sound_effect(int se);
void sound_tick(void);
extern volatile u8 drum_kick, drum_snare; /* count down after each hit */
extern volatile u8 snares;                /* snare hits so far */
#endif

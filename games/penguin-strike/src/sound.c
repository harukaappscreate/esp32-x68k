/* PENGUIN STRIKE - YM2151 (OPM) driver: background music on channels 0-5,
 * sound effects on channels 6 (tone) and 7 (noise). Runs once per frame.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "game.h"
#include "music.h"

static void opm(u8 reg, u8 val) {
    while (OPM_DATA & 0x80) {}
    OPM_ADDR = reg;
    while (OPM_DATA & 0x80) {}
    OPM_DATA = val;
}

static void set_voice(u8 ch, u8 v) {
    static const u8 slot[4] = {0, 8, 16, 24}; /* M1, M2, C1, C2 */
    const u8 *p = voices[v];
    u8 op;
    opm(0x20 + ch, p[0]);
    opm(0x38 + ch, 0);
    p++;
    for (op = 0; op < 4; op++) {
        u8 r = ch + slot[op];
        opm(0x40 + r, p[0]);
        opm(0x60 + r, p[1]);
        opm(0x80 + r, p[2]);
        opm(0xA0 + r, p[3]);
        opm(0xC0 + r, p[4]);
        opm(0xE0 + r, p[5]);
        p += 6;
    }
}

static void key_off(u8 ch) { opm(0x08, ch); }
static void key_on(u8 ch) { opm(0x08, 0x78 | ch); }
static void pitch(u8 ch, u8 note) {
    opm(0x28 + ch, kc_tab[note & 127]);
    opm(0x30 + ch, 5 << 2);
}

/* ---------------------------------------------------------------- music */

static const u8 *ptr[6], *loop[6];
static u8 wait[6], gate[6], sweep[6], cur[6];
static u8 song;

void bgm_play(int s) {
    u8 ch;
    for (ch = 0; ch < 6; ch++) {
        key_off(ch);
        ptr[ch] = 0;
    }
    song = (u8)s;
    if (!s) return;
    for (ch = 0; ch < 6; ch++) {
        set_voice(ch, song_voices[s][ch]);
        ptr[ch] = loop[ch] = song_chs[s][ch];
        wait[ch] = 1;
        gate[ch] = 0;
        sweep[ch] = 0;
    }
}

static void music_tick(void) {
    u8 ch;
    for (ch = 0; ch < 6; ch++) {
        if (!ptr[ch]) continue;
        if (sweep[ch]) { /* kick drum: pitch falls over a few frames */
            sweep[ch]--;
            pitch(ch, cur[ch] - (6 - sweep[ch]) * 3);
        }
        if (gate[ch] && --gate[ch] == 0) key_off(ch);
        if (--wait[ch]) continue;
        for (;;) {
            u8 n = *ptr[ch]++;
            u8 l = *ptr[ch]++;
            if (n == 0xFE) {
                loop[ch] = ptr[ch];
                continue;
            }
            if (n == 0xFF) {
                ptr[ch] = loop[ch];
                continue;
            }
            if (n == 0xFD) {
                key_off(ch);
                ptr[ch] = 0;
                break;
            }
            wait[ch] = l;
            if (n) {
                key_off(ch);
                cur[ch] = n;
                pitch(ch, n);
                key_on(ch);
                gate[ch] = l > 2 ? l - 1 : 0;
                if (ch == 4) sweep[ch] = 6;
            } else {
                key_off(ch);
                gate[ch] = 0;
            }
            break;
        }
    }
}

/* ---------------------------------------------------------------- effects */

static u8 se_tone, se_tone_t, se_noise, se_noise_t;
static const u8 se_prio[] = {0, 1, 2, 3, 6, 4, 7, 5, 5};

void se_play(int se) {
    u8 tone = se == SE_SHOT || se == SE_HIT || se == SE_ITEM || se == SE_WARNING || se == SE_START ||
              se == SE_DEATH;
    u8 noise = se == SE_EXPL || se == SE_BIGEXPL || se == SE_DEATH;
    if (tone && (!se_tone || se_prio[se] >= se_prio[se_tone])) {
        se_tone = (u8)se;
        se_tone_t = 0;
    }
    if (noise && (!se_noise || se_prio[se] >= se_prio[se_noise])) {
        se_noise = (u8)se;
        se_noise_t = 0;
    }
}

static void tone_step(void) {
    u8 t = se_tone_t++;
    u8 n = 0, end = 0;
    switch (se_tone) {
    case SE_SHOT:
        if (t < 3) n = 88 - t * 5; else end = 1;
        break;
    case SE_HIT:
        if (t < 2) n = 52; else end = 1;
        break;
    case SE_ITEM:
        if (t < 16) n = (const u8[]){72, 76, 79, 84}[t >> 2]; else end = 1;
        break;
    case SE_START:
        if (t < 24) n = (const u8[]){72, 76, 79, 84, 84, 84}[t >> 2]; else end = 1;
        break;
    case SE_WARNING:
        if (t < 96) n = (t & 16) ? 76 : 81; else end = 1;
        break;
    case SE_DEATH:
        if (t < 40) n = 80 - t; else end = 1;
        break;
    }
    if (end) {
        key_off(6);
        se_tone = 0;
        return;
    }
    pitch(6, n);
    if (t == 0 || (se_tone == SE_ITEM && (t & 3) == 0) || (se_tone == SE_START && (t & 3) == 0) ||
        (se_tone == SE_WARNING && (t & 15) == 0)) {
        key_off(6);
        key_on(6);
    }
}

static void noise_step(void) {
    u8 t = se_noise_t++;
    u8 len = se_noise == SE_EXPL ? 14 : 48;
    if (t >= len) {
        key_off(7);
        opm(0x0F, 0);
        se_noise = 0;
        return;
    }
    if (t == 0) {
        key_off(7);
        key_on(7);
    }
    if (se_noise == SE_EXPL) opm(0x0F, 0x80 | (28 - t));
    else opm(0x0F, 0x80 | (30 - (t >> 1)));
    if (t == len - 6) key_off(7);
}

void sound_init(void) {
    u8 ch;
    opm(0x01, 0x02); /* LFO reset */
    opm(0x01, 0x00);
    opm(0x0F, 0);
    opm(0x18, 0);
    opm(0x19, 0);
    opm(0x19, 0x80);
    for (ch = 0; ch < 8; ch++) key_off(ch);
    set_voice(6, VOICE_SE_TONE);
    set_voice(7, VOICE_SE_NOISE);
}

void sound_tick(void) {
    music_tick();
    if (se_tone) tone_step();
    if (se_noise) noise_step();
}

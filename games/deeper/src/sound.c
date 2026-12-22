/* DEEPER - YM2151 (OPM) driver: eight channels, called for every picture by
 * the vertical blank interrupt.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "music.h"

volatile u8 drum_kick, drum_snare, snares;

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

#define KICK 4
#define ECHO 1
#define EFFECT_VOICE 8
#define DRUMS 7
static const u8 *ptr[8], *start[8];
static u8 wait[8], gate[8], sweep;
static volatile u8 playing, ready;

/* Sound effects take the echo away for a moment, explosions the drums. */
static volatile u8 effect_wanted, boom_wanted;
static u8 effect, effect_t, boom, boom_t, song_now;

void sound_effect(int se) {
    static const u8 rank[] = {0, 1, 2, 0, 0, 4, 5};
    if (se == SE_EXPLODE || se == SE_BIG || se == SE_HURT) {
        if (se != SE_EXPLODE || boom != SE_BIG) boom_wanted = se;
    }
    if (rank[se] && rank[se] >= rank[effect_wanted]) effect_wanted = se;
}

static void effects(void) {
    static const u8 rank[] = {0, 1, 2, 0, 0, 4, 5};
    u8 t, n = 0;
    if (effect_wanted) {
        u8 se = effect_wanted;
        effect_wanted = 0;
        if (!effect || rank[se] >= rank[effect]) {
            if (!effect) set_voice(ECHO, EFFECT_VOICE);
            effect = se;
            effect_t = 0;
        }
    }
    if (effect) {
        t = effect_t++;
        switch (effect) {
        case SE_SHOT: if (t < 5) n = 86 - t * 6; break;
        case SE_HIT: if (t < 4) n = 60 - t * 2; break;
        case SE_HURT: if (t < 24) n = 64 - t; break;
        case SE_START: if (t < 30) n = 62 + (t / 5) * 4 + (t & 1) * 12; break;
        }
        if (n) {
            pitch(ECHO, n);
            if (!t) {
                key_off(ECHO);
                key_on(ECHO);
            }
        } else {
            key_off(ECHO);
            effect = 0;
            if (playing) set_voice(ECHO, song_voices[song_now][ECHO]);
        }
    }
    if (boom_wanted) {
        boom = boom_wanted;
        boom_wanted = 0;
        boom_t = 0;
        key_off(DRUMS);
        opm(0x60 + 24 + DRUMS, boom == SE_BIG ? 0 : 6);
        opm(0xA0 + 24 + DRUMS, boom == SE_BIG ? 6 : 9);
        opm(0xE0 + 24 + DRUMS, 0x26);
        opm(0x60 + 16 + DRUMS, 127);
        key_on(DRUMS);
    }
    if (boom) {
        u8 len = boom == SE_BIG ? 44 : 16;
        opm(0x0F, 0x80 | (boom == SE_BIG ? 31 - (boom_t >> 2) : 28 - boom_t));
        if (++boom_t >= len) {
            key_off(DRUMS);
            boom = 0;
        }
    }
}

void sound_play(int s) {
    u8 ch;
    ready = 0;
    playing = 0;
    effect = 0;
    boom = 0;
    if (s == SONG_NONE) {
        for (ch = 0; ch < 8; ch++) key_off(ch);
        ready = 1;
        return;
    }
    for (ch = 0; ch < 8; ch++) {
        key_off(ch);
        opm(0xE0 + ch, 0xFF);
        song_now = s - 1;
        set_voice(ch, song_voices[s - 1][ch]);
        ptr[ch] = start[ch] = songs[s - 1][ch];
        wait[ch] = 1;
        gate[ch] = 0;
    }
    sweep = 0;
    playing = 1;
    ready = 1;
}

/* Noise comes out of the last operator of channel 7, the skin of the snare
 * out of the other pair. */
static void drum(u8 n) {
    static const u8 set[5][5] = {
        /* noise pitch, noise level, decay, release, skin level */
        {0, 127, 31, 15, 127},
        {2, 24, 21, 15, 127},  /* hi-hat */
        {9, 4, 15, 9, 10},     /* snare */
        {1, 22, 13, 9, 127},   /* open hi-hat */
        {3, 8, 7, 5, 127},     /* cymbal */
    };
    const u8 *p = set[n];
    opm(0x0F, 0x80 | p[0]);
    opm(0x60 + 24 + DRUMS, p[1]);
    opm(0xA0 + 24 + DRUMS, p[2]);
    opm(0xE0 + 24 + DRUMS, 0x40 | p[3]);
    opm(0x60 + 16 + DRUMS, p[4]);
    pitch(DRUMS, 55);
    if (n == 2) {
        drum_snare = 12;
        snares++;
    }
}

void sound_tick(void) {
    u8 ch;
    if (drum_kick) drum_kick--;
    if (drum_snare) drum_snare--;
    if (!ready) return;
    effects();
    if (!playing) return;
    if (sweep) { /* bass drum: the pitch falls */
        sweep--;
        pitch(KICK, 34 + sweep * 5);
    }
    for (ch = 0; ch < 8; ch++) {
        u8 n;
        u8 taken = (ch == ECHO && effect) || (ch == DRUMS && boom);
        if (gate[ch] && --gate[ch] == 0 && !taken) key_off(ch);
        if (--wait[ch]) continue;
        n = ptr[ch][0];
        if (n == 0xFF) {
            ptr[ch] = start[ch];
            n = ptr[ch][0];
        }
        wait[ch] = ptr[ch][1];
        ptr[ch] += 2;
        if (!n) continue;
        if (taken) {
            if (ch == DRUMS && n == 2) {
                drum_snare = 12;
                snares++;
            }
            continue;
        }
        key_off(ch);
        gate[ch] = wait[ch] > 2 ? wait[ch] - 1 : 0;
        if (ch == DRUMS) {
            drum(n);
        } else if (ch == KICK) {
            sweep = 6;
            pitch(KICK, 66);
            drum_kick = 12;
        } else {
            pitch(ch, n);
        }
        key_on(ch);
    }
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
    ready = 1;
}

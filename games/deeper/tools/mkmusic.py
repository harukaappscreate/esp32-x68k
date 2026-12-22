#!/usr/bin/env python3
# DEEPER music: original tunes and YM2151 voices, written out as C tables for
# src/sound.c. Copyright (c) 2026 haruka_apps. MIT License.
#
# Per channel: pairs of bytes (note, pictures). note 0 = rest, 1..127 = MIDI
# note, 0xFF = from the start again. Channel 7 plays drums: 1 hi-hat, 2 snare,
# 3 open hi-hat, 4 cymbal.
import sys

U = 6  # pictures per 16th: 55.46 * 60 / (6 * 4) = 139 beats per minute
NAMES = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}


def midi(name):
    n, i = NAMES[name[0]], 1
    while name[i] in "#b":
        n += 1 if name[i] == "#" else -1
        i += 1
    return n + 12 * (int(name[i:]) + 1)


def seq(text):
    """'D5:4 F5:2 R:2' (lengths in 16ths)."""
    out = []
    for tok in text.replace("|", " ").split():
        n, l = tok.split(":")
        out.append((0 if n == "R" else midi(n), int(l)))
    return out


def bars(events):
    n = sum(l for _, l in events)
    assert n % 16 == 0, n
    return n // 16


def rest(b):
    return [(0, 16)] * b


# Voice: (feedback, connection, [M1, M2, C1, C2]), each operator
# (DT1, MUL, TL, KS, AR, D1R, DT2, D2R, D1L, RR).
VOICES = {
    "lead": (6, 4, [(3, 1, 30, 0, 31, 4, 0, 0, 1, 5), (3, 2, 40, 0, 31, 7, 0, 0, 3, 5),
                    (0, 1, 8, 1, 28, 3, 0, 2, 1, 7), (7, 1, 10, 1, 28, 3, 0, 2, 1, 7)]),
    "echo": (6, 4, [(3, 1, 34, 0, 31, 4, 0, 0, 1, 5), (3, 2, 44, 0, 31, 7, 0, 0, 3, 5),
                    (0, 1, 22, 1, 28, 3, 0, 2, 1, 7), (7, 1, 24, 1, 28, 3, 0, 2, 1, 7)]),
    "pad": (3, 4, [(0, 1, 38, 0, 14, 2, 0, 0, 1, 4), (1, 2, 44, 0, 14, 2, 0, 0, 1, 4),
                   (3, 1, 23, 0, 12, 2, 0, 1, 1, 5), (7, 1, 23, 0, 12, 2, 0, 1, 1, 5)]),
    "bass": (7, 4, [(0, 0, 20, 0, 31, 12, 0, 0, 6, 6), (0, 1, 30, 0, 31, 14, 0, 0, 6, 6),
                    (0, 1, 2, 1, 31, 6, 0, 3, 3, 9), (3, 0, 6, 1, 31, 6, 0, 3, 3, 9)]),
    "arp": (3, 4, [(0, 4, 34, 0, 31, 12, 0, 0, 4, 6), (2, 7, 46, 0, 31, 14, 0, 0, 5, 6),
                   (0, 1, 18, 1, 31, 10, 0, 7, 3, 8), (0, 2, 24, 1, 31, 11, 0, 7, 3, 8)]),
    "stab": (7, 2, [(0, 1, 26, 0, 31, 8, 0, 0, 2, 7), (3, 3, 30, 0, 31, 10, 0, 0, 3, 7),
                    (7, 1, 28, 0, 31, 8, 0, 0, 2, 7), (0, 1, 8, 1, 31, 8, 0, 5, 3, 8)]),
    "kick": (3, 4, [(0, 1, 24, 0, 31, 18, 0, 0, 15, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15),
                    (0, 1, 0, 0, 31, 9, 0, 11, 3, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15)]),
    "drums": (5, 4, [(0, 1, 18, 0, 31, 16, 0, 0, 15, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15),
                     (0, 1, 127, 0, 31, 17, 0, 15, 8, 15), (0, 1, 127, 0, 31, 15, 0, 10, 4, 12)]),
    # Sound effects, on the channel of the echo.
    "effect": (6, 4, [(0, 1, 22, 0, 31, 6, 0, 0, 4, 8), (0, 2, 26, 0, 31, 9, 0, 0, 6, 8),
                      (0, 1, 12, 0, 31, 14, 0, 8, 5, 12), (0, 2, 18, 0, 31, 16, 0, 9, 6, 12)]),
}

CHORDS = {"Dm": "D F A", "Bb": "Bb D F", "Gm": "G Bb D", "A": "A C# E", "C": "C E G", "F": "F A C", "Eb": "Eb G Bb",
          "Am": "A C E", "G": "G B D", "Em": "E G B", "D": "D F# A", "Bm": "B D F#", "Ab": "Ab C Eb", "Db": "Db F Ab",
          "E": "E G# B", "Cm": "C Eb G"}


def tones(chord, octave):
    out = []
    for n in CHORDS[chord].split():
        v = midi(n + str(octave))
        while out and v < out[-1]:
            v += 12
        out.append(v)
    return out


def arp(chords, octave=4, pattern=(0, 1, 2, 3, 2, 1, 3, 2)):
    ev = []
    for c in chords:
        t = tones(c, octave)
        t.append(t[0] + 12)
        ev += [(t[pattern[i % len(pattern)]], 1) for i in range(16)]
    return ev


def bass(chords, how="run"):
    ev = []
    for c in chords:
        r = midi(CHORDS[c].split()[0] + "2")
        if r > midi("G2"):
            r -= 12
        if how == "run":
            ev += [(0, 1), (r, 1), (r, 1), (r + 12, 1)] * 4
        elif how == "pulse":
            ev += [(r, 2)] * 8
        elif how == "riff":
            ev += [(r, 1), (r, 1), (0, 1), (r, 1), (r + 1, 1), (0, 1), (r, 2), (r, 1), (r + 12, 1), (0, 1), (r, 1), (r + 1, 1), (r, 1), (r - 2, 2)]
    return ev


def pad(chords, which, octave=4):
    return [(tones(c, octave)[which], 16) for c in chords]


def drums(text):
    """One character per 16th: x hi-hat, S snare, o open, C cymbal, . -"""
    ev = []
    for ch in text.replace(" ", ""):
        ev.append(({"x": 1, "S": 2, "o": 3, "C": 4, ".": 0}[ch], 1))
    return ev


def kicks(text):
    return [(38 if ch == "k" else 0, 1) for ch in text.replace(" ", "")]


FOUR = "k...k...k...k..."
FILL = "k...k...k..kk.kk"
BEAT = "x.o.S.o.x.o.S.ox"
ROLL = "x.o.S.o.S.SSSSSS"

# ---------------------------------------------------------- 1: the battleship
A = ["Dm", "Dm", "Bb", "Bb"]
B = ["Gm", "Gm", "A", "A"]
P1 = A + B + ["Dm", "Bb", "F", "C", "Gm", "Bb", "A", "A"]
melody = seq("D5:6 F5:2 E5:4 C5:4 | D5:12 A4:4 | Bb4:6 D5:2 F5:4 D5:4 | C5:8 Bb4:4 A4:4")
hero = seq("A5:6 F5:2 D5:4 F5:4 | Bb5:6 A5:2 F5:4 D5:4 | C6:6 A5:2 F5:4 A5:4 | G5:4 E5:4 G5:4 C6:4 |"
           "Bb5:6 G5:2 D5:4 G5:4 | F5:6 D5:2 Bb4:4 D5:4 | E5:8 C#5:8 | A5:4 E5:4 C#5:4 A4:4")
lead1 = rest(4) + melody + hero
SONG1 = [
    lead1,
    [(0, 3)] + lead1[:-1] + [(lead1[-1][0], lead1[-1][1] - 3)],
    arp(P1[:4], 4) + arp(P1[4:], 5),
    pad(P1, 0, 4),
    kicks("k" + "." * 15) + kicks("." * 16) + kicks(FOUR) + kicks(FILL) + kicks(FOUR) * 3 + kicks(FILL)
    + (kicks(FOUR) * 3 + kicks(FILL)) + kicks(FOUR) * 2 + kicks("k.k.k.k.k.k.k.k.") + kicks("kkkkkkkk........"),
    bass(P1[:2], "pulse") + bass(P1[2:], "run"),
    pad(P1, 2, 4),
    drums("C...............") + drums("x.x.x.x.x.x.xxxx") + drums("x.x.x.x.x.x.x.x.") + drums("x.x.S.x.x.SSSSSS")
    + drums(BEAT) * 3 + drums(ROLL) + drums("C" + BEAT[1:]) + drums(BEAT) * 2 + drums(ROLL)
    + drums("C" + BEAT[1:]) + drums(BEAT) + drums("S.S.S.S.S.S.S.S.") + drums("SSSSSSSSC......."),
]

# -------------------------------------------------------- 2: the liquid metal
P2 = ["Dm", "Dm", "Eb", "Dm"] * 2 + ["Bb", "Gm", "Eb", "A"]
dark = seq("R:4 D5:2 Eb5:2 R:2 D5:2 A4:4 | R:4 D5:2 Eb5:2 F5:4 Eb5:4 | R:4 G5:2 F5:2 R:2 Eb5:2 Bb4:4 | A4:4 Bb4:4 C#5:4 E5:4")
high = seq("F5:6 D5:2 Bb5:8 | A5:6 G5:2 D5:8 | G5:6 Eb5:2 Bb5:4 G5:4 | A5:2 C#6:2 E6:4 C#6:2 A5:2 E5:4")
lead2 = rest(2) + dark[:0] + rest(2) + dark + high
stabs = []
for c in P2:
    t = tones(c, 4)
    stabs += [(t[0], 1), (0, 2), (t[0], 1), (0, 2), (t[1], 2), (0, 2), (t[0], 1), (0, 1), (t[2], 2), (t[1], 2)]
SONG2 = [
    lead2,
    [(0, 3)] + lead2[:-1] + [(lead2[-1][0], lead2[-1][1] - 3)],
    rest(4) + arp(P2[4:], 5, (0, 2, 1, 3, 1, 2, 0, 3)),
    pad(P2, 0, 4),
    (kicks("k..k......k.....") * 3 + kicks("k..k......k.k.kk")) + (kicks(FOUR) * 3 + kicks(FILL)) + (kicks(FOUR) * 3 + kicks(FILL)),
    bass(P2[:8], "riff") + bass(P2[8:], "run"),
    stabs,
    drums("C.x.x.x.S.x.x.x.") + drums("x.x.x.x.S.x.x.x.") * 2 + drums("x.x.x.x.S.x.SSSS")
    + drums("C" + BEAT[1:]) + drums(BEAT) * 2 + drums(ROLL) + drums("C" + BEAT[1:]) + drums(BEAT) * 2 + drums(ROLL),
]


def echo(lead, by=3):
    return [(0, by)] + lead[:-1] + [(lead[-1][0], lead[-1][1] - by)]


def funk(chords):
    ev = []
    for c in chords:
        r = midi(CHORDS[c].split()[0] + "2")
        if r > midi("G2"):
            r -= 12
        ev += [(r, 2), (0, 1), (r, 1), (0, 1), (r + 12, 1), (0, 1), (r, 1), (0, 1), (r, 1), (r + 10, 1), (r + 12, 1), (0, 1), (r + 7, 1), (r + 10, 1), (r + 12, 1)]
    return ev


def stab(chords, pattern="x..x..x...x..x.."):
    ev = []
    for c in chords:
        t, k = tones(c, 4), 0
        for ch in pattern:
            ev.append((t[k % 3] if ch == "x" else 0, 1))
            k += ch == "x"
    return ev


# ---------------------------------------------------------------- 3: the city
P3 = ["Am", "Am", "F", "G"] * 2 + ["Dm", "Dm", "Am", "Am", "F", "G", "E", "E"]
night = seq("R:4 E5:3 G5:3 A5:6 | G5:3 E5:3 D5:2 E5:8 | R:4 C5:3 E5:3 F5:6 | E5:3 D5:3 C5:2 B4:8 |"
            "R:4 E5:3 G5:3 A5:6 | C6:3 B5:3 G5:2 E5:8 | F5:3 E5:3 C5:2 A4:4 C5:4 | D5:3 E5:3 G5:2 B5:8")
drive = seq("A5:6 F5:2 D5:4 A5:4 | G5:3 F5:3 E5:2 D5:8 | E5:6 C5:2 A4:4 E5:4 | D5:3 C5:3 B4:2 A4:8 |"
            "A4:4 C5:4 F5:4 A5:4 | B4:4 D5:4 G5:4 B5:4 | G#5:12 E5:4 | B5:4 G#5:4 E5:4 D5:4")
SONG3 = [night + drive, echo(night + drive), arp(P3, 4, (0, 2, 3, 1, 2, 3, 1, 2)), pad(P3, 0, 4),
         (kicks(FOUR) * 3 + kicks("k...k...k..kk...")) * 4, funk(P3), stab(P3),
         drums("C.o.S.oxx.o.S.ox") + drums("x.o.S.oxx.o.S.ox") * 2 + drums("x.o.S.oxx.S.S.SS")
         + (drums("x.o.S.oxx.o.S.ox") * 3 + drums(ROLL)) * 3]

# -------------------------------------------------------------- 4: the tunnel
P4 = ["Em", "Em", "C", "D"] * 2
rush = seq("E5:2 R:2 E5:2 G5:2 R:2 B5:2 A5:4 | G5:2 R:2 E5:2 D5:2 R:2 E5:2 R:4 | C5:2 R:2 E5:2 G5:2 R:2 C6:2 B5:4 | A5:2 R:2 F#5:2 A5:2 D6:8 |"
           "E6:4 D6:4 B5:4 G5:4 | A5:4 G5:4 E5:8 | C6:4 B5:4 G5:4 E5:4 | F#5:4 A5:4 D6:4 F#6:4")
SONG4 = [rush, echo(rush, 2), arp(P4, 5, (0, 1, 2, 3)), pad(P4, 1, 4), kicks(FOUR) * 7 + kicks("k.k.k.k.kkkkkkkk"),
         bass(P4, "run"), arp(P4, 4, (3, 0, 2, 0, 1, 0, 2, 0)), (drums("x.oxS.oxx.oxS.ox") * 3 + drums(ROLL)) * 2]

# ---------------------------------------------------------------- 5: the core
P5 = ["Dm", "Ab", "Dm", "Db"] + ["Gm", "Eb", "Ab", "A"]
deep = seq("D5:12 F5:4 | Eb5:8 C5:8 | D5:6 A5:2 G#5:8 | F5:8 C#5:8 | G5:6 Bb5:2 D6:8 | Eb6:6 Bb5:2 G5:8 | Ab5:4 C6:4 Eb6:8 | E6:4 C#6:4 A5:4 G5:4")
SONG5 = [deep, echo(deep, 4), arp(P5, 5, (0, 3, 1, 2, 3, 0, 2, 1)), pad(P5, 0, 3),
         (kicks("k.....k...k.....") * 2 + kicks("k..k..k...k.k...") * 2) + kicks(FOUR) * 3 + kicks(FILL), bass(P5, "riff"), pad(P5, 2, 4),
         drums("C...x...S...x.x.") + drums("x...x...S...x.xx") * 3 + drums("C" + BEAT[1:]) + drums(BEAT) * 2 + drums(ROLL)]

# ----------------------------------------------------------------- 6: escape
P6 = ["Em", "C", "G", "D", "Am", "C", "B", "B"]
CHORDS["B"] = "B D# F#"
away = [(n + 2 if n else 0, l) for n, l in hero]
SONG6 = [away, echo(away, 2), arp(P6, 5), pad(P6, 0, 4), (kicks("k.k.k...k.k.k...") * 3 + kicks(FILL)) * 2, bass(P6, "run"), stab(P6, "x.xx.xx.x.xx.xx."),
         (drums("x.xxS.xxx.xxS.xx") * 3 + drums(ROLL)) * 2]

# ------------------------------------------------------- 7: title, 8: the end
P7 = ["Dm", "Bb", "Gm", "A"] * 2
calm = rest(4) + seq("A5:12 F5:4 | D5:16 | Bb4:8 D5:8 | C#5:16")
SONG7 = [calm, echo(calm, 4), arp(P7, 5, (0, 1, 2, 3, 2, 1, 2, 1)), pad(P7, 0, 4), rest(8), pad(P7, 0, 2), pad(P7, 2, 4),
         drums("C...............") + rest(3) + drums("x...x...x...x...") * 4]
P8 = ["D", "A", "Bm", "G", "D", "A", "G", "A"]
home = seq("F#5:6 E5:2 D5:8 | E5:6 D5:2 C#5:8 | D5:6 C#5:2 B4:4 F#5:4 | G5:12 F#5:4 | A5:6 G5:2 F#5:8 | E5:6 F#5:2 A5:8 | B5:6 A5:2 G5:4 B5:4 | A5:12 C#6:4")
SONG8 = [home, echo(home, 4), arp(P8, 5), pad(P8, 0, 4), kicks("k.......k.......") * 8, bass(P8, "pulse"), pad(P8, 2, 4),
         drums("C...x...S...x...") + drums("x...x...S...x...") * 7]
# ------------------------------------------------------------- 9: game over
P9 = ["Gm", "Cm", "Dm", "Dm"]
over = seq("G5:6 F5:2 Eb5:4 D5:4 | C5:8 Eb5:8 | D5:16 | R:16")
SONG9 = [over, echo(over, 4), arp(P9[:2], 4) + rest(2), pad(P9, 0, 4), kicks("k...............") * 2 + rest(2), pad(P9, 0, 2), pad(P9, 1, 4),
         drums("C...............") + rest(3)]
SONGS = [SONG1, SONG2, SONG3, SONG4, SONG5, SONG6, SONG7, SONG8, SONG9]
UNITS = [U, U, U, U, U, U, 8, 8, 8]
STAB = ["lead", "echo", "arp", "pad", "kick", "bass", "stab", "drums"]
PAD = ["lead", "echo", "arp", "pad", "kick", "bass", "pad", "drums"]
INSTRUMENTS = [PAD, STAB, STAB, ["lead", "echo", "arp", "pad", "kick", "bass", "arp", "drums"], PAD, STAB, PAD, PAD, PAD]


def merge(ev, unit):
    """Rests become part of the note before (as silence): fewer events."""
    out = []
    for n, l in ev:
        l *= unit
        if n == 0 and out and out[-1][0] == 0 and out[-1][1] + l < 256:
            out[-1] = (0, out[-1][1] + l)
        else:
            out.append((n, l))
    return out


def main(out):
    order = list(VOICES)
    kc = [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14]  # C#, D ... C
    tab = []
    for n in range(128):
        k = n - 15  # C#0, played 2 semitones lower: the X68000 drives the chip with 4 MHz
        o = max(0, min(7, k // 12))
        tab.append(o << 4 | kc[k % 12])
    with open(f"{out}/music.h", "w") as h:
        h.write(f"""/* Made by tools/mkmusic.py. */
#ifndef MUSIC_H
#define MUSIC_H
#include "x68k.h"
extern const u8 voices[{len(order)}][25];
extern const u8 kc_tab[128];
extern const u8 *const songs[{len(SONGS)}][8];
extern const u8 song_voices[{len(SONGS)}][8];
#endif
""")
    with open(f"{out}/music.c", "w") as c:
        c.write('/* Made by tools/mkmusic.py. */\n#include "music.h"\n')
        rows = []
        for name in order:
            fb, con, ops = VOICES[name]
            v = [0xC0 | fb << 3 | con]
            for dt1, mul, tl, ks, ar, d1r, dt2, d2r, d1l, rr in ops:
                v += [dt1 << 4 | mul, tl, ks << 6 | ar, d1r, dt2 << 6 | d2r, d1l << 4 | rr]
            rows.append("{%s}" % ",".join(map(str, v)))
        c.write("const u8 voices[%d][25] = {%s};\n" % (len(order), ",\n".join(rows)))
        c.write("const u8 kc_tab[128] = {%s};\n" % ",".join(map(str, tab)))
        for s, song in enumerate(SONGS):
            lengths = [bars(ch) for ch in song]
            assert len(set(lengths)) == 1, lengths
            print(f"song {s + 1}: {lengths[0]} bars")
            for ch, ev in enumerate(song):
                for _, l in merge(ev, UNITS[s]):
                    assert l < 256, l
                c.write("static const u8 s%dc%d[] = {%s,255,0};\n" % (s, ch, ",".join(f"{n},{l}" for n, l in merge(ev, UNITS[s]))))
        c.write("const u8 *const songs[%d][8] = {%s};\n" % (len(SONGS), ",".join(
            "{%s}" % ",".join(f"s{s}c{ch}" for ch in range(8)) for s in range(len(SONGS)))))
        c.write("const u8 song_voices[%d][8] = {%s};\n" % (len(SONGS), ",".join(
            "{%s}" % ",".join(str(order.index(v)) for v in row) for row in INSTRUMENTS)))


main(sys.argv[1])

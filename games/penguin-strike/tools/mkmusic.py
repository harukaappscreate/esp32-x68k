#!/usr/bin/env python3
# PENGUIN STRIKE music: original tunes and YM2151 voices, written out as C
# tables for src/sound.c. Copyright (c) 2026 haruka_apps. MIT License.
#
# Event format per channel: pairs of bytes (note, frames).
#   note 0 = rest, 1..127 = MIDI note, 0xFE = loop point, 0xFF = jump to the
#   loop point, 0xFD = end of the channel.
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else "build/music.h"
OUT_C = OUT[:-2] + ".c"

NAMES = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}


def midi(name):
    """'D5', 'Bb4', 'C#6' -> MIDI number (C4 = 60)."""
    n = NAMES[name[0]]
    i = 1
    while i < len(name) and name[i] in "#b":
        n += 1 if name[i] == "#" else -1
        i += 1
    return n + 12 * (int(name[i:]) + 1)


def seq(text, unit):
    """'D5:4 F5:2 R:2' (lengths in 16ths) -> [(note, frames)]."""
    out = []
    for tok in text.split():
        n, l = tok.split(":")
        out.append((0 if n == "R" else midi(n), int(l) * unit))
    return out


def total(events):
    return sum(l for n, l in events if n < 0xFD)


def pack(events):
    out = []
    for n, l in events:
        while l > 255:  # split long notes into tied rests is not right; split as note + rest
            out.append((n, 255))
            n, l = 0, l - 255
        out.append((n, l))
    return out


# ------------------------------------------------------------------ voices
# Voice: (FB, CON, [M1, M2, C1, C2]) with each operator as
# (DT1, MUL, TL, KS, AR, D1R, DT2, D2R, D1L, RR).
VOICES = {
    "lead": (5, 4, [(0, 1, 34, 0, 31, 6, 0, 0, 2, 5), (3, 2, 44, 0, 31, 8, 0, 0, 3, 5),
                    (0, 1, 6, 1, 31, 3, 0, 2, 1, 7), (7, 1, 10, 1, 31, 3, 0, 2, 1, 7)]),
    "pad": (3, 4, [(0, 1, 40, 0, 18, 2, 0, 0, 1, 5), (1, 2, 48, 0, 18, 2, 0, 0, 1, 5),
                   (0, 1, 18, 0, 16, 2, 0, 1, 1, 6), (5, 1, 20, 0, 16, 2, 0, 1, 1, 6)]),
    "bass": (6, 4, [(0, 0, 24, 0, 31, 10, 0, 0, 5, 6), (0, 1, 38, 0, 31, 12, 0, 0, 6, 6),
                    (0, 1, 3, 1, 31, 5, 0, 3, 2, 8), (3, 1, 10, 1, 31, 5, 0, 3, 2, 8)]),
    "arp": (3, 4, [(0, 4, 36, 0, 31, 10, 0, 0, 4, 6), (2, 7, 48, 0, 31, 12, 0, 0, 5, 6),
                   (0, 1, 14, 1, 31, 8, 0, 6, 3, 8), (0, 2, 22, 1, 31, 9, 0, 6, 3, 8)]),
    "kick": (0, 4, [(0, 1, 30, 0, 31, 18, 0, 0, 15, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15),
                    (0, 1, 0, 0, 31, 9, 0, 9, 4, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15)]),
    "snare": (7, 4, [(0, 1, 12, 0, 31, 20, 0, 0, 15, 15), (0, 7, 22, 0, 31, 22, 0, 0, 15, 15),
                     (0, 1, 8, 0, 31, 15, 0, 15, 7, 15), (0, 3, 16, 0, 31, 17, 0, 17, 8, 15)]),
    "se_tone": (6, 4, [(0, 1, 26, 0, 31, 0, 0, 0, 0, 15), (0, 1, 127, 0, 31, 0, 0, 0, 0, 15),
                       (0, 1, 12, 0, 31, 0, 0, 0, 0, 15), (0, 1, 127, 0, 31, 0, 0, 0, 0, 15)]),
    "se_noise": (0, 7, [(0, 1, 127, 0, 31, 31, 0, 0, 15, 15), (0, 1, 127, 0, 31, 31, 0, 0, 15, 15),
                        (0, 1, 127, 0, 31, 31, 0, 0, 15, 15), (0, 1, 0, 0, 31, 5, 0, 4, 3, 6)]),
}
VOICE_ORDER = list(VOICES)


def voice_bytes(v):
    fb, con, ops = v
    out = [0xC0 | (fb << 3) | con]
    for (dt1, mul, tl, ks, ar, d1r, dt2, d2r, d1l, rr) in ops:
        out += [(dt1 << 4) | mul, tl, (ks << 6) | ar, d1r, (dt2 << 6) | d2r, (d1l << 4) | rr]
    return out


# ------------------------------------------------------------------ songs

def stage_song():
    u = 6  # frames per 16th (137.5 BPM at 55 Hz)
    chords = ["Dm", "Bb", "C", "A", "Dm", "Bb", "Gm", "A",
              "Bb", "C", "Am", "Dm", "Gm", "C", "A", "A"]
    root = {"Dm": "D", "Bb": "Bb", "C": "C", "A": "A", "Gm": "G", "Am": "A"}
    tones = {"Dm": (0, 3, 7), "Bb": (0, 4, 7), "C": (0, 4, 7), "A": (0, 4, 7), "Gm": (0, 3, 7), "Am": (0, 3, 7)}
    lead = seq(
        "D5:4 F5:2 A5:2 G5:2 F5:2 E5:2 D5:2 "
        "D5:2 F5:2 Bb5:4 A5:2 G5:2 F5:2 D5:2 "
        "E5:4 G5:2 C6:2 Bb5:2 A5:2 G5:2 E5:2 "
        "A5:6 G5:2 F5:2 E5:2 C#5:4 "
        "D5:4 F5:2 A5:2 D6:4 C6:2 A5:2 "
        "Bb5:4 A5:2 G5:2 F5:4 D5:2 F5:2 "
        "G5:4 Bb5:2 D6:2 C6:2 Bb5:2 A5:2 G5:2 "
        "A5:8 R:2 E5:2 F5:2 G5:2 "
        "F5:4 D6:4 C6:2 Bb5:2 A5:4 "
        "G5:4 E6:4 D6:2 C6:2 Bb5:4 "
        "A5:4 C6:2 E6:2 D6:4 C6:2 A5:2 "
        "D6:8 C6:2 A5:2 F5:4 "
        "G5:4 Bb5:2 D6:2 G6:4 F6:2 D6:2 "
        "E6:4 C6:2 G5:2 E6:4 D6:2 C6:2 "
        "C#6:4 E6:2 A6:2 G6:2 F6:2 E6:2 C#6:2 "
        "A5:12 R:4", u)
    harm = seq(
        "A4:8 F4:8 F4:8 D4:8 G4:8 E4:8 E4:8 C#4:8 A4:8 F4:8 D5:8 Bb4:8 D5:8 Bb4:8 C#5:8 E4:8 "
        "D5:8 F4:8 E5:8 G4:8 E5:8 C5:8 F5:8 D5:8 D5:8 Bb4:8 E5:8 G4:8 E5:8 C#5:8 A4:8 E4:8", u)
    bass, arp = [], []
    for i, ch in enumerate(chords):
        r = midi(root[ch] + "2")
        if r > midi("C#2"):
            r -= 12
        r += 12
        pat = [0, 12, 0, 12, 0, 12, 7, 12] if i % 4 != 3 else [0, 12, 0, 12, 10, 12, 7, 5]
        bass += [(r - 12 + p, 2 * u) for p in pat]
        a = midi(root[ch] + "5")
        if a > midi("F5"):
            a -= 12
        t = tones[ch]
        pat = [t[0], t[1], t[2], 12, t[2], t[1], t[0], t[1]]
        arp += [(a + p, u) for p in pat * 2]
    kick, snare = [], []
    for _ in range(16):
        kick += [(45, 8 * u), (45, 3 * u), (45, 5 * u)]
        snare += [(0, 2 * u), (96, 2 * u), (62, 2 * u), (96, 4 * u), (96, 2 * u), (62, 2 * u), (96, 2 * u)]
    intro_bars = 2
    intro_bass = []
    for _ in range(intro_bars):
        intro_bass += [(midi("D2") + p, 2 * u) for p in [0, 12, 0, 12, 0, 12, 7, 12]]
    intro_kick = [(45, 8 * u), (45, 3 * u), (45, 5 * u)] * intro_bars
    intro_snare = [(0, 2 * u), (96, 2 * u), (62, 2 * u), (96, 4 * u), (96, 2 * u), (62, 2 * u), (96, 2 * u)] * intro_bars
    rest = [(0, 16 * u * intro_bars)]
    chans = [
        rest + [(0xFE, 0)] + lead + [(0xFF, 0)],
        rest + [(0xFE, 0)] + harm + [(0xFF, 0)],
        intro_bass + [(0xFE, 0)] + bass + [(0xFF, 0)],
        rest + [(0xFE, 0)] + arp + [(0xFF, 0)],
        intro_kick + [(0xFE, 0)] + kick + [(0xFF, 0)],
        intro_snare + [(0xFE, 0)] + snare + [(0xFF, 0)],
    ]
    return chans, ["lead", "pad", "bass", "arp", "kick", "snare"]


def boss_song():
    u = 5
    lead = seq("D5:8 F5:4 E5:4 D5:12 A4:4 Eb5:8 G5:4 F5:4 D5:16 "
               "Bb4:4 D5:4 F5:4 A5:4 G5:8 E5:8 C#5:4 E5:4 G5:4 Bb5:4 A5:16", u)
    harm = [(n - 7 if n else 0, l) for n, l in lead]
    roots = ["D", "D", "Eb", "D", "Bb", "C", "A", "A"]
    dim = {"D": (0, 3, 6, 9), "Eb": (0, 3, 6, 9), "Bb": (0, 4, 7, 10), "C": (0, 4, 7, 10), "A": (0, 4, 7, 10)}
    bass, arp = [], []
    for r in roots:
        b = midi(r + "2")
        if b > midi("E2"):
            b -= 12
        bass += [(b + p, u) for p in [0, 0, 12, 0, 0, 13, 0, 10] * 2]
        a = midi(r + "5")
        if a > midi("F5"):
            a -= 12
        arp += [(a + p, u) for p in dim[r] * 4]
    kick, snare = [], []
    for _ in range(8):
        kick += [(45, 4 * u)] * 4
        snare += [(96, u), (0, u), (96, u), (0, u), (62, 2 * u), (96, u), (96, u),
                  (96, u), (0, u), (96, u), (96, u), (62, 2 * u), (96, u), (62, u)]
    chans = [[(0xFE, 0)] + c + [(0xFF, 0)] for c in (lead, harm, bass, arp, kick, snare)]
    return chans, ["lead", "pad", "bass", "arp", "kick", "snare"]


def clear_song():
    u = 6
    lead = seq("A4:2 D5:2 F#5:2 A5:2 D6:2 R:2 A5:2 D6:12", u) + [(0xFD, 0)]
    harm = seq("F#4:2 A4:2 D5:2 F#5:2 A5:2 R:2 F#5:2 A5:12", u) + [(0xFD, 0)]
    bass = seq("D2:4 A2:4 D3:4 R:2 D2:12", u) + [(0xFD, 0)]
    arp = seq("R:12 D5:2 F#5:2 A5:2 D6:2 F#6:2 A6:2 D7:4", u) + [(0xFD, 0)]
    kick = seq("D3:4 R:4 D3:4 R:2 D3:12", u) + [(0xFD, 0)]
    kick = [(45 if n else 0, l) if n < 0xFD else (n, l) for n, l in kick]
    snare = seq("R:2 D4:2 R:2 D4:2 R:2 D4:2 D4:2 R:12", u) + [(0xFD, 0)]
    snare = [(62 if n else 0, l) if n < 0xFD else (n, l) for n, l in snare]
    return [lead, harm, bass, arp, kick, snare], ["lead", "pad", "bass", "arp", "kick", "snare"]


def kc_table():
    # YM2151 at 4 MHz (X68000): pitches come out about 192 cents high
    # against the 3.58 MHz reference, so play 2 semitones lower and add KF 5.
    codes = [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14]
    out = []
    for m in range(128):
        s = (m - 2) - 61  # C#4 = MIDI 61 is octave 4, code 0
        octv = 4 + s // 12
        idx = s % 12
        octv = max(0, min(7, octv))
        out.append((octv << 4) | codes[idx])
    return out


def main():
    songs = [("stage", stage_song()), ("boss", boss_song()), ("clear", clear_song())]
    c = ["/* Generated by tools/mkmusic.py. Do not edit. */", '#include "music.h"', ""]
    c.append("const u8 kc_tab[128] = {" + ", ".join(str(v) for v in kc_table()) + "};")
    c.append(f"const u8 voices[{len(VOICE_ORDER)}][25] = {{")
    for name in VOICE_ORDER:
        c.append("    {" + ", ".join(str(v) for v in voice_bytes(VOICES[name])) + "}, /* " + name + " */")
    c.append("};")
    for sname, (chans, voices) in songs:
        loop_lens = []
        for i, ch in enumerate(chans):
            ev = pack(ch)
            if (0xFE, 0) in ch:
                body = ch[ch.index((0xFE, 0)) + 1:]
                loop_lens.append(total(body))
            c.append(f"static const u8 {sname}_ch{i}[] = {{" + ", ".join(f"{n},{l}" for n, l in ev) + "};")
        if loop_lens and len(set(loop_lens)) != 1:
            sys.exit(f"{sname}: loop lengths differ {loop_lens}")
        c.append(f"static const u8 *const {sname}_chs[6] = {{" +
                 ", ".join(f"{sname}_ch{i}" for i in range(6)) + "};")
        c.append(f"static const u8 {sname}_voices[6] = {{" +
                 ", ".join(str(VOICE_ORDER.index(v)) for v in voices) + "};")
    c.append("const u8 *const *const song_chs[] = {0, " + ", ".join(f"{s}_chs" for s, _ in songs) + "};")
    c.append("const u8 *const song_voices[] = {0, " + ", ".join(f"{s}_voices" for s, _ in songs) + "};")
    open(OUT_C, "w").write("\n".join(c) + "\n")
    h = ["/* Generated by tools/mkmusic.py. Do not edit. */", "#ifndef MUSIC_H", "#define MUSIC_H",
         '#include "x68k.h"']
    for i, name in enumerate(VOICE_ORDER):
        h.append(f"#define VOICE_{name.upper()} {i}")
    h += ["extern const u8 kc_tab[128];", f"extern const u8 voices[{len(VOICE_ORDER)}][25];",
          "extern const u8 *const *const song_chs[];", "extern const u8 *const song_voices[];", "#endif", ""]
    open(OUT, "w").write("\n".join(h))
    for sname, (chans, _) in songs:
        print(sname, [total(ch) for ch in chans])


if __name__ == "__main__":
    main()

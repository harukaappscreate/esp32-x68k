#!/usr/bin/env python3
# DEEPER - sky, rings, sprites, characters: everything is computed here, no
# picture comes from anywhere else.
# Copyright (c) 2026 haruka_apps. MIT License.
import math
import sys

import numpy as np

out = sys.argv[1]
font = sys.argv[2]


def x68(c):
    r, g, b = [int(min(255, max(0, v))) >> 3 for v in c]
    return g << 11 | r << 6 | b << 1


BAYER = np.array([[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38],
                  [60, 28, 52, 20, 62, 30, 54, 22], [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25],
                  [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]]) / 64


def planes(img):
    """Numbers 0-15 -> 4 bit planes, one after the other."""
    return b"".join(np.packbits((img >> p) & 1, axis=1).tobytes() for p in range(4))


def noise(rng, h, w, octaves):
    """Smooth noise that repeats at the edges."""
    total, amp = np.zeros((h, w)), 1.0
    for cy, cx in octaves:
        g = rng.random((cy, cx))
        y, x = np.arange(h) * cy / h, np.arange(w) * cx / w
        yi, xi = y.astype(int), x.astype(int)
        fy, fx = y - yi, x - xi
        fy, fx = (fy * fy * (3 - 2 * fy))[:, None], (fx * fx * (3 - 2 * fx))[None, :]
        a, b = g[yi][:, xi], g[yi][:, (xi + 1) % cx]
        c, d = g[(yi + 1) % cy][:, xi], g[(yi + 1) % cy][:, (xi + 1) % cx]
        total += amp * ((a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy)
        amp *= 0.55
    total -= total.min()
    return total / total.max()


SKY = [(0, 0, 0), (8, 4, 24), (18, 8, 44), (32, 14, 66), (52, 22, 88), (80, 32, 104), (118, 48, 112), (160, 78, 120),
       # planet: dark to light
       (8, 18, 40), (16, 48, 84), (36, 92, 130), (96, 156, 184), (190, 226, 232),
       # stars
       (110, 110, 150), (190, 200, 240), (255, 255, 255)]


def sky():
    rng = np.random.default_rng(68000)
    h, w = 256, 512
    n = noise(rng, h, w, [(2, 3), (4, 7), (8, 14), (16, 28), (32, 56)])
    m = noise(rng, h, w, [(1, 2), (3, 5), (6, 11)])
    v = np.clip((n - 0.42) * 2.6, 0, 1) * np.clip(m * 1.5 - 0.25, 0, 1) * 7.6
    d = np.tile(BAYER, (h // 8, w // 8))
    img = np.minimum(7, np.floor(v + d)).astype(np.uint8)
    for i in range(420):
        y, x = rng.integers(h), rng.integers(w)
        b = rng.random()
        img[y, x] = 13 if b < 0.62 else 14 if b < 0.92 else 15
        if b > 0.965:
            for dy, dx in ((0, 1), (1, 0), (0, -1), (-1, 0)):
                img[(y + dy) % h, (x + dx) % w] = 13
    # A planet, lit from the upper left.
    cx, cy, r = 172, 118, 52
    yy, xx = np.mgrid[0:h, 0:w]
    dx, dy = (xx - cx) / r, (yy - cy) / r
    q = dx * dx + dy * dy
    z = np.sqrt(np.clip(1 - q, 0, 1))
    band = 0.10 * np.sin((dy * 0.94 + dx * 0.34) * 17 + 1.6 * np.sin(dx * 3 + dy * 2))
    light = np.clip(-0.62 * dx - 0.45 * dy + 0.42 * z + band, 0, 1) * 4.9
    disc = 8 + np.minimum(4, np.floor(light + d)).astype(np.uint8)
    img = np.where(q < 1, disc, img)
    halo = (q >= 1) & (q < 1.10) & (-0.62 * dx - 0.45 * dy > 0.25) & (d < (1.10 - q) * 7)
    img = np.where(halo, 9, img).astype(np.uint8)
    return img


def rings():
    """Rings that run into the depth when the 15 colours are rotated."""
    yy, xx = np.mgrid[0:288, 0:320]
    dx, dy = xx - 159.5, yy - 143.5
    a = np.arctan2(dy, dx)
    # Eight corners instead of a circle.
    r = np.hypot(dx, dy) * np.cos((a + math.pi / 8) % (math.pi / 4) - math.pi / 8)
    v = 22 * np.log(np.maximum(r, 2)) + 15 * 2 * a / (2 * math.pi)
    side = np.floor((a + math.pi / 8) / (math.pi / 4)).astype(int) & 1
    v = v + side * 7
    img = (np.floor(v).astype(int) % 15 + 1).astype(np.uint8)
    img[r < 9] = 0
    return img


# Sprites: 16 x 16 dots, colours of block 1 (dust, light) and so on.
BLOCK1 = [(0, 0, 0), (40, 50, 80), (80, 100, 150), (130, 160, 210), (190, 215, 245), (255, 255, 255), (20, 60, 110),
          (40, 130, 200), (120, 210, 255), (60, 20, 10), (140, 60, 20), (230, 130, 40), (255, 210, 120), (90, 230, 160),
          (120, 120, 140), (255, 255, 255)]


BLOCK2 = [(0, 0, 0), (50, 20, 30), (100, 24, 24), (160, 40, 20), (214, 74, 20), (246, 122, 28), (255, 176, 52), (255, 222, 110),
          (255, 248, 190), (255, 255, 255)] + [(0, 0, 0)] * 6


def dust():
    pats = []
    for size, top in ((2.6, 5), (1.9, 4), (1.3, 3), (0.9, 2)):
        yy, xx = np.mgrid[0:16, 0:16]
        r = np.hypot(xx - 7.5, yy - 7.5)
        v = np.clip((size + 0.6 - r) / 1.4, 0, 1)
        pats.append(np.round(v * top).astype(np.uint8))
    return pats


def explosion():
    """Four pictures of 32 x 32 dots, colours of block 2."""
    rng = np.random.default_rng(7)
    out = []
    yy, xx = np.mgrid[0:32, 0:32]
    dx, dy = xx - 15.5, yy - 15.5
    a, r = np.arctan2(dy, dx), np.hypot(dx, dy)
    rough = sum(math.pow(0.7, k) * np.sin(a * (3 + 2 * k) + rng.random() * 6 + r * 0.2) for k in range(4))
    lumps = noise(rng, 32, 32, [(5, 5), (9, 9), (16, 16)])
    for size, hole in ((8, 0), (13, 0), (15, 5), (15.5, 10)):
        edge = size + rough * size * 0.10
        v = np.clip((edge - r) / size * 1.7, 0, 1) * (0.62 + 0.6 * lumps)
        if hole:
            v *= np.clip((r - hole * (0.7 + 0.5 * lumps)) / 5, 0, 1)
        out.append(np.clip(np.round(v * 9.4), 0, 9).astype(np.uint8))
    return out


def shots():
    """Two bolts (blue: colours 6-8, 5) and a flame, 16 x 16 dots."""
    yy, xx = np.mgrid[0:16, 0:16]
    r = np.hypot(xx - 7.5, yy - 7.5)
    out = []
    for size in (6.5, 4.2, 2.4):
        v = np.clip((size - r) / size * 1.5, 0, 1)
        p = np.zeros((16, 16), np.uint8)
        for t, c in ((0.05, 6), (0.3, 7), (0.55, 8), (0.85, 5)):
            p[v > t] = c
        out.append(p)
    return out


def sparks():
    """A small flash, 16 x 16 dots, colours of block 2."""
    yy, xx = np.mgrid[0:16, 0:16]
    dx, dy = xx - 7.5, yy - 7.5
    r, a = np.hypot(dx, dy), np.arctan2(dy, dx)
    out = []
    for size, turn in ((3.5, 0.2), (6.5, 0.6), (5.0, 1.0)):
        edge = size * (0.55 + 0.45 * np.cos(a * 4 + turn) ** 2)
        out.append(np.clip(np.round((edge - r) / size * 14), 0, 9).astype(np.uint8))
    return out


def sights():
    """Where the shots go: corners of a square, colour 13."""
    out = []
    for h in (7, 4):
        p = np.zeros((16, 16), np.uint8)
        for sx in (0, 1):
            for sy in (0, 1):
                x, y = (7 - h, 8 + h)[sx], (7 - h, 8 + h)[sy]
                for k in range(3 if h > 5 else 2):
                    p[y, x + (k if sx == 0 else -k)] = 13
                    p[y + (k if sy == 0 else -k), x] = 13
        out.append(p)
    return out


def turned(x, y, a):
    return x * math.cos(a) + y * math.sin(a), y * math.cos(a) - x * math.sin(a)


def dart(x, y, k):
    """Three blades around a burning eye. Returns part (0 none, 1 body, 2
    accent) and brightness."""
    x, y = turned(x, y, k * math.pi / 6)
    r, a = np.hypot(x, y), np.arctan2(x, -y)
    b = (a + math.pi / 3) % (2 * math.pi / 3) - math.pi / 3
    blade = (np.abs(b) * r < 0.30 * (1.02 - r)) & (r < 1)
    part = np.where(blade | (r < 0.34), 1, 0)
    light = np.where(b > 0, 0.85, 0.35) * (0.55 + 0.45 * r)
    part = np.where(r < 0.20, 2, part)
    return part, np.where(r < 0.20, 1 - r * 2.5, light)


def eye(x, y, k):
    x2, y2 = turned(x, y, k * math.pi / 8)
    r = np.hypot(x, y)
    a = np.arctan2(y2, x2)
    b = (a + math.pi / 4) % (math.pi / 2) - math.pi / 4
    part = np.where((np.abs(b) * r < 0.24 * (1.05 - r)) & (r < 1), 1, 0)
    light = np.where(b > 0, 0.7, 0.25) + 0 * r
    z = np.sqrt(np.clip(1 - (r / 0.66) ** 2, 0, 1))
    ball = np.clip(0.2 + 0.75 * (-0.45 * x / 0.66 - 0.6 * y / 0.66 + 0.6 * z), 0, 1)
    part, light = np.where(r < 0.66, 1, part), np.where(r < 0.66, ball, light)
    return np.where(r < 0.33, 2, part), np.where(r < 0.33, np.clip(1.15 - r * 3.2, 0, 1), light)


def gunship(x, y, k):
    x, y = turned(x, y, (0, 0.14, 0, -0.14)[k])
    part, light = np.zeros_like(x, int), np.zeros_like(x)

    def put(where, p, l):
        nonlocal part, light
        part, light = np.where(where, p, part), np.where(where, l, light)

    put((np.abs(y - 0.06 * np.abs(x)) < 0.13) & (np.abs(x) < 0.95), 1, 0.62 - y * 2)
    for s in (-1, 1):
        q = np.hypot(x - s * 0.72, y - 0.12)
        put(q < 0.27, 1, np.clip(0.75 - (y - 0.12) * 2.2, 0, 1))
        put(q < 0.15, 2, np.clip(1.1 - q * 5, 0, 1))
    q = np.hypot(x / 0.36, (y + 0.05) / 0.44)
    put(q < 1, 1, np.clip(0.9 - (y + 0.3) * 1.3 - 0.35 * np.abs(x) / 0.36, 0, 1))
    put((np.abs(x) < 0.20 - (y + 0.30) * 0.35) & (y > -0.30) & (y < -0.02), 2, 0.55 - y)
    return part, light


def enemies():
    """For every kind: 4 positions of 32 x 32 dots in 2 sizes, then 2
    positions of 16 x 16 dots in 4 sizes."""
    out = []
    for shape in (dart, eye, gunship):
        for cell, sizes, turns in ((32, (15.5, 10.5), (0, 1, 2, 3)), (16, (7.8, 5.6, 3.9, 2.4), (0, 2))):
            for size in sizes:
                for k in turns:
                    n = 6
                    c = (np.arange(cell * n) + 0.5) / n - cell / 2
                    y, x = np.meshgrid(c / size, c / size, indexing="ij")
                    part, light = shape(x, y, k)
                    blocks = lambda m: m.reshape(cell, n, cell, n).swapaxes(1, 2).reshape(cell, cell, n * n)
                    p, l = blocks(part), blocks(np.clip(light, 0, 1))
                    body, accent = (p == 1).sum(2), (p == 2).sum(2)
                    img = np.zeros((cell, cell), np.uint8)
                    ml = np.where(p == 1, l, 0).sum(2) / np.maximum(body, 1)
                    ma = np.where(p == 2, l, 0).sum(2) / np.maximum(accent, 1)
                    on = body + accent > n * n * 0.42
                    img[on] = (1 + np.round(ml * 8))[on]
                    glow = on & (accent > body)
                    img[glow] = (10 + np.round(ma * 4))[glow]
                    if cell == 16:
                        out.append(img)
                    else:
                        out += [img[y : y + 16, x : x + 16] for y in (0, 16) for x in (0, 16)]
    return out


def kind(body, accent):
    """15 colours of an enemy: 9 of the body, 5 of what glows."""
    def mix(stops, n):
        o = []
        for i in range(n):
            t = i / (n - 1) * (len(stops) - 1)
            k = min(int(t), len(stops) - 2)
            o.append(tuple(a + (b - a) * (t - k) for a, b in zip(stops[k], stops[k + 1])))
        return o
    return [(0, 0, 0)] + mix(body, 9) + mix(accent, 5) + [(255, 255, 255)]


ENEMY_COLOURS = [
    kind([(40, 4, 14), (170, 20, 30), (255, 120, 90)], [(255, 120, 20), (255, 240, 120), (255, 255, 255)]),
    kind([(6, 26, 34), (30, 110, 120), (170, 240, 230)], [(160, 0, 90), (255, 60, 160), (255, 220, 240)]),
    kind([(34, 22, 8), (150, 104, 40), (255, 226, 150)], [(20, 90, 200), (90, 210, 255), (240, 255, 255)]),
]
# The shots of the enemies are ours in other colours: 5-8 are used.
HOSTILE = [(0, 0, 0)] * 5 + [(255, 255, 230), (110, 20, 10), (240, 90, 20), (255, 210, 80)] + [(0, 0, 0)] * 7


def letters(c):
    return [(0, 0, 0), (16, 20, 44)] + [tuple(v // 3 for v in c)] * 12 + [(0, 0, 0), c]


CITY = [(0, 0, 0), (6, 6, 22), (10, 8, 32), (18, 10, 44), (30, 14, 58), (46, 18, 70), (70, 24, 80), (104, 34, 84), (150, 52, 78),
        (206, 92, 72), (62, 26, 78), (46, 20, 66), (32, 14, 52), (20, 10, 38), (12, 6, 26), (220, 220, 255)]


# The Japanese name, 16 x 16 dots each, from the Shinonome font (shnmk16.bdf,
# public domain, The Electronic Font Open Laboratory).
KANJI = [
    "010002001ffc1084149412a41ffc11c412a4149c188411047fff01400630780e",
    "0000000000000000060009001080204040200018000600000000000000000000",
    "0000000000000000000000000000000000000000000000002000100008000800",
    "0200020002001fc00200020004603f80040004040404040402080110 00e00000",
    "0000000000000000000000000000000001f00e08000800080010006001800000",
    "00000400040002000200010c013000c0010002000400080008000400 03fc0000",
]


def kanji():
    out = []
    for h in KANJI:
        bits = np.unpackbits(np.frombuffer(bytes.fromhex(h.replace(" ", "")), np.uint8)).reshape(16, 16)
        p = np.zeros((16, 16), np.uint8)
        p[1:, 1:][bits[:-1, :-1] == 1] = 1
        p[bits == 1] = 15
        out.append(p)
    return out


def pack(p8):
    """8 x 8 dots, 4 bits each -> 16 words."""
    return [int(p8[y, x]) << 12 | int(p8[y, x + 1]) << 8 | int(p8[y, x + 2]) << 4 | int(p8[y, x + 3]) for y in range(8) for x in (0, 4)]


def main():
    s, r = sky(), rings()
    open(f"{out}/sky.bin", "wb").write(planes(s))
    open(f"{out}/rings.bin", "wb").write(planes(r))
    words = []
    # Patterns 0-23 (as 16 x 16): 96 characters of 8 x 8, colour 15 with a
    # shadow of colour 1.
    f = np.frombuffer(open(font, "rb").read(), np.uint8).reshape(96, 8)
    for g in f:
        bits = np.unpackbits(g[:, None], axis=1)
        p = np.zeros((8, 8), np.uint8)
        p[1:, 1:][bits[:-1, :-1] == 1] = 1
        p[bits == 1] = 15
        if len(words) // 16 >= 94:  # full and empty box of the strength bars
            p[:] = 0
            p[1:7, 0:7] = 15 if len(words) // 16 == 95 else 2
        words += pack(p)
    big = [e[y : y + 16, x : x + 16] for e in explosion() for y in (0, 16) for x in (0, 16)]
    small = dust() + shots() + big + sparks() + sights()
    first_enemy = 24 + len(small)
    foes = enemies()
    for p in small + foes + kanji():
        for q in (p[:8, :8], p[8:, :8], p[:8, 8:], p[8:, 8:]):
            words += pack(q)
    pal = [x68(c) for c in SKY + BLOCK1 + BLOCK2 + sum(ENEMY_COLOURS, []) + HOSTILE + letters((90, 220, 255)) + letters((255, 70, 60)) + letters((255, 220, 90))]
    pal += [0] * (256 - len(pal))
    n = len(words) // 64
    open(f"{out}/art.h", "w").write(f"""/* Made by tools/mkart.py. */
#ifndef ART_H
#define ART_H
#include "x68k.h"
#define ART_PATTERNS {n}
#define ART_DUST 24 /* 4 sizes, near to far */
#define ART_SHOT 28 /* 3 sizes */
#define ART_FIRE 31 /* 4 pictures of 4 patterns */
#define ART_SPARK 47 /* 3 pictures */
#define ART_SIGHT 50 /* 2 sizes */
#define ART_ENEMIES {first_enemy}
#define ART_PER_ENEMY {len(foes) // 3}
#define ART_KANJI {first_enemy + len(foes)} /* 6 characters */
extern const u16 art_patterns[ART_PATTERNS * 64];
extern const u16 art_palette[256]; /* text: 0-15, sprites: from 16 on */
extern const u16 art_city[16];     /* text, for the city */
extern const u8 art_sky[65536], art_rings[46080];
#endif
""")
    open(f"{out}/art.c", "w").write('/* Made by tools/mkart.py. */\n#include "art.h"\n'
        f"const u16 art_patterns[ART_PATTERNS * 64] = {{{','.join(map(str, words))}}};\n"
        f"const u16 art_palette[256] = {{{','.join(map(str, pal))}}};\n"
        f"const u16 art_city[16] = {{{','.join(str(x68(c)) for c in CITY)}}};\n")
    assert n <= 192, n
    sine = [int(round(127 * math.sin(2 * math.pi * i / 256))) for i in range(256)]
    open(f"{out}/sine.h", "w").write(f"/* Made by tools/mkart.py. */\ns8 sine[256] = {{{','.join(map(str, sine))}}};\n")
    try:
        from PIL import Image
        sheet = Image.new("RGB", (8 * 17 * 3, 15 * 17 * 3))
        for i, p in enumerate(foes):
            c = ENEMY_COLOURS[i // (len(foes) // 3)]
            im = Image.new("RGB", (16, 16))
            im.putdata([tuple(int(q) for q in c[v]) if v else (20, 20, 40) for v in p.flatten()])
            sheet.paste(im.resize((48, 48), 0), (i % 8 * 51, i // 8 * 51))
        sheet.save(f"{out}/enemies.png")
        pl = [v for c in SKY for v in c] + [0] * 720
        for name, im in (("sky", s), ("rings", r)):
            q = Image.fromarray(im)
            q.putpalette(pl if name == "sky" else [v for i in range(256) for v in (i * 17 % 256,) * 3])
            q.save(f"{out}/{name}.png")
    except ImportError:
        pass


main()

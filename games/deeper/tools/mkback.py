#!/usr/bin/env python3
# DEEPER - still pictures that move because their colours do: the tunnel and
# the fractal. Copyright (c) 2026 haruka_apps. MIT License.
import math
import sys

import numpy as np

import world

out = sys.argv[1]

# ---------------------------------------------------------------- the tunnel
# Eight walls. Colour number = 1 + ring * 8 + kind of wall * 4 + strip, ring 0
# is the nearest one, strip 0 the middle of a wall. One quarter is enough.
RINGS = 28
INNER, OUTER = 9.0, 366.0
c = np.arange(256) + 0.5
dy, dx = np.meshgrid(c, c, indexing="ij")
flat, slant = np.maximum(dx, dy), (dx + dy) / math.sqrt(2)
r = np.maximum(flat, slant)
across = np.where(flat >= slant, np.minimum(dx, dy) / flat, np.abs(dx - dy) / (dx + dy)) / math.tan(math.pi / 8)
strip = np.clip((across * 4).astype(int), 0, 3)
ring = RINGS - 1 - np.floor(np.log(np.maximum(r, INNER) / INNER) / math.log(OUTER / INNER) * RINGS)
ring = np.clip(ring, 0, RINGS - 1).astype(int)
quarter = 1 + ring * 8 + np.where(flat >= slant, 0, 4) + strip
quarter[r < INNER] = 0
runs = bytearray()
for row in quarter:
    x = 0
    while x < 256:
        n = x
        while n < 256 and row[n] == row[x] and n - x < 255:
            n += 1
        runs += bytes((n - x, row[x]))
        x = n
open(f"{out}/tunnel.bin", "wb").write(runs)

# 64 rings of 8 strips: which of 16 materials.
rng = np.random.default_rng(5)
walls = np.zeros((64, 8), int)
for y in range(64):
    for x in range(8):
        side, s = x >> 2, x & 3
        v = 2 + (y // 4 + side * 3 + (y // 8) * s) % 3 + (rng.random() < 0.15)
        if s == 3:
            v = 1
        if side == 0 and s == 0:
            v = 9 if y % 8 < 5 else 1  # a band of light
        if side == 1 and s == 1 and y % 4 < 2:
            v = 7
        if y % 16 == 0:
            v = 12
        if y % 16 in (1, 15):
            v = 6
        if y % 32 in (5, 6, 7) and side == 1 and s < 2:
            v = 14
        walls[y, x] = v
COOL = [(0, 0, 0), (10, 10, 30), (26, 30, 66), (36, 44, 92), (48, 60, 120), (62, 78, 146), (90, 110, 176), (30, 90, 150),
        (40, 160, 200), (70, 210, 255), (120, 230, 255), (180, 250, 255), (235, 250, 255), (255, 170, 60), (255, 90, 50), (255, 255, 255)]
FIRE = [(0, 0, 0), (30, 6, 4), (74, 18, 8), (96, 26, 10), (120, 36, 12), (150, 50, 16), (190, 74, 22), (210, 90, 20),
        (240, 130, 30), (255, 180, 60), (255, 210, 100), (255, 236, 150), (255, 252, 220), (255, 170, 60), (255, 90, 50), (255, 255, 255)]


def shades(colours, back):
    """All materials at every ring: darker with the distance; back: bright in
    the depth instead (the fire that follows)."""
    rows = []
    for k in range(RINGS):
        f = (k / (RINGS - 1)) ** 1.5
        row = []
        for m in colours:
            if back:
                m = tuple(a + (b - a) * f for a, b in zip(m, (255, 240, 190)))
            else:
                m = tuple(a * (1 - 0.94 * f) for a in m)
            row.append(world.x68(m))
        rows.append(row)
    return rows


# --------------------------------------------------------------- the fractal
# A Julia set: 384 x 384 dots. It looks the same upside down, so that the
# upper half is enough. Colour number: how fast a point leaves, 1-199.
COLOURS = 199
w = 384
xs = (np.arange(w) - w / 2 + 0.5) / (w / 2) * 0.8
ys = (np.arange(w // 2) - w / 2 + 0.5) / (w / 2) * 0.8
x, y = np.meshgrid(xs, ys)
z = x + 1j * y
k = np.zeros(z.shape)
alive = np.ones(z.shape, bool)
C = 0.355 + 0.355j
for i in range(1, 1200):
    z[alive] = z[alive] ** 2 + C
    gone = alive & (np.abs(z) > 30)
    k[gone] = i + 1 - np.log2(np.log(np.abs(z[gone])) / math.log(30))
    alive &= ~gone
k[alive] = 1200
v = np.log(np.maximum(k, 1)) * 90
picture = (1 + np.floor(v) % COLOURS).astype(np.uint8)
open(f"{out}/fractal.bin", "wb").write(picture.tobytes())
stops = [(4, 2, 20), (20, 10, 80), (50, 30, 170), (60, 140, 230), (180, 240, 255), (255, 255, 255), (255, 190, 120), (230, 60, 110),
         (110, 10, 110), (30, 4, 50), (4, 2, 20)]
flow = []
for i in range(COLOURS):
    t = i / COLOURS * (len(stops) - 1)
    a = int(t)
    flow.append(world.x68(tuple(0.8 * (p + (q - p) * (t - a)) for p, q in zip(stops[a], stops[a + 1]))))

array = lambda rows: ",".join("{%s}" % ",".join(map(str, r)) for r in rows)
open(f"{out}/back.h", "w").write(f"""/* Made by tools/mkback.py. */
#ifndef BACK_H
#define BACK_H
#include "x68k.h"
#define TUNNEL_RINGS {RINGS}
extern const u8 back_tunnel[]; /* runs (length, colour) for the lower right quarter */
extern const u8 back_walls[64][8];
extern const u16 back_shades[2][TUNNEL_RINGS][16]; /* forwards; back through the fire */
#define FRACTAL_SIZE {w}
#define FRACTAL_COLOURS {COLOURS}
extern const u8 back_fractal[]; /* the upper half */
extern const u16 back_flow[FRACTAL_COLOURS * 2];
#endif
""")
open(f"{out}/back.c", "w").write('/* Made by tools/mkback.py. */\n#include "back.h"\n'
    f"const u8 back_walls[64][8] = {{{array(walls)}}};\n"
    f"const u16 back_shades[2][TUNNEL_RINGS][16] = {{{{{array(shades(COOL, 0))}}},{{{array(shades(FIRE, 1))}}}}};\n"
    f"const u16 back_flow[FRACTAL_COLOURS * 2] = {{{','.join(map(str, flow + flow))}}};\n")
print(f"tunnel: {len(runs)} bytes, fractal: {picture.size} bytes")
try:
    from PIL import Image
    f = np.array([[(c >> 6 & 31) * 8, (c >> 11 & 31) * 8, (c >> 1 & 31) * 8] for c in flow], np.uint8)
    full = np.concatenate([picture, picture[::-1, ::-1]])
    a = Image.fromarray(f[full - 1])
    sh = np.array(shades(COOL, 0))
    p = np.array([[(v >> 6 & 31) * 8, (v >> 11 & 31) * 8, (v >> 1 & 31) * 8] for v in range(65536)], np.uint8)
    pal = np.zeros(256, int)
    for n in range(RINGS):
        for q in range(8):
            pal[1 + n * 8 + q] = sh[n][walls[(n + 3) % 64, q]]
    whole = np.block([[quarter[::-1, ::-1], quarter[::-1]], [quarter[:, ::-1], quarter]])
    b = Image.fromarray(p[pal[whole]])
    s = Image.new("RGB", (900, 512))
    s.paste(a, (0, 0))
    s.paste(b, (388, 0))
    s.save(f"{out}/back.png")
except ImportError:
    pass

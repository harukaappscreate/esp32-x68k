#!/usr/bin/env python3
# DEEPER - the liquid metal: a sphere of triangles, its waves, its colours.
# Copyright (c) 2026 haruka_apps. MIT License.
import math
import sys

import numpy as np

FREQ = 3  # every side of an icosahedron is divided into this many parts
# Direction and number of waves around the body.
WAVES = [((0.80, 0.52, 0.30), 2.6), ((-0.36, 0.74, 0.57), 3.7), ((0.42, -0.31, 0.85), 5.1)]


def sphere(freq):
    g = (1 + 5 ** 0.5) / 2
    v = [(-1, g, 0), (1, g, 0), (-1, -g, 0), (1, -g, 0), (0, -1, g), (0, 1, g), (0, -1, -g), (0, 1, -g), (g, 0, -1), (g, 0, 1), (-g, 0, -1), (-g, 0, 1)]
    f = [(0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4), (11, 10, 2), (10, 7, 6), (7, 1, 8),
         (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8), (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10), (8, 6, 7), (9, 8, 1)]
    v = np.array(v, float)
    pts, index, tris = [], {}, []

    def point(p):
        p = p / np.linalg.norm(p)
        k = tuple(np.round(p, 5) + 0.0)
        if k not in index:
            index[k] = len(pts)
            pts.append(p)
        return index[k]

    for a, b, c in f:
        a, b, c = v[a], v[b], v[c]
        row = [[point(a + (b - a) * i / freq + (c - a) * j / freq) for j in range(freq - i + 1)] for i in range(freq + 1)]
        for i in range(freq):
            for j in range(freq - i):
                tris.append((row[i][j], row[i + 1][j], row[i][j + 1]))
                if j < freq - i - 1:
                    tris.append((row[i + 1][j], row[i + 1][j + 1], row[i][j + 1]))
    # Opposite points next to each other: they are turned together.
    order = []
    for i, p in enumerate(pts):
        if i in order:
            continue
        o = index[tuple(np.round(-p, 5) + 0.0)]
        order += [i, o]
    at = {p: i for i, p in enumerate(order)}
    return [pts[i] for i in order], [tuple(at[i] for i in t) for t in tris]


def ramp(stops):
    """256 colours that end where they begin."""
    out = np.zeros((256, 3))
    stops = stops + [(256, stops[0][1])]
    for (a, c), (b, d) in zip(stops, stops[1:]):
        for i in range(a, b):
            t = (i - a) / (b - a)
            out[i] = np.array(c) + (np.array(d) - np.array(c)) * t
    return out


# Top of the body ... horizon ... bottom.
RAMPS = [
    # chrome
    [(0, (2, 4, 14)), (34, (10, 28, 84)), (74, (44, 112, 200)), (108, (186, 228, 255)), (120, (255, 255, 255)), (125, (26, 16, 24)),
     (146, (92, 60, 44)), (180, (206, 168, 122)), (200, (255, 246, 214)), (212, (84, 70, 90)), (236, (18, 16, 36))],
    # gold
    [(0, (14, 4, 2)), (34, (90, 34, 6)), (74, (214, 126, 24)), (108, (255, 226, 126)), (120, (255, 255, 236)), (125, (40, 12, 6)),
     (146, (120, 52, 12)), (180, (236, 160, 48)), (200, (255, 244, 180)), (212, (120, 54, 20)), (236, (36, 12, 6))],
    # blood
    [(0, (6, 0, 10)), (34, (60, 4, 48)), (74, (190, 20, 66)), (108, (255, 130, 120)), (120, (255, 246, 240)), (125, (20, 2, 20)),
     (146, (70, 10, 60)), (180, (200, 40, 90)), (200, (255, 190, 170)), (212, (90, 16, 60)), (236, (20, 2, 24))],
]
RINGS = [(5, 5, 22), (46, 50, 138)]


def x68(c):
    r, g, b = [int(min(255, max(0, v))) >> 3 for v in c]
    return max(2, g << 11 | r << 6 | b << 1)


def main(out):
    pts, tris = sphere(FREQ)
    waves = []
    for d, m in WAVES:
        d = np.array(d) / np.linalg.norm(d)
        waves.append((d, m))
    rows = []
    for p in pts:
        q = [int(round(v * 16384)) for v in p]
        o = [int(round((d @ p) * m * 32 / (2 * math.pi))) % 32 * 8 for d, m in waves]
        rows.append("{%s}" % ",".join(map(str, q + o)))
    faces = []
    for a, b, c in tris:
        n = np.cross(pts[b] - pts[a], pts[c] - pts[a])
        if n @ pts[a] > 0:
            b, c = c, b
        faces.append((a, b, c))
    # Colour number from the direction of the surface: 1.0 is 64.
    up = []
    for i in range(256):
        n = (i if i < 128 else i - 256) / 64
        e = max(-1.0, min(1.0, n))
        s = 122 + 88 * (0.55 * e + 0.45 * math.sin(e * math.pi / 2)) + (n - e) * 20
        up.append(max(36, min(210, int(round(s)))))  # with the sides: 21-225, the rest is for the fighter
    side = [int(round(15 * math.sin((i if i < 128 else i - 256) / 64 * 2.4 + 0.5))) for i in range(256)]
    with open(f"{out}/metal_data.h", "w") as h:
        h.write(f"""/* Made by tools/mkmetal.py. */
#ifndef METAL_DATA_H
#define METAL_DATA_H
#include "x68k.h"
#define METAL_POINTS {len(pts)}
#define METAL_FACES {len(tris)}
#define METAL_RAMPS {len(RAMPS)}
/* Direction (* 16384), where the 3 waves are there (* 8). */
extern const s16 metal_points[METAL_POINTS][6];
/* Numbers of the points (* 8), clockwise as seen from outside; -1 ends. */
extern const s16 metal_faces[METAL_FACES * 3 + 1];
extern const s16 metal_waves[3][4]; /* direction (* 16384), strength of the slope (* 256) */
extern const s16 metal_up[256], metal_side[256];
extern const u16 metal_ramps[METAL_RAMPS][512];
extern const u16 metal_rings[8][30]; /* by brightness */
#endif
""")
    with open(f"{out}/metal_data.c", "w") as c:
        c.write('/* Made by tools/mkmetal.py. */\n#include "metal_data.h"\n')
        c.write("const s16 metal_points[METAL_POINTS][6] = {%s};\n" % ",".join(rows))
        c.write("const s16 metal_faces[METAL_FACES * 3 + 1] = {%s,-1};\n" % ",".join(str(i * 8) for f in faces for i in f))
        c.write("const s16 metal_waves[3][4] = {%s};\n" % ",".join(
            "{%s,%d}" % (",".join(str(int(round(v * 16384))) for v in d), round(m * 256)) for d, m in waves))
        c.write("const s16 metal_up[256] = {%s};\n" % ",".join(map(str, up)))
        c.write("const s16 metal_side[256] = {%s};\n" % ",".join(map(str, side)))
        c.write("const u16 metal_ramps[METAL_RAMPS][512] = {%s};\n" % ",".join(
            "{%s}" % ",".join(str(x68(p)) for p in np.concatenate([ramp(r)] * 2)) for r in RAMPS))
        rows = []
        for level in range(8):  # brighter and brighter
            ring = []
            for i in range(30):
                t = 0.5 + 0.5 * math.cos(2 * math.pi * i / 15)
                t = t ** 2.2 * (1 + level * 0.12) + level * 0.03
                ring.append(x68(tuple(a + (b - a) * t for a, b in zip(*RINGS))))
            rows.append("{%s}" % ",".join(map(str, ring)))
        c.write("const u16 metal_rings[8][30] = {%s};\n" % ",".join(rows))
    print(f"metal: {len(pts)} points, {len(tris)} triangles")


main(sys.argv[1])

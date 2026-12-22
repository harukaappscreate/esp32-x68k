#!/usr/bin/env python3
# DEEPER - scene 2, the city: two streets, a turn, and a shaft into the
# depth. Copyright (c) 2026 haruka_apps. MIT License.
import random
import sys

import world
from world import DECAL, RAMPS, RUN, SMALL, STOPS, box, face

TOWER, GLASS, ROAD, NEON, LIT, COLD, SHAFT = range(6, 13)
CITY = {**RAMPS, TOWER: (127, 40), GLASS: (167, 28), ROAD: (195, 14), NEON: (209, 12), LIT: (221, 4), COLD: (225, 4), SHAFT: (229, 24)}
HAZE = (62, 26, 78)
COLOURS = {
    **STOPS,
    TOWER: [HAZE, (50, 34, 90), (52, 52, 108), (84, 84, 134), (150, 140, 176)],
    GLASS: [HAZE, (34, 28, 76), (18, 42, 84), (24, 78, 112), (70, 140, 160)],
    ROAD: [HAZE, (40, 24, 62), (26, 22, 48), (34, 32, 58)],
    NEON: [(255, 40, 140), (255, 90, 190), (70, 230, 255), (120, 255, 210), (255, 170, 40), (255, 236, 120)],
    LIT: [(196, 120, 60), (255, 214, 130)],
    COLD: [(70, 120, 170), (170, 220, 240)],
    SHAFT: [(2, 2, 10), (14, 10, 40), (40, 20, 84), (110, 40, 150), (255, 120, 220)],
}

STREETS = ((-900, -3900, 3450), (900, -900, 3450))
HALF = 290
rng = random.Random(41)


def strip(x, side, z0, z1, y0, y1, mat, shade):
    """A plate on the front of a house: side -1 looks to +x, 1 to -x."""
    x = x - side * 2
    face([(x, y0, z0), (x, y0, z1), (x, y1, z1), (x, y1, z0)], mat, DECAL, shade, (x + side * 100, (y0 + y1) / 2, (z0 + z1) / 2))


def end(x0, x1, z, back, y0, y1, mat, shade):
    """A plate on an end of a house. back: 1 if it looks to +z."""
    z = z + (2 if back else -2)
    face([(x0, y0, z), (x1, y0, z), (x1, y1, z), (x0, y1, z)], mat, DECAL, shade, ((x0 + x1) / 2, (y0 + y1) / 2, z + (-100 if back else 100)))


def house(x, side, z0, z1, h, ahead):
    """One house at a street. x: its front, side: 1 to the right of the
    street, -1 to the left. ahead: 1 if one flies towards +z."""
    depth = 240
    mat = rng.choice((TOWER, TOWER, GLASS))
    xa, xb = (x, x + depth) if side > 0 else (x - depth, x)
    box(xa, xb, 0, h, z0, z1, mat, TOWER)
    lit = rng.choice((world.WINDOW, LIT, COLD, COLD))
    style = rng.random()
    if style < 0.45:  # rows of windows
        y = rng.choice((50, 80))
        while y < h - 40:
            strip(x, side, z0 + 24, z1 - 24, y, y + 16, lit, rng.randrange(4))
            y += rng.choice((64, 90, 130))
    elif style < 0.75:  # columns
        for k in range(rng.choice((2, 3))):
            z = z0 + (z1 - z0) * (k + 0.6) / 3.2
            strip(x, side, z, z + 22, 60, h - 40, lit, rng.randrange(4))
    else:  # a dark entrance and a sign
        strip(x, side, z0 + 50, z1 - 50, 10, 130, GLASS, 4)
        strip(x, side, z0 + 40, z1 - 40, h * 0.55, h * 0.55 + 70, NEON, rng.randrange(12))
    # The end that comes towards us.
    z, back = (z0, 0) if ahead > 0 else (z1, 1)
    for k in range(rng.choice((1, 2, 3))):
        a = xa + 30 + k * 66
        end(a, a + 34, z, back, 40, h - 40, lit, rng.randrange(4))
    # Some have a sign that stands out over the street.
    if rng.random() < 0.40:
        y = rng.randrange(60, max(61, int(min(h, 520)) - 90))
        a, b = (x - 78, x - 6) if side > 0 else (x + 6, x + 78)
        zz = z0 + 40
        c = rng.randrange(12)
        for s in (0, 1):
            face([(a, y, zz + s * 14), (b, y, zz + s * 14), (b, y + 110, zz + s * 14), (a, y + 110, zz + s * 14)], NEON, SMALL, c, ((a + b) / 2, y, zz + 7))
    # A step at the top.
    if h > 330 and rng.random() < 0.7:
        box(xa + 40, xb - 40, h, h + 90, z0 + 40, z1 - 40, mat, TOWER, 0.1, flags=SMALL)


def build():
    for (cx, z_from, z_to), ahead in zip(STREETS, (1, -1)):
        for side in (-1, 1):
            z = z_from
            while z < z_to - 200:
                length = rng.randrange(460, 800)
                z1 = min(z + length, z_to)
                h = rng.choice((150, 200, 240, 280, 340, 420, 560))
                house(cx + side * (HALF + rng.choice((0, 0, 20, 44))), side, z, z1, h, ahead)
                z = z1 + rng.choice((60, 110, 160))
        # Lights on the road; the road itself is part of the sky.
        z = z_from
        k = 0
        while z < 3900:
            z1 = min(z + 520, 3900)
            for j in range(3):
                a = z + 60 + j * 170
                if a + 70 < z1:
                    face([(cx - 8, 1, a), (cx + 8, 1, a), (cx + 8, 1, a + 70), (cx - 8, 1, a + 70)], RUN, DECAL, (k * 3 + j) * 2 % 14, (cx, -100, a))
            z = z1
            k += 1
        # Bridges.
        for z, y in (((-1700, 300), (300, 130), (1500, 330)) if ahead > 0 else ((2500, 360), (1000, 300))):
            box(cx - HALF - 40, cx + HALF + 40, y, y + 46, z, z + 90, TOWER, GLASS)
            face([(cx - HALF - 40, y, z), (cx + HALF + 40, y, z), (cx + HALF + 40, y, z + 90), (cx - HALF - 40, y, z + 90)], ROAD, 0, 4, (cx, y + 60, z + 45))
            zz, back = (z, 0) if ahead > 0 else (z + 90, 1)
            end(cx - HALF, cx + HALF, zz, back, y + 14, y + 26, NEON, rng.randrange(12))
    # The cross street at the far end.
    for x0 in range(-1300, 1300, 330):
        h = rng.choice((220, 300, 420, 560))
        box(x0, x0 + 300, 0, h, 3900, 4060, rng.choice((TOWER, GLASS)), TOWER)
        for k in range(3):
            end(x0 + 40 + k * 84, x0 + 74 + k * 84, 3900, 0, 80, h - 70, rng.choice((LIT, COLD, world.WINDOW)), rng.randrange(4))
    # Behind the first street and at the end of the second one.
    box(560, 1240, 0, 480, -1300, -900, TOWER, TOWER)
    for k in range(5):
        end(600 + k * 125, 660 + k * 125, -900, 1, 80, 420, NEON, (k * 5) % 12)
    # The shaft; the road hides it as long as it is far away.
    world.exists[0] = 57 * 12
    face([(900 - HALF, 0, -376), (900 + HALF, 0, -376), (900 + HALF, 0, 700), (900 - HALF, 0, 700)], SHAFT, 0, 1, (900, -100, 0))
    x0, x1, z0, z1 = 900 - HALF - 50, 900 + HALF + 50, -900, -380
    y = 0
    for k in range(5):
        yy = y - 280
        c = (900, (y + yy) / 2, (z0 + z1) / 2)
        for a, b in (((x0, z0), (x1, z0)), ((x1, z0), (x1, z1)), ((x1, z1), (x0, z1)), ((x0, z1), (x0, z0))):
            face([(a[0], y, a[1]), (b[0], y, b[1]), (b[0], yy, b[1]), (a[0], yy, a[1])], SHAFT, 0, max(1, 14 - k * 3 + k % 2 * 3), c, True)
            m = 0.16
            p = [a[0] + (b[0] - a[0]) * m, a[1] + (b[1] - a[1]) * m]
            q = [a[0] + (b[0] - a[0]) * (1 - m), a[1] + (b[1] - a[1]) * (1 - m)]
            n = ((900 - (a[0] + b[0]) / 2), ((z0 + z1) / 2 - (a[1] + b[1]) / 2))
            l = (n[0] ** 2 + n[1] ** 2) ** 0.5
            o = (n[0] / l * 2, n[1] / l * 2)
            face([(p[0] + o[0], y - 100, p[1] + o[1]), (q[0] + o[0], y - 100, q[1] + o[1]), (q[0] + o[0], y - 134, q[1] + o[1]), (p[0] + o[0], y - 134, p[1] + o[1])],
                 RUN, DECAL, k * 2 % 14, c, True)
        y = yy
    face([(x0, y, z0), (x1, y, z0), (x1, y, z1), (x0, y, z1)], SHAFT, 0, 0, (900, y - 100, -640))


FLIGHT = [
    (0, -900, 1250, -4700, -900, 250, -2300, 0),
    (6, -900, 560, -3500, -900, 260, -2000, 0),
    (12, -960, 210, -2300, -860, 200, -1000, -12),
    (18, -850, 270, -1150, -940, 260, 100, 14),
    (24, -930, 440, 0, -880, 330, 1200, -8),
    (30, -880, 250, 1200, -900, 200, 2400, 8),
    (36, -850, 260, 2500, -350, 300, 3650, 24),
    (41, -350, 330, 3560, 650, 300, 3700, 34),
    (46, 480, 330, 3640, 960, 280, 2900, 30),
    (50, 890, 280, 3000, 900, 200, 1800, 8),
    (55, 860, 180, 1750, 930, 180, 500, -10),
    (59, 920, 300, 560, 900, 60, -500, 0),
    (62, 900, 260, -260, 900, -500, -640, 0),
    (64, 900, -260, -600, 900, -1300, -660, 0),
]

if __name__ == "__main__":
    build()
    world.write("city", sys.argv[1], sys.argv[2], FLIGHT, 560, CITY, COLOURS, light=(0.55, 0.35, -0.25), base=0.52, grid=(4, 5, 5),
                plain=(world.GLOW, world.WINDOW, RUN, NEON, LIT, COLD), far=3100, thick=(TOWER, GLASS, ROAD))

#!/usr/bin/env python3
# DEEPER - the battleship: its shape and the flight of the camera.
# Copyright (c) 2026 haruka_apps. MIT License.
import sys

import numpy as np

import world
from world import DARK, DECAL, GLOW, RED, RUN, SMALL, STEEL, WINDOW, box, face, loft, ring


def hull(z, w, top, mid, low, keel):
    # Right side upwards, over the deck, down the left side.
    return [(w * 0.30, -keel, z), (w * 0.88, -low, z), (w, mid, z), (w * 0.55, top, z),
            (-w * 0.55, top, z), (-w, mid, z), (-w * 0.88, -low, z), (-w * 0.30, -keel, z)]


HULL = [hull(-2000, 250, 130, 20, 90, 130), hull(-1750, 350, 170, 20, 120, 190), hull(-1300, 346, 168, 20, 118, 188),
        hull(-900, 330, 160, 20, 110, 180), hull(-450, 316, 150, 16, 106, 170), hull(0, 300, 140, 10, 100, 160),
        hull(400, 286, 130, 6, 96, 146), hull(800, 270, 120, 0, 90, 130), hull(1000, 190, 80, 0, 60, 80)]


def build():
    loft(HULL, [DARK, STEEL, STEEL, STEEL, STEEL, STEEL, DARK, DARK], DARK, DARK, plates=1.4)
    # Plates, vents and markings on the hull.
    for s in (1, -1):
        for z in (-1690, -1240, -860, -400, 60, 470):
            panel(s, 2, z + 30, z + 190, 0.18, 0.62, DARK, 5)
            panel(s, 2, z + 30, z + 190, 0.72, 0.84, STEEL, 9)
            for k in range(3):
                panel(s, 2, z + 220 + k * 28, z + 234 + k * 28, 0.22, 0.58, DARK, 2)
        for z in (-1500, -640, 220):
            panel(s, 2, z, z + 26, 0.0, 1.0, RED, 15)
            panel(s, 3, z + 60, z + 300, 0.08, 0.20, DARK, 6)
        for z in (-1600, -1000, -400, 200):
            panel(s, 1, z, z + 220, 0.35, 0.75, DARK, 9)
    # Two prongs with the main gun between them.
    for s in (1, -1):
        def sec(z, x, w, h):
            return [(s * a, b, z) for a, b in ((x - w * 0.6, -h), (x + w * 0.6, -h), (x + w, 0), (x + w * 0.5, h), (x - w * 0.5, h), (x - w, 0))]
        loft([sec(760, 215, 62, 75), sec(1080, 228, 68, 80), sec(1400, 232, 68, 78), sec(1900, 190, 45, 50), sec(2350, 120, 10, 12)],
             [STEEL, RED, STEEL, STEEL, DARK, DARK], None, STEEL, plates=1.2)
        # Struts between the prongs and the gun.
        for z in (1120, 1330):
            box(min(s * 100, s * 190), max(s * 100, s * 190), -16, 16, z, z + 60, DARK, DARK, flags=SMALL)
    # Main gun: a tube with a glowing end inside.
    outer, inner, deep = ring(105, 1420, 8), ring(80, 1420, 8), ring(66, 1080, 8)
    mid = ring(73, 1250, 8)
    loft([ring(120, 990, 8), ring(112, 1240, 8), outer], [STEEL, DARK, DARK], plates=1)
    for i in range(8):
        j = (i + 1) % 8
        face([outer[i], outer[j], inner[j], inner[i]], STEEL, 0, None, (0, 0, 1000))
        face([inner[j], inner[i], mid[i], mid[j]], GLOW, 0, 2 + (i & 1) * 2, (0, 0, 1335), True)
        face([mid[j], mid[i], deep[i], deep[j]], GLOW, 0, 7 + (i & 1) * 3, (0, 0, 1165), True)
    face(deep, GLOW, 0, 15, (0, 0, 1000))
    # Engines.
    for x, y, r in ((-130, 10, 85), (130, 10, 85), (0, -60, 60)):
        loft([ring(r * 0.8, -1980, 6, x, y), ring(r, -2180, 6, x, y)], [DARK])
        face(ring(r * 0.9, -2181, 6, x, y), GLOW, 0, 13, (x, y, -2000))
    # Tower.
    box(-150, 150, 150, 230, -1650, -950, STEEL, DARK, 0.18)
    box(-105, 105, 230, 330, -1560, -1100, STEEL, DARK, 0.2)
    box(-120, 120, 330, 385, -1420, -1180, RED, STEEL, 0.25, 40)
    box(-14, 14, 380, 560, -1340, -1300, DARK, DARK, 0.7, flags=SMALL)
    for s in (-1, 1):
        box(s * 60 - 6, s * 60 + 6, 380, 470, -1370, -1350, STEEL, STEEL, 0.6, flags=SMALL)
    # Windows of the bridge.
    for k in range(3):
        x = -66 + k * 50
        face([(x, 341, -1186.5), (x + 32, 341, -1186.5), (x + 28, 356, -1207.5), (x + 4, 356, -1207.5)], WINDOW, DECAL, 7, (0, 340, -1400))
    # Turrets on the deck.
    for z in (-560, -80, 420):
        d = hull_top(z) - 3
        box(-78, 78, d, d + 58, z - 90, z + 80, STEEL, DARK, 0.3, 20, SMALL)
        for s in (-1, 1):
            x = s * 34
            a = [(x - 9, d + 40, z + 52), (x + 9, d + 40, z + 52), (x, d + 24, z + 52)]
            b = [(x - 7, d + 46, z + 270), (x + 7, d + 46, z + 270), (x, d + 34, z + 270)]
            loft([a, b], [RED, STEEL, STEEL], None, STEEL, flags=SMALL)
    # Wedges on both sides.
    for z in (-1450, -700, -100, 450):
        for s in (1, -1):
            w = hull_x(30, z + 130)
            p = [(s * (w - 30), 6, z), (s * (w - 36), 6, z + 260), (s * (w + 48), 20, z + 190), (s * (w + 48), 20, z + 30)]
            q = [(s * (w - 60), 96, z + 20), (s * (w - 66), 96, z + 230)]
            c = np.mean(p + q, axis=0)
            face([q[0], p[3], p[2], q[1]], RED if z == -700 else STEEL, SMALL, None, c)
            face([p[1], p[2], q[1]], DARK, SMALL, None, c)
            face([p[0], p[3], q[0]], DARK, SMALL, None, c)
            face(p, DARK, SMALL, None, c)
    # Rows of lights along the sides and on the deck: they run, because the
    # palette is rotated.
    for k in range(14):
        z = -1650 + k * 175
        for s in (1, -1):
            pts = [(s * (hull_x(yy, zz) + 1.5), yy, zz) for yy, zz in ((-28, z), (-28, z + 60), (-16, z + 60), (-16, z))]
            face(pts, RUN, DECAL, k % 14, (0, 0, z))
    for k in range(12):
        z = 560 + (k - 11) * 118
        for s in (1, -1):
            pts = [(s * x, hull_top(zz) + 1.5, zz) for x, zz in ((118, z), (118, z + 46), (130, z + 46), (130, z))]
            face(pts, RUN, DECAL, (k * 2) % 14, (0, 0, z))


def panel(s, side, z0, z1, v0, v1, mat, shade):
    """A plate on one of the long sides of the hull: 1 lower side, 2 upper
    side, 3 deck (from the edge to the middle)."""
    pts = []
    for z, v in ((z0, v0), (z1, v0), (z1, v1), (z0, v1)):
        a = section_at(z)
        p, q = np.array(a[side]), np.array(a[side + 1])
        if side == 3:
            q = (p + q) / 2
        c = p + (q - p) * v
        out = np.array([0, 1.5, 0]) if side == 3 else np.array([1.5, 0.8, 0])
        c = c + out
        pts.append((s * c[0], c[1], z))
    face(pts, mat, DECAL, shade, (0, 0, (z0 + z1) / 2))


def section_at(z):
    for a, b in zip(HULL, HULL[1:]):
        if a[0][2] <= z <= b[0][2]:
            t = (z - a[0][2]) / (b[0][2] - a[0][2])
            return [tuple(p + (q - p) * t for p, q in zip(u, v)) for u, v in zip(a, b)]
    raise ValueError(z)


def hull_top(z):
    return section_at(z)[3][1]


def hull_x(y, z):
    """Half the width of the hull at this height."""
    s = section_at(z)
    a, b = (s[1], s[2]) if y < s[2][1] else (s[2], s[3])
    return a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1])


FLIGHT = [
    (0, 1300, 820, 4900, 260, 60, 1400, 22),
    (7, 900, 250, 3500, 60, 20, 900, 10),
    (13, 600, 110, 2250, 0, 40, 300, -14),
    (19, 640, 100, 900, 120, 40, -700, -28),
    (24, 760, 350, -480, 0, 170, -1500, -12),
    (29, 540, 700, -1980, 0, 240, -1000, 20),
    (33, -190, 800, -2300, 0, 270, -900, 14),
    (37, -290, 560, -1000, 0, 190, 300, -8),
    (41, -170, 400, 230, 0, 150, 1500, -4),
    (45, -60, 340, 1500, 0, 110, 2800, 6),
    (49, 90, 280, 2950, 0, 40, 2000, 10),
    (53, 40, 60, 2900, 0, 0, 1400, 0),
    (57, 0, 0, 2300, 0, 0, 1000, 0),
    (61, 0, 0, 1600, 0, 0, 900, 0),
    (64, 0, 0, 1230, 0, 0, 900, 0),
]

if __name__ == "__main__":
    build()
    world.write("ship", sys.argv[1], sys.argv[2], FLIGHT, 560)

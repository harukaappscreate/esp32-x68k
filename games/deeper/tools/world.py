# DEEPER - what the 3D scenes have in common: building faces, the flight of
# the camera, and for every step of the flight what can be seen (worked out by
# tools/visible.c). Copyright (c) 2026 haruka_apps. MIT License.
import math
import subprocess
import sys

import numpy as np

faces = []  # (points, material, flags, shade, first and last step where it exists)
exists = [0, 99999]  # for the faces that are made next
DECAL = 1  # lies on another face
SMALL = 2  # stands on another face; may be left out like a DECAL when there is too much to draw


def face(pts, mat, flags=0, shade=None, centre=None, inside=False):
    """Points get into counter-clockwise order as seen from the side that
    does not face the centre of the piece. shade: None (from the light),
    (n,) (n steps brighter than that) or a fixed number."""
    pts = [np.array(p, float) for p in pts]
    if centre is not None:
        away = float(normal(pts) @ (np.mean(pts, axis=0) - np.array(centre, float)))
        if (away < 0) != inside:
            pts.reverse()
    faces.append((pts, mat, flags, shade, tuple(exists)))


def loft(sections, mats, cap0=None, cap1=None, plates=0, flags=0):
    """Skin between cross sections (lists of points in the same order).
    plates: the plates differ this much in brightness."""
    k = 0
    for a, b in zip(sections, sections[1:]):
        c = np.mean(a + b, axis=0)
        n = len(a)
        for i in range(n):
            j = (i + 1) % n
            tone = (PLATES[k % len(PLATES)] * plates,) if plates else None
            k += 1
            face([a[i], a[j], b[j], b[i]], mats[i % len(mats)], flags, tone, c)
    c = np.mean([p for s in sections for p in s], axis=0)
    if cap0 is not None:
        face(sections[0], cap0, flags, None, c)
    if cap1 is not None:
        face(sections[-1], cap1, flags, None, c)


PLATES = [0, 1, -1, 1, 0, -1, 1, -1, 0, -1, 1]


def box(x0, x1, y0, y1, z0, z1, mat, top=None, taper=0.0, slope=0.0, flags=0):
    """Tapered box without a bottom."""
    tx, tz = (x1 - x0) * taper / 2, (z1 - z0) * taper / 2
    b = [(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)]
    t = [(x0 + tx, y1, z0 + tz), (x1 - tx, y1, z0 + tz), (x1 - tx, y1, z1 - tz - slope), (x0 + tx, y1, z1 - tz - slope)]
    c = np.mean(b + t, axis=0)
    face(t, top if top is not None else mat, flags, None, c)
    for i in range(4):
        j = (i + 1) % 4
        face([b[i], b[j], t[j], t[i]], mat, flags, None, c)


def ring(r, z, n, cx=0, cy=0, phase=0.5):
    return [(cx + r * math.cos(2 * math.pi * (i + phase) / n), cy + r * math.sin(2 * math.pi * (i + phase) / n), z) for i in range(n)]


def normal(pts):
    n = np.zeros(3)
    for p, q in zip(pts, pts[1:] + pts[:1]):
        n += np.array([(p[1] - q[1]) * (p[2] + q[2]), (p[2] - q[2]) * (p[0] + q[0]), (p[0] - q[0]) * (p[1] + q[1])])
    return n / np.linalg.norm(n)


def spline(keys, t):
    """Catmull-Rom through (time, values)."""
    ts = [k[0] for k in keys]
    i = max(0, min(len(keys) - 2, next((j - 1 for j, x in enumerate(ts) if x > t), len(keys) - 2)))
    p = [np.array(keys[max(0, min(len(keys) - 1, j))][1:], float) for j in (i - 1, i, i + 1, i + 2)]
    u = (t - ts[i]) / (ts[i + 1] - ts[i])
    u = min(1.0, max(0.0, u))
    return 0.5 * ((2 * p[1]) + (p[2] - p[0]) * u + (2 * p[0] - 5 * p[1] + 4 * p[2] - p[3]) * u * u + (3 * p[1] - p[0] - 3 * p[2] + p[3]) * u ** 3)


BEAT = 12  # steps per beat: one step for every second picture (55.46 Hz)


def matrices(flight):
    """flight: beats (0.4327 s), camera x y z, looks at x y z, roll in degrees."""
    out = []
    for i in range(flight[-1][0] * BEAT):
        k = spline(flight, i / BEAT)
        cam, at, roll = k[:3], k[3:6], math.radians(k[6])
        f = at - cam
        f /= np.linalg.norm(f)
        r = np.cross([0, 1, 0], f)
        r /= np.linalg.norm(r)
        u = np.cross(f, r)
        r, u = r * math.cos(roll) + u * math.sin(roll), u * math.cos(roll) - r * math.sin(roll)
        out.append((cam, np.array([r, -u, f])))  # x right, y down, z ahead
    return out


def x68(c):
    r, g, b = [int(min(255, max(0, v))) >> 3 for v in c]
    return max(2, g << 11 | r << 6 | b << 1)  # 0 would be transparent


def palette(ramps, stops):
    """ramps: material -> (first colour, number); stops: material -> colours,
    evenly spaced from dark to light."""
    pal = np.zeros((256, 3))
    for mat, colours in stops.items():
        first, n = ramps[mat]
        for i in range(n):
            t = i / (n - 1) * (len(colours) - 1)
            k = min(int(t), len(colours) - 2)
            pal[first + i] = np.array(colours[k]) + (np.array(colours[k + 1]) - np.array(colours[k])) * (t - k)
    return pal


# The fighter looks the same everywhere: these are the first colours of every
# scene with polygons.
STEEL, DARK, RED, GLOW, WINDOW, RUN = range(6)
RAMPS = {STEEL: (1, 40), DARK: (41, 24), RED: (65, 24), GLOW: (89, 16), WINDOW: (105, 8), RUN: (113, 14)}
STOPS = {
    STEEL: [(5, 6, 16), (24, 32, 62), (62, 78, 112), (128, 146, 172), (236, 242, 252)],
    DARK: [(4, 4, 12), (16, 18, 38), (40, 42, 72), (92, 94, 124)],
    RED: [(10, 3, 10), (74, 12, 26), (178, 34, 30), (255, 132, 84)],
    GLOW: [(4, 20, 60), (0, 90, 190), (60, 200, 255), (220, 255, 255)],
    WINDOW: [(90, 60, 10), (255, 214, 110)],
    RUN: [(12, 60, 60), (12, 60, 60)],
}


def write(name, out, visible, flight, budget, ramps=RAMPS, stops=STOPS, light=(0.62, 0.62, 0.48), base=0.20, grid=(4, 2, 5),
          plain=(GLOW, WINDOW, RUN), far=0, thick=()):
    """Everything about one scene as C: {out}/{name}.c.
    budget: 1000 cycles of the 68000 per picture; beyond that, the smallest
    plates are left out. plain: materials that do not get darker with the
    distance; thick: those that get darker twice as fast. far: nothing
    beyond this distance (0: no limit)."""
    light = np.array(light) / np.linalg.norm(light)
    polys = []
    for pts, mat, flags, shade, steps in faces:
        # On a grid: points that share a coordinate share the work.
        g3 = (1, 1, 1) if mat in (GLOW, WINDOW) else grid
        pts = [tuple(int(round(v / g)) * g for v, g in zip(p, g3)) for p in pts]
        pts = [a for a, b in zip(pts, pts[1:] + pts[:1]) if a != b]
        if len(pts) < 3:
            continue
        n = normal([np.array(p, float) for p in pts])
        first, count = ramps[mat]
        if shade is None or isinstance(shade, tuple):
            l = float(n @ light)
            s = base + 0.58 * max(0, l) ** 1.3 + 0.16 * max(0, -l) + 0.06 * n[1]
            lev = min(1, max(0.05, s)) * (count - 1) + (shade[0] if shade else 0)
            lev = min(count - 1, max(1, lev))
        else:
            lev = shade
        polys.append((pts, first, int(round(lev)), 0 if mat in plain else 5 if mat in thick else 1, flags, steps))
    cams = matrices(flight)
    text = [f"{len(polys)} {len(cams)}"]
    for pts, first, lev, fog, decal, steps in polys:
        text.append(f"{decal} {8 if decal & DECAL else 12} {steps[0]} {steps[1]} {len(pts)} " + " ".join(str(v) for p in pts for v in p))
    for cam, m in cams:
        text.append(" ".join(f"{v:.6f}" for v in [*cam, *m.flatten()]))
    lists = subprocess.run([visible, str(budget), str(far)], input="\n".join(text), capture_output=True, text=True, check=True)
    sys.stderr.write(name + " " + lists.stderr.replace("\nwork", f"\n{name} work"))
    lists = [[int(v) for v in l.split()[1:]] for l in lists.stdout.splitlines()]
    used = sorted({i for l in lists for i in l})
    number = {p: i for i, p in enumerate(used)}
    points = sorted({p for i in used for p in polys[i][0]})
    axes = [sorted({p[k] for p in points}) for k in range(3)]
    npts = np.mean([len({p for i in l for p in polys[i][0]}) for l in lists])
    print(f"{name}: {len(polys)} faces ({len(used)} ever seen), {len(points)} points (on average {npts:.0f} needed), "
          f"{'+'.join(str(len(a)) for a in axes)} coordinates, {len(cams)} steps")
    where = {p: i for i, p in enumerate(points)}
    stream, at = [], []
    for i in used:
        pts, first, lev, fog, _, _ = polys[i]
        at.append(len(stream) * 2)
        # Clockwise on the screen.
        stream += [len(pts) - 1, first, first + lev, fog] + [where[p] * 16 for p in pts]
    assert len(stream) < 32768 and len(points) <= 1280 and sum(len(a) for a in axes) <= 640  # as in world.c
    flat, rows, last = [], [], 0.0
    for (cam, m), l in zip(cams, lists):
        f = m[2]
        yaw, pitch = math.atan2(f[0], f[2]), math.asin(f[1])
        yaw += round((last - yaw) / (2 * math.pi)) * 2 * math.pi  # no jumps
        last = yaw
        rows.append("{{%s},{%s},%d,%d,%d}" % (
            ",".join(str(int(round(v * 4))) for v in cam),
            ",".join(str(max(-32767, min(32767, int(round(v * 16384))))) for v in m.flatten()),
            int(round(yaw * 200)) & 511, int(round(-pitch * 200)), len(flat)))
        flat += [len(l)] + [at[number[i]] for i in l]
    first = [0, len(axes[0]), len(axes[0]) + len(axes[1])]
    big = "__attribute__((section(\".later\"))) "
    with open(f"{out}/{name}.c", "w") as c:
        c.write(f'/* Made by tools/mk{name}.py. */\n#include "deeper.h"\n')
        c.write("static const s16 coordinates[] = {%s};\n" % ",".join(str(v * 8) for a in axes for v in a))
        c.write("static const u16 points[][3] = {%s};\n" % ",".join(
            "{%d,%d,%d}" % tuple((first[k] + axes[k].index(p[k])) * 10 for k in range(3)) for p in points))
        c.write("static const u16 polys[] = {%s};\n" % ",".join(map(str, stream)))
        c.write("static const struct camera flight[] = {%s};\n" % ",\n".join(rows))
        c.write(big + "static const u16 lists[] = {%s};\n" % ",".join(map(str, flat)))
        c.write("static const u16 palette[256] = {%s};\n" % ",".join(["0"] + [str(x68(p)) for p in palette(ramps, stops)[1:]]))
        c.write(f"const struct world {name} = {{coordinates, points, polys, flight, lists, palette, "
                f"{sum(len(a) for a in axes)}, {len(points)}, {len(cams)}}};\n")
    print(f"{name}: lists {len(flat) * 2} bytes, polygons {len(stream) * 2}, flight {len(cams) * 32}, points {len(points) * 6}")

#!/usr/bin/env python3
# PENGUIN STRIKE asset generator: palettes, sprite patterns (PCG), font and
# lookup tables. Writes build/assets.c, build/assets.h and a preview PNG.
# Copyright (c) 2026 haruka_apps. MIT License.
#
# All art here is original to this project. The preview needs Pillow; the
# C output does not.
import math
import os
import random
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else "build"


def x68(r, g, b):
    """8-bit RGB to the X68000 palette format GGGGGRRRRRBBBBBI."""
    return ((g >> 3) << 11) | ((r >> 3) << 6) | ((b >> 3) << 1)


# ---------------------------------------------------------------- palettes

# Graphic palette (256-colour mode); index 0 is transparent.
GR = {
    1: (70, 70, 100), 2: (130, 130, 170), 3: (220, 220, 255), 4: (255, 255, 255),
    5: (255, 236, 170), 6: (160, 200, 255),
    7: (14, 8, 34), 8: (24, 12, 52), 9: (10, 18, 46), 10: (20, 30, 70),
    16: (30, 24, 22), 17: (46, 38, 34), 18: (66, 54, 46), 19: (88, 72, 60),
    20: (112, 94, 78), 21: (140, 120, 98), 22: (172, 150, 124), 23: (204, 184, 156),
    24: (36, 42, 58), 25: (62, 72, 94), 26: (96, 110, 136), 27: (140, 156, 184),
    28: (22, 26, 36), 29: (255, 214, 90), 30: (255, 64, 56), 31: (90, 220, 255),
    32: (196, 110, 40), 33: (98, 58, 30),
}
# Title logo gradient 40..55 and outline 56/shadow 57.
for i in range(16):
    t = i / 15
    GR[40 + i] = (255, int(250 - 150 * t), int(200 - 190 * t))
GR[56] = (40, 16, 8)
GR[57] = (10, 20, 60)
GR_COUNT = 64

# Text block 0 and sprite blocks 1-6 (16 colours each; index 0 transparent).
BLOCKS = {
    0: {0: (2, 6, 22), 1: (255, 255, 255), 2: (255, 224, 64), 3: (96, 224, 255), 4: (255, 80, 80),
        5: (160, 160, 180), 6: (255, 150, 40), 7: (110, 255, 130), 8: (90, 90, 115), 9: (255, 120, 200)},
    # 1: player, shots, items
    1: {1: (20, 24, 40), 2: (244, 244, 244), 3: (176, 184, 200), 4: (240, 136, 24), 5: (255, 224, 64),
        6: (56, 216, 255), 7: (40, 72, 200), 8: (40, 48, 64), 9: (232, 48, 48), 10: (255, 240, 160),
        11: (255, 144, 48), 12: (160, 240, 255), 13: (96, 104, 120), 14: (255, 112, 176), 15: (64, 224, 112)},
    # 2: enemies
    2: {1: (28, 16, 32), 2: (128, 24, 40), 3: (208, 48, 64), 4: (255, 112, 128), 5: (72, 32, 96),
        6: (128, 64, 192), 7: (192, 144, 255), 8: (24, 96, 48), 9: (48, 176, 80), 10: (144, 240, 160),
        11: (136, 144, 160), 12: (208, 216, 232), 13: (255, 224, 96), 14: (255, 144, 48), 15: (255, 255, 255)},
    # 3: bullets and explosions
    3: {1: (60, 40, 40), 2: (110, 70, 60), 3: (170, 30, 20), 4: (240, 60, 30), 5: (255, 140, 30),
        6: (255, 220, 60), 7: (255, 250, 180), 8: (255, 255, 255), 9: (255, 80, 170), 10: (220, 40, 140),
        11: (255, 170, 220), 12: (150, 60, 230), 13: (200, 170, 255), 14: (80, 230, 255), 15: (190, 250, 255)},
    # 4: boss
    4: {1: (16, 16, 24), 2: (48, 56, 80), 3: (80, 96, 130), 4: (130, 150, 190), 5: (200, 215, 240),
        6: (120, 20, 30), 7: (210, 40, 50), 8: (255, 120, 110), 9: (255, 230, 90), 10: (255, 150, 40),
        11: (90, 220, 255), 12: (30, 110, 150), 13: (110, 60, 160), 14: (180, 130, 230), 15: (255, 255, 255)},
    # 5: hit flash (everything light)
    5: {i: (255, 255, 255) if i != 1 else (200, 200, 220) for i in range(1, 16)},
    # 6: player shot glow / blink (light cyan set)
    6: {i: (200, 250, 255) for i in range(1, 16)},
}
for i in range(1, 16):
    BLOCKS[5][i] = (255, 255, 255) if i in (2, 3, 4, 5, 8, 9, 12, 15) else (220, 230, 255)


# ---------------------------------------------------------------- sprites

class Canvas:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.p = [[0] * w for _ in range(h)]

    def set(self, x, y, c):
        if 0 <= x < self.w and 0 <= y < self.h:
            self.p[y][x] = c

    def get(self, x, y):
        if 0 <= x < self.w and 0 <= y < self.h:
            return self.p[y][x]
        return 0

    def rows(self, rows, ox=0, oy=0):
        for y, r in enumerate(rows):
            for x, ch in enumerate(r):
                if ch != ".":
                    self.set(ox + x, oy + y, int(ch, 16))

    def fill_ellipse(self, cx, cy, rx, ry, c):
        for y in range(self.h):
            for x in range(self.w):
                dx = (x + 0.5 - cx) / rx
                dy = (y + 0.5 - cy) / ry
                if dx * dx + dy * dy <= 1.0:
                    self.p[y][x] = c

    def fill_poly(self, pts, c):
        for y in range(self.h):
            for x in range(self.w):
                if point_in_poly(x + 0.5, y + 0.5, pts):
                    self.p[y][x] = c

    def rect(self, x0, y0, x1, y1, c):
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                self.set(x, y, c)

    def outline(self, c):
        """Draw colour c on transparent pixels next to opaque ones."""
        add = []
        for y in range(self.h):
            for x in range(self.w):
                if self.p[y][x] == 0:
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                        v = self.get(x + dx, y + dy)
                        if v not in (0, c):
                            add.append((x, y))
                            break
        for x, y in add:
            self.p[y][x] = c

    def mirror_left(self):
        for y in range(self.h):
            for x in range(self.w // 2):
                self.p[y][self.w - 1 - x] = self.p[y][x]

    def tiles(self):
        """Split into 16x16 tiles, column-major within each tile row."""
        out = []
        for ty in range(0, self.h, 16):
            for tx in range(0, self.w, 16):
                t = Canvas(16, 16)
                for y in range(16):
                    for x in range(16):
                        t.p[y][x] = self.get(tx + x, ty + y)
                out.append(t)
        return out


def point_in_poly(x, y, pts):
    inside = False
    n = len(pts)
    for i in range(n):
        x1, y1 = pts[i]
        x2, y2 = pts[(i + 1) % n]
        if (y1 > y) != (y2 > y):
            xi = x1 + (y - y1) * (x2 - x1) / (y2 - y1)
            if x < xi:
                inside = not inside
    return inside


def mirrored(left_rows):
    return [r + r[::-1] for r in left_rows]


def player(frame):
    left = [
        ".......1", "......14", "......14", ".....188", ".....166", ".....1C6",
        "....1882", "...18822", "..1D8222", ".1D38822", "1D33D882", "1333D188",
        "1111.1D8", ".....1D1", ".....1B1" if frame == 0 else ".....1A1",
        "......A." if frame == 0 else "......B.",
    ]
    c = Canvas(16, 16)
    c.rows(mirrored(left))
    return c


def player_shot():
    c = Canvas(16, 16)
    for y in range(1, 15):
        c.set(6, y, 12)
        c.set(9, y, 12)
        c.set(7, y, 2)
        c.set(8, y, 2)
    for x in (7, 8):
        c.set(x, 0, 12)
        c.set(x, 15, 6)
    return c


def item_p(frame):
    c = Canvas(16, 16)
    body = 9 if frame == 0 else 14
    c.fill_ellipse(8, 8, 7.2, 6.2, body)
    c.fill_ellipse(6.5, 5.5, 3, 1.6, 2 if frame == 0 else 10)
    c.rows(["2222.", "2..22", "2..22", "2222.", "2....", "2...."], 6, 5)
    c.outline(1)
    return c


def dart(frame):
    left = [
        "1.......", "11......", "131.....", "1331...1", ".13311.1", ".1333311",
        "..133332", "..1B3332", "...1C333", "...11333", "....1D33" if frame == 0 else "....1E33",
        ".....133", ".....143", "......14", ".......1", "........",
    ]
    c = Canvas(16, 16)
    c.rows(mirrored(left))
    return c


def pod(frame):
    c = Canvas(16, 16)
    c.fill_ellipse(8, 8, 6.5, 7.2, 9)
    c.fill_ellipse(8, 9.5, 6.5, 4.5, 8)
    c.fill_ellipse(8, 7, 5.5, 5.5, 9)
    c.fill_ellipse(6.2, 5, 2.2, 1.6, 10)
    c.rect(2, 8, 13, 9, 11)
    c.rect(3, 8, 12, 8, 12)
    c.fill_ellipse(8, 11.5, 2, 1.7, 13 if frame == 0 else 14)
    c.outline(1)
    return c


def saucer(frame):
    c = Canvas(16, 16)
    c.fill_ellipse(8, 9, 7.5, 3.6, 6)
    c.fill_ellipse(8, 10.2, 7.5, 2.4, 5)
    c.fill_ellipse(8, 7, 3.6, 3.2, 7)
    c.fill_ellipse(7, 6, 1.4, 1, 15)
    for i, x in enumerate((2, 5, 8, 11, 14)):
        if (i + frame) % 2 == 0:
            c.set(x - 1 if x == 14 else x, 9, 13)
    c.outline(1)
    return c


def gunship():
    c = Canvas(32, 32)
    # wings
    c.fill_poly([(1, 8), (14, 12), (14, 22), (4, 20)], 2)
    c.fill_poly([(3, 10), (13, 13), (13, 19), (5, 18)], 3)
    # body
    c.fill_poly([(11, 2), (16, 0), (16, 29), (12, 24)], 11)
    c.fill_poly([(12, 4), (16, 2), (16, 26), (13, 22)], 12)
    # cannon pod
    c.rect(6, 18, 8, 27, 11)
    c.rect(6, 27, 8, 29, 1)
    c.rect(7, 19, 7, 26, 12)
    c.mirror_left()
    # cockpit and lights
    c.fill_ellipse(16, 20, 2.5, 3.5, 13)
    c.fill_ellipse(16, 19, 1.2, 1.6, 15)
    for x in (4, 27):
        c.set(x, 12, 4)
    c.rect(15, 5, 16, 12, 2)
    c.outline(1)
    return c


def boss():
    c = Canvas(64, 48)
    # outer wings (left half, mirrored later)
    c.fill_poly([(0, 14), (14, 8), (26, 10), (26, 34), (10, 34), (2, 28)], 2)
    c.fill_poly([(2, 16), (14, 11), (24, 13), (24, 31), (11, 31), (4, 27)], 3)
    for y in (17, 22, 27):
        c.rect(5, y, 23, y, 2)
    # side turret
    c.fill_ellipse(8, 22, 6.5, 6.5, 2)
    c.fill_ellipse(8, 22, 5, 5, 4)
    c.fill_ellipse(8, 22, 3, 3, 7)
    c.fill_ellipse(7.3, 21.3, 1.2, 1.2, 8)
    c.rect(7, 27, 8, 33, 2)
    # main hull
    c.fill_poly([(20, 2), (32, 0), (32, 47), (26, 44), (19, 30)], 3)
    c.fill_poly([(22, 4), (32, 2), (32, 44), (27, 41), (21, 29)], 4)
    c.fill_poly([(25, 6), (32, 5), (32, 14), (26, 14)], 5)
    for y in (16, 20, 24):
        c.rect(23, y, 31, y, 3)
    # engine glows at the back (top)
    c.rect(24, 0, 27, 3, 10)
    c.rect(25, 0, 26, 2, 9)
    c.mirror_left()
    # core
    c.fill_ellipse(32, 30, 7.5, 7.5, 1)
    c.fill_ellipse(32, 30, 6.5, 6.5, 6)
    c.fill_ellipse(32, 30, 4.8, 4.8, 7)
    c.fill_ellipse(32, 30, 3, 3, 10)
    c.fill_ellipse(31, 29, 1.6, 1.6, 9)
    # front cannon
    c.rect(30, 38, 33, 46, 2)
    c.rect(31, 38, 32, 47, 11)
    # bridge
    c.fill_ellipse(32, 12, 4, 3, 12)
    c.fill_ellipse(32, 11.5, 2.5, 1.8, 11)
    c.outline(1)
    return c


def bullet(radius, core, mid, rim):
    c = Canvas(16, 16)
    c.fill_ellipse(8, 8, radius, radius, rim)
    c.fill_ellipse(8, 8, radius - 1.0, radius - 1.0, mid)
    c.fill_ellipse(8, 8, max(0.8, radius - 2.0), max(0.8, radius - 2.0), core)
    return c


def explosion(frame, seed):
    rnd = random.Random(seed * 31 + frame)
    c = Canvas(16, 16)
    r = 2.0 + frame * 1.15
    ramp = [[8, 7, 6], [7, 6, 5], [6, 5, 4], [5, 4, 3], [4, 3, 2], [3, 2, 1], [2, 1, 1]][frame]
    for y in range(16):
        for x in range(16):
            dx, dy = x + 0.5 - 8, y + 0.5 - 8
            d = math.hypot(dx, dy) + rnd.uniform(-1.2, 1.2)
            if frame >= 4 and d < r * (0.25 + 0.1 * (frame - 4)):
                continue  # ring opens up as it fades
            if d < r * 0.45:
                c.set(x, y, ramp[0])
            elif d < r * 0.75:
                c.set(x, y, ramp[1])
            elif d < r:
                c.set(x, y, ramp[2])
    return c


PATTERNS = []   # list of (name, Canvas)
NAMES = {}


def add(name, canvas):
    NAMES[name] = len(PATTERNS) + 1   # pattern 0 stays empty
    PATTERNS.append((name, canvas))


def add_big(name, canvas):
    for i, t in enumerate(canvas.tiles()):
        add(f"{name}{i}", t)


add("PLAYER0", player(0))
add("PLAYER1", player(1))
add("PSHOT", player_shot())
add("ITEMP0", item_p(0))
add("ITEMP1", item_p(1))
add("DART0", dart(0))
add("DART1", dart(1))
add("POD0", pod(0))
add("POD1", pod(1))
add("SAUCER0", saucer(0))
add("SAUCER1", saucer(1))
add_big("GUNSHIP", gunship())
add("BULLET_S", bullet(2.6, 8, 11, 9))
add("BULLET_L", bullet(4.2, 8, 11, 10))
add("BULLET_C", bullet(3.2, 15, 14, 12))
for f in range(7):
    add(f"EXPL{f}", explosion(f, 1))
add_big("BOSS", boss())
assert len(PATTERNS) < 256


def pcg_bytes(c):
    """16x16 pattern -> 128 bytes: four 8x8 blocks TL, BL, TR, BR."""
    out = bytearray()
    for bx in (0, 8):
        for y in range(16):
            for x in range(bx, bx + 8, 2):
                out.append((c.p[y][x] << 4) | c.p[y][x + 1])
    return out


# ---------------------------------------------------------------- font

FONT = {
    "0": [".#####.", "##...##", "##..###", "##.#.##", "###..##", "##...##", ".#####."],
    "1": ["...##..", "..###..", "...##..", "...##..", "...##..", "...##..", ".######"],
    "2": [".#####.", "##...##", ".....##", "..####.", ".##....", "##.....", "#######"],
    "3": ["######.", "....##.", "...##..", "..####.", ".....##", "##...##", ".#####."],
    "4": ["...###.", "..####.", ".##.##.", "##..##.", "#######", "....##.", "....##."],
    "5": ["######.", "##.....", "######.", ".....##", ".....##", "##...##", ".#####."],
    "6": ["..####.", ".##....", "##.....", "######.", "##...##", "##...##", ".#####."],
    "7": ["#######", "##...##", "....##.", "...##..", "..##...", "..##...", "..##..."],
    "8": [".#####.", "##...##", "##...##", ".#####.", "##...##", "##...##", ".#####."],
    "9": [".#####.", "##...##", "##...##", ".######", ".....##", "....##.", ".####.."],
    "A": ["..###..", ".##.##.", "##...##", "##...##", "#######", "##...##", "##...##"],
    "B": ["######.", "##...##", "##...##", "######.", "##...##", "##...##", "######."],
    "C": ["..####.", ".##..##", "##.....", "##.....", "##.....", ".##..##", "..####."],
    "D": ["#####..", "##..##.", "##...##", "##...##", "##...##", "##..##.", "#####.."],
    "E": ["#######", "##.....", "##.....", "######.", "##.....", "##.....", "#######"],
    "F": ["#######", "##.....", "##.....", "######.", "##.....", "##.....", "##....."],
    "G": ["..#####", ".##....", "##.....", "##..###", "##...##", ".##..##", "..#####"],
    "H": ["##...##", "##...##", "##...##", "#######", "##...##", "##...##", "##...##"],
    "I": [".######", "...##..", "...##..", "...##..", "...##..", "...##..", ".######"],
    "J": ["....###", ".....##", ".....##", ".....##", "##...##", "##...##", ".#####."],
    "K": ["##...##", "##..##.", "##.##..", "####...", "#####..", "##.###.", "##..###"],
    "L": [".##....", ".##....", ".##....", ".##....", ".##....", ".##....", ".######"],
    "M": ["##...##", "###.###", "#######", "#######", "##.#.##", "##...##", "##...##"],
    "N": ["##...##", "###..##", "####.##", "#######", "##.####", "##..###", "##...##"],
    "O": [".#####.", "##...##", "##...##", "##...##", "##...##", "##...##", ".#####."],
    "P": ["######.", "##...##", "##...##", "##...##", "######.", "##.....", "##....."],
    "Q": [".#####.", "##...##", "##...##", "##...##", "##.####", "##..##.", ".####.#"],
    "R": ["######.", "##...##", "##...##", "##..###", "#####..", "##.###.", "##..###"],
    "S": [".####..", "##..##.", "##.....", ".#####.", ".....##", "##...##", ".#####."],
    "T": ["#######", "...##..", "...##..", "...##..", "...##..", "...##..", "...##.."],
    "U": ["##...##", "##...##", "##...##", "##...##", "##...##", "##...##", ".#####."],
    "V": ["##...##", "##...##", "##...##", "###.###", ".#####.", "..###..", "...#..."],
    "W": ["##...##", "##...##", "##.#.##", "#######", "#######", "###.###", "##...##"],
    "X": ["##...##", "###.###", ".#####.", "..###..", ".#####.", "###.###", "##...##"],
    "Y": [".##..##", ".##..##", ".##..##", "..####.", "...##..", "...##..", "...##.."],
    "Z": ["#######", "....###", "...###.", "..###..", ".###...", "###....", "#######"],
    " ": ["......."] * 7,
    "-": [".......", ".......", ".......", ".#####.", ".......", ".......", "......."],
    ".": [".......", ".......", ".......", ".......", ".......", ".##....", ".##...."],
    ":": [".......", ".##....", ".##....", ".......", ".##....", ".##....", "......."],
    "!": ["..##...", "..##...", "..##...", "..##...", "..##...", ".......", "..##..."],
    "?": [".#####.", "##...##", "....##.", "...##..", "...##..", ".......", "...##.."],
    "(": ["...##..", "..##...", ".##....", ".##....", ".##....", "..##...", "...##.."],
    ")": ["..##...", "...##..", "....##.", "....##.", "....##.", "...##..", "..##..."],
    "/": [".....##", "....##.", "...##..", "..##...", ".##....", "##.....", "......."],
    ",": [".......", ".......", ".......", ".......", ".##....", ".##....", "##....."],
    "'": ["..##...", "..##...", ".##....", ".......", ".......", ".......", "......."],
    "x": [".......", "##...##", ".##.##.", "..###..", ".##.##.", "##...##", "......."],
    "@": ["...#...", "..###..", "..###..", ".#####.", "#######", "##.#.##", "#...#.#"],
    "_": [".......", ".......", ".......", ".......", ".......", ".......", "#######"],
    "c": [".#####.", "#.....#", "#.###.#", "#.#...#", "#.###.#", "#.....#", ".#####."],
}


def font_bytes():
    out = []
    for code in range(32, 128):
        g = FONT.get(chr(code))
        rows = []
        for y in range(8):
            v = 0
            if g and y < 7:
                for x, ch in enumerate(g[y]):
                    if ch == "#":
                        v |= 0x80 >> x
            rows.append(v)
        out.append(rows)
    return out


# ---------------------------------------------------------------- tables

def sin_table():
    return [int(round(127 * math.sin(2 * math.pi * i / 256))) for i in range(256)]


def tan_table():
    # tan of angles 0..32 (32 = 45 degrees, angle unit = 1/256 turn) x 256
    return [int(round(256 * math.tan(2 * math.pi * i / 256))) for i in range(33)]


def circle_table(maxr=32):
    t = []
    for r in range(maxr + 1):
        row = []
        for dy in range(maxr + 1):
            row.append(int(math.sqrt(max(0, r * r - dy * dy))) if dy <= r else 0)
        t.append(row)
    return t


# ---------------------------------------------------------------- output

def c_array(ctype, name, values, per_line=16, fmt="{}"):
    lines = []
    for i in range(0, len(values), per_line):
        lines.append("    " + ", ".join(fmt.format(v) for v in values[i:i + per_line]) + ",")
    return f"const {ctype} {name}[{len(values)}] = {{\n" + "\n".join(lines) + "\n};\n"


def main():
    os.makedirs(OUT, exist_ok=True)
    gr = [x68(*GR[i]) if i in GR else 0 for i in range(GR_COUNT)]
    tx = []
    for b in range(7):
        for i in range(16):
            tx.append(x68(*BLOCKS[b][i]) if i in BLOCKS[b] else 0)
    pcg = bytearray(128)  # pattern 0: empty
    for _, c in PATTERNS:
        pcg += pcg_bytes(c)
    font = [v for g in font_bytes() for v in g]
    circ = [v for row in circle_table() for v in row]

    h = ["/* Generated by tools/mkassets.py. Do not edit. */", "#ifndef ASSETS_H", "#define ASSETS_H",
         '#include "x68k.h"', ""]
    for name, idx in NAMES.items():
        h.append(f"#define PAT_{name} {idx}")
    h += [f"#define NUM_PATTERNS {len(PATTERNS) + 1}", f"#define GR_PAL_COUNT {GR_COUNT}",
          "#define CIRC_MAX 32", "",
          f"extern const u16 gr_palette[{GR_COUNT}];", f"extern const u16 tx_palette[{len(tx)}];",
          f"extern const u8 pcg_data[{len(pcg)}];", "extern const u8 font8[96 * 8];",
          "extern const s8 sintab[256];", "extern const u16 tantab[33];",
          "extern const u8 circ_tab[33 * 33];", "", "#endif", ""]
    open(os.path.join(OUT, "assets.h"), "w").write("\n".join(h))

    c = ["/* Generated by tools/mkassets.py. Do not edit. */", '#include "assets.h"', ""]
    c.append(c_array("u16", "gr_palette", gr, 8, "0x{:04X}"))
    c.append(c_array("u16", "tx_palette", tx, 8, "0x{:04X}"))
    c.append(c_array("u8", "pcg_data", list(pcg), 16, "0x{:02X}"))
    c.append(c_array("u8", "font8", font, 16, "0x{:02X}"))
    c.append(c_array("s8", "sintab", sin_table(), 16))
    c.append(c_array("u16", "tantab", tan_table(), 11))
    c.append(c_array("u8", "circ_tab", circ, 33))
    open(os.path.join(OUT, "assets.c"), "w").write("\n".join(c))

    try:
        from PIL import Image
    except ImportError:
        return
    scale = 4
    cols = 16
    n = len(PATTERNS)
    rows = (n + cols - 1) // cols
    img = Image.new("RGB", (cols * 17 * scale, rows * 17 * scale), (60, 60, 60))
    pal_of = {"PLAYER": 1, "PSHOT": 1, "ITEMP": 1, "DART": 2, "POD": 2, "SAUCER": 2, "GUNSHIP": 2,
              "BULLET": 3, "EXPL": 3, "BOSS": 4}
    for i, (name, cv) in enumerate(PATTERNS):
        blk = next(v for k, v in pal_of.items() if name.startswith(k))
        ox, oy = (i % cols) * 17 * scale, (i // cols) * 17 * scale
        for y in range(16):
            for x in range(16):
                v = cv.p[y][x]
                col = BLOCKS[blk].get(v, (0, 0, 0)) if v else (0, 6, 22)
                for sy in range(scale):
                    for sx in range(scale):
                        img.putpixel((ox + x * scale + sx, oy + y * scale + sy), col)
    img.save(os.path.join(OUT, "assets_preview.png"))
    # Big sprites assembled.
    big = Image.new("RGB", (64 * scale + 32 * scale + 16 * scale * 3 + 40, 48 * scale), (0, 6, 22))
    for (cv, blk, ox) in ((boss(), 4, 0), (gunship(), 2, 64 * scale + 10), (player(0), 1, 96 * scale + 20)):
        for y in range(cv.h):
            for x in range(cv.w):
                v = cv.p[y][x]
                if v:
                    for sy in range(scale):
                        for sx in range(scale):
                            big.putpixel((ox + x * scale + sx, y * scale + sy), BLOCKS[blk][v])
    big.save(os.path.join(OUT, "assets_big.png"))


if __name__ == "__main__":
    main()

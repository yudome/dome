#!/usr/bin/env python3
import math
import os
import random
import signal
import sys
import time

RAMP = " .:-=+*#%@"
FPS = 30
TAU = 2.0 * math.pi
BLOOM = 5.4
SPIN = 0.14

BRIGHT = (0.30, 0.40, 0.50, 0.62, 0.74, 0.85, 0.93, 1.0)

STOPS = {
    "outer": [(0.0, (54, 6, 34)), (0.30, (150, 20, 78)), (0.55, (238, 76, 132)), (1.0, (255, 198, 230))],
    "mid": [(0.0, (96, 10, 54)), (0.35, (216, 44, 110)), (0.72, (255, 138, 180)), (1.0, (255, 240, 246))],
    "inner": [(0.0, (176, 52, 28)), (0.42, (252, 140, 72)), (0.78, (255, 214, 148)), (1.0, (255, 250, 224))],
    "core": [(0.0, (58, 22, 4)), (0.35, (168, 92, 18)), (0.70, (244, 190, 74)), (1.0, (255, 248, 196))],
    "stem": [(0.0, (12, 48, 30)), (0.5, (46, 116, 64)), (1.0, (140, 208, 124))],
    "leaf": [(0.0, (16, 64, 40)), (0.55, (64, 146, 74)), (1.0, (176, 230, 140))],
    "glow": [(0.0, (10, 8, 26)), (0.55, (34, 24, 66)), (1.0, (88, 68, 136))],
    "star": [(0.0, (22, 24, 42)), (1.0, (152, 162, 214))],
    "pollen": [(0.0, (104, 46, 30)), (1.0, (255, 180, 100))],
}

RINGS = (
    (8, 0.12, 1.00, 0.40, 0.00, "outer", 0.30, 0.62),
    (8, 0.10, 0.72, 0.38, 0.39, "mid", 0.14, 0.86),
    (5, 0.08, 0.42, 0.44, 0.90, "inner", 0.00, 1.0),
)

LEAVES = ((0.20, -1.0, 0.95, -0.80), (0.58, 1.0, 0.85, -0.70))


def interp(stops, u):
    for (a, ca), (b, cb) in zip(stops, stops[1:]):
        if u <= b:
            k = (u - a) / (b - a)
            return tuple(ca[i] + (cb[i] - ca[i]) * k for i in range(3))
    return stops[-1][1]


ESC = []
OFF = {}
for _name, _stops in STOPS.items():
    OFF[_name] = len(ESC)
    for _i in range(16):
        _c = interp(_stops, _i / 15.0)
        for _b in BRIGHT:
            ESC.append("\x1b[38;2;%d;%d;%dm" % tuple(min(255, int(v * _b + 0.5)) for v in _c))


def pick(name, u, b):
    i = 0 if u <= 0 else (15 if u >= 1 else int(u * 15))
    return OFF[name] + i * 8 + b


def smoothstep(u):
    u = 0.0 if u < 0 else (1.0 if u > 1 else u)
    return u * u * (3.0 - 2.0 * u)


def size():
    try:
        got = os.get_terminal_size(sys.stdout.fileno())
        return got.columns, got.lines
    except OSError:
        return int(os.environ.get("COLUMNS", 80)), int(os.environ.get("LINES", 24))


def sky(cols, rows):
    rng = random.Random(1701 + cols * 7 + rows * 13)
    stars = []
    for _ in range(cols * rows // 340):
        stars.append((rng.randrange(cols), rng.randrange(rows), rng.random() * TAU, 0.3 + 0.7 * rng.random()))
    return stars


SIZE_KEY = (0, 0)
STARS = []


def build(t, cols, rows):
    global SIZE_KEY, STARS
    if SIZE_KEY != (cols, rows):
        SIZE_KEY = (cols, rows)
        STARS = sky(cols, rows)

    n = cols * rows
    g = [" "] * n
    p = [0] * n

    cx = cols * 0.5
    cy = rows * 0.40
    R = max(5.0, min(cols * 0.22, rows * 0.38))

    for (c, r, phase, mag) in STARS:
        tw = 0.5 + 0.5 * math.sin(t * 0.9 + phase)
        v = tw * mag
        if v < 0.35:
            continue
        at = r * cols + c
        g[at] = RAMP[3] if v > 0.88 else RAMP[1]
        p[at] = pick("star", v, 1 + int(v * 5))

    gl = (R * 1.75) ** 2
    for r in range(rows):
        dy = r + 0.5 - cy
        dyy = dy * dy
        base = r * cols
        for c in range(cols):
            dx = (c + 0.5 - cx) * 0.5
            d2 = dx * dx + dyy
            if d2 >= gl:
                continue
            s = 1.0 - d2 / gl
            if s * s * s * 190 < 1.0:
                continue
            h = (c * 374761393 + r * 668265263 + 12345) & 0xFFFFFFFF
            h = ((h ^ (h >> 13)) * 1274126177) & 0xFFFFFFFF
            h = (h ^ (h >> 16)) & 1023
            if h < int(s * s * s * 190):
                at = base + c
                g[at] = RAMP[1]
                p[at] = pick("glow", 0.25 + s * 0.75, 2)

    sway = math.sin(t * 0.53) * 0.09 + math.sin(t * 0.21 + 1.3) * 0.045
    bloom = smoothstep(t / BLOOM)
    breath = 1.0 + 0.018 * math.sin(t * 0.7)

    draw_stem(g, p, t, cols, rows, cx, cy, R, bloom, sway)

    rings = []
    for (count, r0, r1, hw, off, name, delay, tone) in RINGS:
        bl = smoothstep((bloom - delay) / (1.0 - delay))
        L = r1 * (0.30 + 0.70 * bl)
        if L <= r0:
            continue
        tones = [tone * (0.82 + 0.18 * math.sin(k * 2.4 + off * 3.0)) for k in range(count)]
        rings.append((count, r0, L, hw, off + sway + SPIN, TAU / count, name, tones))

    x0 = max(0, int(cx - R * 2.75))
    x1 = min(cols, int(cx + R * 2.75) + 1)
    y0 = max(0, int(cy - R * 1.4))
    y1 = min(rows, int(cy + R * 1.4) + 1)
    rc = 0.27 * (0.5 + 0.5 * bloom)
    rc2 = rc * rc

    for r in range(y0, y1):
        dy = (r + 0.5 - cy) / R / breath
        for c in range(x0, x1):
            dx = (c + 0.5 - cx) * 0.5 / R / breath
            d2 = dx * dx + dy * dy
            if d2 > 1.35:
                continue
            at = r * cols + c
            dist = math.sqrt(d2)
            if dist > 0.0004:
                ang = math.atan2(dy, dx)
                for (count, r0, L, hw, rot, spacing, name, tones) in rings:
                    f = (ang - rot) / spacing
                    k = int(math.floor(f + 0.5))
                    dn = 2.0 * (f - k) / hw
                    if dn <= -1.0 or dn >= 1.0:
                        continue
                    side = 1.0 - dn * dn
                    rmax = r0 + (L - r0) * math.sqrt(side)
                    if dist < r0 or dist > rmax:
                        continue
                    u = (dist - r0) / (rmax - r0)
                    cu = 0.04 + 0.96 * (((dist - r0) / (L - r0)) ** 1.9)
                    lit = tones[k % count] * (0.66 + 0.34 * (side ** 0.4)) * (0.72 + 0.28 * u)
                    if side < 0.06:
                        g[at] = RAMP[3]
                        p[at] = pick(name, cu * 0.5, 1)
                    else:
                        g[at] = RAMP[4 + int(lit * 5.4)]
                        p[at] = pick(name, cu, int(lit * 7.99))
            if d2 < rc2:
                k = dist / rc
                h = (c * 5 + r * 7) % 9
                if k > 0.78:
                    g[at] = RAMP[3]
                    p[at] = pick("core", 0.10, 1)
                elif h < 2 and k > 0.35:
                    g[at] = RAMP[1]
                    p[at] = pick("core", 0.25, 0)
                else:
                    g[at] = RAMP[6 + int((1.0 - k) * 2)]
                    p[at] = pick("core", 0.45 + 0.55 * (1.0 - k), 3 + int((1.0 - k) * 4))

    for i in range(9):
        a = TAU * i / 9 + sway * 1.5
        c = int(cx + math.cos(a) * rc * R)
        r = int(cy + math.sin(a) * rc * R)
        if 0 <= c < cols and 0 <= r < rows:
            g[r * cols + c] = RAMP[1]
            p[r * cols + c] = pick("core", 0.85, 4)
    for i in range(4):
        a = TAU * i / 4 + 0.4 + sway
        c = int(cx + math.cos(a) * rc * R * 0.45)
        r = int(cy + math.sin(a) * rc * R * 0.45)
        if 0 <= c < cols and 0 <= r < rows:
            g[r * cols + c] = "+"
            p[r * cols + c] = pick("core", 1.0, 7)

    draw_pollen(g, p, t, cols, rows, cx, cy, R, bloom)
    return g, p


def stem_point(t, rows, cx, cy, R, sway, frac):
    base_y = cy + R * 0.62
    span = max(1.0, rows - base_y)
    lean = math.sin(t * 0.31) * R * 0.05 + sway * R * 0.6
    x = cx + lean * frac * frac * 3.0 + math.sin(frac * 1.1) * R * 0.05
    return x, base_y + frac * span


def draw_stem(g, p, t, cols, rows, cx, cy, R, bloom, sway):
    base_y = cy + R * 0.62
    span = max(1.0, rows - base_y)
    for r in range(max(0, int(base_y)), rows):
        u = (r + 0.5 - base_y) / span
        if u < 0.0:
            continue
        x, _ = stem_point(t, rows, cx, cy, R, sway, u)
        xw = 1.4 + 2.6 * u
        c0 = int(round(x - xw * 0.5))
        c1 = int(round(x + xw * 0.5))
        for c in range(max(0, c0), min(cols, c1 + 1)):
            dc = (c + 0.5 - x) / max(0.6, xw * 0.5)
            q = min(1.0, abs(dc))
            g[r * cols + c] = "|" if q < 0.7 else ":"
            p[r * cols + c] = pick("stem", 0.2 + 0.6 * u, 2 + int((1.0 - q) * 5))

    for (frac, side, length, tilt) in LEAVES:
        x, y = stem_point(t, rows, cx, cy, R, sway, frac)
        ln = length * R * (0.40 + 0.60 * bloom)
        dx, dy = side * 0.90, tilt
        norm = math.hypot(dx, dy)
        dx, dy = dx / norm, dy / norm
        ex, ey = x + dx * ln, y + dy * ln
        bx0 = max(0, int(min(x, ex) - 2))
        bx1 = min(cols, int(max(x, ex) + 3))
        by0 = max(0, int(min(y, ey) - 2))
        by1 = min(rows, int(max(y, ey) + 3))
        for r in range(by0, by1):
            ly = r + 0.5 - y
            for c in range(bx0, bx1):
                lx = (c + 0.5 - x) * 0.5
                along = lx * dx + ly * dy
                if along < 0.0 or along > ln:
                    continue
                wid = 0.34 * ln * (math.sin(math.pi * along / ln) ** 0.80)
                across = -lx * dy + ly * dx
                if wid <= 0.0 or abs(across) > wid:
                    continue
                q = abs(across) / wid
                at = r * cols + c
                if q < 0.16:
                    g[at] = "="
                    p[at] = pick("leaf", 0.62, 6)
                elif q > 0.90:
                    g[at] = ":"
                    p[at] = pick("leaf", 0.28, 1)
                else:
                    g[at] = RAMP[2 + int((1.0 - q) * 3)]
                    p[at] = pick("leaf", 0.35 + 0.5 * (1.0 - q), 2 + int((1.0 - q) * 5))


def draw_pollen(g, p, t, cols, rows, cx, cy, R, bloom):
    for i in range(13):
        seed = (i * 0.6180339887) % 1.0
        rise = (t * (0.05 + 0.03 * seed) + seed) % 1.0
        ang = TAU * seed + t * 0.22 + rise * 1.6
        rad = R * (0.85 + 0.75 * seed) * (0.4 + 0.6 * bloom)
        x = cx + math.cos(ang) * rad * 0.5
        y = cy + R * 1.05 - rise * R * 1.9 + math.sin(ang) * rad * 0.35
        c, r = int(x), int(y)
        if not (0 <= c < cols and 0 <= r < rows):
            continue
        tw = 0.5 + 0.5 * math.sin(t * 1.7 + i)
        if tw < 0.3:
            continue
        at = r * cols + c
        g[at] = RAMP[1] if tw < 0.8 else RAMP[3]
        p[at] = pick("pollen", min(1.0, 0.4 + tw * 0.6), 2 + int(tw * 5))


def ansi(g, p, cols, rows):
    out = []
    for r in range(rows):
        out.append("\x1b[%d;1H" % (r + 1))
        base = r * cols
        last = -1
        for c in range(cols):
            at = base + c
            ch = g[at]
            if ch == " ":
                out.append(" ")
                continue
            pv = p[at]
            if pv != last:
                out.append(ESC[pv])
                last = pv
            out.append(ch)
    return "".join(out)


def frame(t, cols, rows):
    g, p = build(t, cols, rows)
    return ansi(g, p, cols, rows)


def text(t, cols, rows):
    g, _ = build(t, cols, rows)
    return "\n".join("".join(g[r * cols:(r + 1) * cols]) for r in range(rows))


def leave(*_):
    sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
    sys.stdout.flush()
    sys.exit(0)


def main():
    fixed = os.environ.get("SCENE_T")
    if "--text" in sys.argv:
        cols, rows = size()
        print(text(float(fixed or BLOOM), cols, rows))
        return
    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J")
    start = time.monotonic()
    while True:
        begun = time.clock_gettime(time.CLOCK_MONOTONIC_RAW)
        cols, rows = size()
        t = float(fixed) if fixed else time.monotonic() - start
        sys.stdout.write("\x1b[?2026h" + frame(t, cols, rows) + "\x1b[?2026l")
        sys.stdout.flush()
        if fixed:
            signal.pause()
            continue
        time.sleep(max(0.0, 1 / FPS - (time.clock_gettime(time.CLOCK_MONOTONIC_RAW) - begun)))


if __name__ == "__main__":
    main()

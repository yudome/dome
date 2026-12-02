#!/usr/bin/env python3
import math
import os
import signal
import sys
import time

FPS = 24
TAU = 2.0 * math.pi
HOLD = 1.2
OPEN = 3.3
DELAYS = (0.0, 0.55, 1.10)
RAMP = " .:-=+*#%@"
LIGHT = (-0.55, -0.84)
LEAF_ANGLE = math.radians(35.0)

STOPS = {
    "outer": [(0.0, (0x12, 0x1a, 0x2a)), (0.35, (0x2a, 0x3a, 0x5e)), (0.70, (0x5c, 0x7b, 0xb0)), (1.0, (0xb9, 0xcd, 0xf0))],
    "mid": [(0.0, (0x18, 0x20, 0x36)), (0.35, (0x3b, 0x4a, 0x78)), (0.72, (0x7d, 0x93, 0xc8)), (1.0, (0xd8, 0xe2, 0xf6))],
    "inner": [(0.0, (0x2a, 0x25, 0x42)), (0.40, (0x6d, 0x5f, 0x9e)), (0.78, (0xa9, 0x9a, 0xd0)), (1.0, (0xec, 0xe7, 0xf8))],
    "core": [(0.0, (0x0d, 0x0b, 0x18)), (0.35, (0x3b, 0x2f, 0x5c)), (0.70, (0x8a, 0x7b, 0xb8)), (1.0, (0xf2, 0xee, 0xfc))],
    "stem": [(0.0, (0x0f, 0x1d, 0x18)), (0.50, (0x2e, 0x4a, 0x3c)), (1.0, (0x7f, 0x9d, 0x84))],
    "leaf": [(0.0, (0x0f, 0x1f, 0x18)), (0.55, (0x35, 0x55, 0x3f)), (1.0, (0x93, 0xb2, 0x95))],
}

LAYERS = (
    ("outer", 8, 1.00, math.pi / 8.0),
    ("mid", 8, 1.00, 0.00),
    ("inner", 5, 1.00, 0.90),
)

SPAN = (1.00, 0.48, 0.28)


def rr_bloom(li, bl):
    return SPAN[li] * (0.26 + 0.74 * bl[li])

LEVELS = [0.70 + 0.30 * i / 9.0 for i in range(10)]


def interp(stops, u):
    if u <= stops[0][0]:
        return stops[0][1]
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
        for _lev in LEVELS:
            ESC.append("\x1b[38;2;%d;%d;%dm" % tuple(min(255, int(v * _lev + 0.5)) for v in _c))


def pick(name, cu, idx):
    i = 0 if cu <= 0.0 else (15 if cu >= 1.0 else int(cu * 15))
    return OFF[name] + i * 10 + idx


def clamp01(u):
    return 0.0 if u < 0.0 else (1.0 if u > 1.0 else u)


def smoothstep(u):
    u = clamp01(u)
    return u * u * (3.0 - 2.0 * u)


def size():
    try:
        got = os.get_terminal_size(sys.stdout.fileno())
        return got.columns, got.lines
    except OSError:
        return int(os.environ.get("COLUMNS", 80)), int(os.environ.get("LINES", 24))


def stem_axis(cx, R, sway, u):
    return cx + sway * 4.0 * R * (u ** 1.7)


def draw_stem(g, p, cols, rows, cx, neck, R, sway):
    span = rows - neck
    if span <= 0:
        return
    prevx = stem_axis(cx, R, sway, 0.0)
    for r in range(neck, rows):
        u = (r + 0.5 - neck) / span
        x = stem_axis(cx, R, sway, u)
        slope = x - prevx
        prevx = x
        half = (2.0 + math.floor(u + 0.5)) * 0.5
        cc = int(x)
        flank = "\\" if slope > 0.15 else ("/" if slope < -0.15 else ":")
        cu = 0.30 + 0.45 * u
        for c in range(max(0, int(x - half)), min(cols, int(x + half) + 1)):
            if abs(c + 0.5 - x) > half:
                continue
            at = r * cols + c
            if c == cc:
                g[at] = "|"
                p[at] = pick("stem", cu, 3)
            else:
                g[at] = flank
                p[at] = pick("stem", cu * 0.8, 2)


def draw_leaves(g, p, cols, rows, cx, neck, vis, R, sway):
    span = rows - vis
    if span <= 0:
        return
    for u0, frac, side in ((0.28, 0.60, -1.0), (0.58, 0.55, 1.0)):
        ln = frac * R
        if ln < 2.0:
            continue
        y0 = vis + u0 * span
        x0 = stem_axis(cx, R, sway, (y0 - neck) / (rows - neck)) + side * 0.55
        dxv = side * math.cos(LEAF_ANGLE)
        dyv = -math.sin(LEAF_ANGLE)
        widmax = 0.26 * ln
        r_lo = max(3, int(y0 - ln * 0.7) - 1)
        r_hi = min(rows, int(y0 + ln * 0.7) + 2)
        c_lo = max(0, int(x0 - ln * 1.25) - 2)
        c_hi = min(cols, int(x0 + ln * 1.25) + 3)
        for r in range(r_lo, r_hi):
            vy = r + 0.5 - y0
            for c in range(c_lo, c_hi):
                vx = (c + 0.5 - x0) * 0.5
                along = vx * dxv + vy * dyv
                if along < 0.0 or along >= ln:
                    continue
                v = along / ln
                wid = widmax * math.sin(math.pi * (0.05 + 0.95 * v)) ** 0.7
                across = vx * dyv - vy * dxv
                if abs(across) > wid:
                    continue
                at = r * cols + c
                if abs(across) < 0.40:
                    g[at] = "+" if v > 0.50 else "="
                    p[at] = pick("leaf", 0.95, 9)
                elif side * across < -(wid - 0.45):
                    g[at] = "."
                    p[at] = pick("leaf", 0.30, 2)
                else:
                    lit = side * across >= 0.0
                    g[at] = ":" if lit else "-"
                    p[at] = pick("leaf", (0.70 if lit else 0.40) + 0.25 * v, 6 if lit else 3)


def head(g, p, cols, rows, cx, cy, R, sway, breath, bl):
    rx = R * breath
    c0 = max(0, int(cx - 2.6 * R))
    c1 = min(cols, int(cx + 2.6 * R) + 1)
    r0 = max(3, int(rows * 0.14), int(cy - rx))
    r1 = min(rows, int(cy + rx) + 1)
    for r in range(r0, r1):
        vy = r + 0.5 - cy
        for c in range(c0, c1):
            vx = (c + 0.5 - cx) * 0.5
            rad = math.sqrt(vx * vx + vy * vy)
            if rad > rx * 1.05:
                continue
            dist = rad / rx
            a = math.atan2(vy, vx)
            at = r * cols + c
            hit = None
            for li, (name, count, wmax, ph) in enumerate(LAYERS):
                L = rr_bloom(li, bl) * rx
                if rad > L:
                    continue
                spacing = TAU / count
                half = 0.5 * spacing
                base = int(math.floor((a - ph - sway) / spacing))
                for k in (base - 1, base, base + 1):
                    ax = ph + sway + k * spacing
                    th = a - ax
                    if th > math.pi:
                        th -= TAU
                    elif th < -math.pi:
                        th += TAU
                    if abs(th) >= half:
                        continue
                    along = rad * math.cos(th)
                    if along <= 0.0 or along >= L:
                        continue
                    u = along / L
                    w = wmax * (1.0 - u ** 3.5) ** 0.30
                    qr = abs(th) / (w * half)
                    if qr > 1.0:
                        continue
                    d = 0.5 + 0.5 * (math.cos(ax) * LIGHT[0] + math.sin(ax) * LIGHT[1])
                    shade = 0.25 + 0.85 * (0.15 + 0.85 * d) * (1.0 - qr) ** 0.60 * (1.0 - 0.35 * u)
                    if name == "outer" and qr < 0.10 and u > 0.15:
                        shade *= 0.85
                    idx = 1 + int(clamp01(shade) * 6.99)
                    if qr > 0.94 or u > 0.96:
                        idx = min(idx, 2)
                    cu = 0.08 + 0.92 * shade
                    hit = (name, clamp01(cu), min(7, int(idx)))
            if hit is not None:
                g[at] = RAMP[hit[2]]
                p[at] = pick(hit[0], hit[1], hit[2])
            if dist < 0.20:
                kk = dist / 0.20
                if kk >= 0.78:
                    g[at] = "."
                    p[at] = pick("core", 0.10, 1)
                else:
                    bright = 0.25 + 0.75 * (1.0 - kk)
                    idx = max(1, min(8, int(bright * 8.99)))
                    g[at] = RAMP[idx]
                    p[at] = pick("core", bright, idx)


def build(t, cols, rows):
    g = [" "] * (cols * rows)
    p = [0] * (cols * rows)
    cx = cols * 0.5
    R = max(8.0, min(0.15 * cols, 0.26 * rows))
    sway = 0.038 * math.sin(TAU * t / 6.5) + 0.014 * math.sin(TAU * t / 17.0 + 1.3)
    breath = 1.0 + 0.012 * math.sin(TAU * t / 5.5)
    cy = max(rows * 0.40, R + 3.0) + 0.5 * math.sin(TAU * t / 6.5 + 0.6)
    bl = [smoothstep((t - HOLD - d) / OPEN) for d in DELAYS]
    neck = max(3, int(round(cy + 0.55 * R)))
    vis = max(3, int(round(cy + 0.95 * R * breath)))
    draw_stem(g, p, cols, rows, cx, neck, R, sway)
    head(g, p, cols, rows, cx, cy, R, sway, breath, bl)
    draw_leaves(g, p, cols, rows, cx, neck, vis, R, sway)
    return g, p


def ansi(g, p, cols, rows, prev):
    out = []
    last = -1
    for at in range(cols * rows):
        ch = g[at]
        pen = p[at] if ch != " " else 0
        if prev is not None:
            if prev[0][at] == ch and prev[1][at] == pen:
                continue
        elif ch == " ":
            continue
        r, c = divmod(at, cols)
        out.append("\x1b[%d;%dH" % (r + 1, c + 1))
        if ch == " ":
            out.append(" ")
            continue
        if pen != last:
            out.append(ESC[pen])
            last = pen
        out.append(ch)
    return "".join(out)


def text(t, cols, rows):
    g, _ = build(t, cols, rows)
    return "\n".join("".join(g[r * cols:(r + 1) * cols]).rstrip() for r in range(rows))


def leave(*_):
    sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
    sys.stdout.flush()
    sys.exit(0)


RESIZED = [False]


def resized(*_):
    RESIZED[0] = True


def main():
    fixed = os.environ.get("SCENE_T")
    scene_t = float(fixed) if fixed else None
    if "--text" in sys.argv:
        cols, rows = size()
        print(text(8.0 if scene_t is None else scene_t, cols, rows))
        return
    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    signal.signal(signal.SIGWINCH, resized)
    sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J")
    start = time.monotonic()
    shape = (0, 0)
    prev = None
    while True:
        begun = time.clock_gettime(time.CLOCK_MONOTONIC_RAW)
        cols, rows = size()
        if (cols, rows) != shape or RESIZED[0]:
            shape = (cols, rows)
            prev = None
            RESIZED[0] = False
            sys.stdout.write("\x1b[2J")
        t = scene_t if scene_t is not None else time.monotonic() - start
        g, p = build(t, cols, rows)
        sys.stdout.write("\x1b[?2026h" + ansi(g, p, cols, rows, prev) + "\x1b[?2026l")
        sys.stdout.flush()
        prev = (g, p)
        if scene_t is not None:
            signal.pause()
            continue
        time.sleep(max(0.0, 1.0 / FPS - (time.clock_gettime(time.CLOCK_MONOTONIC_RAW) - begun)))


if __name__ == "__main__":
    main()

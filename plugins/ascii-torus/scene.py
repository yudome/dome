#!/usr/bin/env python3
import math
import os
import signal
import sys
import time

RAMP = ".,-~:;=!*#$@"
FPS = 30
R1, R2, K2 = 1.0, 2.0, 5.0


def palette(index, count):
    u = index / max(1, count - 1)
    stops = [(0.0, (40, 30, 110)), (0.45, (60, 140, 230)), (0.8, (120, 230, 255)), (1.0, (255, 255, 255))]
    for (a, ca), (b, cb) in zip(stops, stops[1:]):
        if u <= b:
            k = (u - a) / (b - a)
            return tuple(int(ca[i] + (cb[i] - ca[i]) * k) for i in range(3))
    return stops[-1][1]


COLORS = ["\x1b[38;2;%d;%d;%dm" % palette(i, len(RAMP)) for i in range(len(RAMP))]


def size():
    try:
        got = os.get_terminal_size(sys.stdout.fileno())
        return got.columns, got.lines
    except OSError:
        return int(os.environ.get("COLUMNS", 80)), int(os.environ.get("LINES", 24))


def render(t, cols, rows):
    a, b = t * 0.9, t * 0.45
    ca, sa, cb, sb = math.cos(a), math.sin(a), math.cos(b), math.sin(b)
    scale = min(cols, rows * 2) * 0.42
    k1 = scale * K2 / (R1 + R2) / 1.25
    depth = [0.0] * (cols * rows)
    shade = [-1] * (cols * rows)
    rings = max(90, int(scale * 2.2))
    turns = max(240, int(scale * 6))
    for i in range(rings):
        theta = 2 * math.pi * i / rings
        ct, st = math.cos(theta), math.sin(theta)
        cx, cy = R2 + R1 * ct, R1 * st
        for j in range(turns):
            phi = 2 * math.pi * j / turns
            cp, sp = math.cos(phi), math.sin(phi)
            x = cx * (cb * cp + sa * sb * sp) - cy * ca * sb
            y = cx * (sb * cp - sa * cb * sp) + cy * ca * cb
            z = K2 + ca * cx * sp + cy * sa
            ooz = 1 / z
            col = int(cols / 2 + k1 * ooz * x * 2 * 0.5)
            row = int(rows / 2 - k1 * ooz * y * 0.5)
            if not (0 <= col < cols and 0 <= row < rows):
                continue
            light = cp * ct * sb - ca * ct * sp - sa * st + cb * (ca * st - ct * sa * sp)
            at = row * cols + col
            if ooz > depth[at]:
                depth[at] = ooz
                shade[at] = max(0, min(len(RAMP) - 1, int(light * 8))) if light > 0 else 0
    return shade


def text(shade, cols, rows):
    return ["".join(RAMP[v] if v >= 0 else " " for v in shade[r * cols:(r + 1) * cols]).rstrip() for r in range(rows)]


def ansi(shade, cols, rows):
    out = []
    for r in range(rows):
        out.append("\x1b[%d;1H" % (r + 1))
        last = -2
        for v in shade[r * cols:(r + 1) * cols]:
            if v < 0:
                out.append(" ")
                continue
            if v != last:
                out.append(COLORS[v])
                last = v
            out.append(RAMP[v])
    return "".join(out)


def leave(*_):
    sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
    sys.stdout.flush()
    sys.exit(0)


def main():
    fixed = os.environ.get("SCENE_T")
    if "--text" in sys.argv:
        cols, rows = size()
        print("\n".join(text(render(float(fixed or 0), cols, rows), cols, rows)))
        return
    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J")
    start = time.monotonic()
    while True:
        begun = time.clock_gettime(time.CLOCK_MONOTONIC_RAW)
        cols, rows = size()
        t = float(fixed) if fixed else time.monotonic() - start
        sys.stdout.write("\x1b[?2026h" + ansi(render(t, cols, rows), cols, rows) + "\x1b[?2026l")
        sys.stdout.flush()
        if fixed:
            signal.pause()
            continue
        time.sleep(max(0.0, 1 / FPS - (time.clock_gettime(time.CLOCK_MONOTONIC_RAW) - begun)))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
import math
import os
import signal
import sys
import time

RAMP = " .:-=+*#%@"


def leave(*_):
    sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
    sys.stdout.flush()
    sys.exit(0)


def main():
    signal.signal(signal.SIGTERM, leave)
    sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J")
    start = time.monotonic()
    while True:
        cols, rows = os.get_terminal_size(sys.stdout.fileno())
        t = time.monotonic() - start
        out = ["\x1b[?2026h"]
        for r in range(rows):
            out.append("\x1b[%d;1H" % (r + 1))
            for c in range(cols):
                v = 0.5 + 0.5 * math.sin(c * 0.12 + t * 2) * math.cos(r * 0.25 - t)
                level = int(v * (len(RAMP) - 1))
                out.append("\x1b[38;2;%d;%d;255m%s" % (40 + level * 20, 60 + level * 18, RAMP[level]))
        out.append("\x1b[?2026l")
        sys.stdout.write("".join(out))
        sys.stdout.flush()
        time.sleep(1 / 30)


if __name__ == "__main__":
    main()

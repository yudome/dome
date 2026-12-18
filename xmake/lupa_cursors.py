import os
import struct
import sys
import zlib
from pathlib import Path

VARIANTS = [
    ("Amber", "Bibata-Modern-Amber"),
    ("Classic", "Bibata-Modern-Classic"),
    ("Ice", "Bibata-Modern-Ice"),
]
SHAPES = ["left_ptr", "hand2", "xterm", "left_ptr_watch", "grabbing", "not-allowed"]
SIZE = 28
CANVAS = 48
HOTSPOT = 16


def find_image(body):
    if body[:4] != b"Xcur":
        raise ValueError("not an Xcursor file")
    _, _, _, count = struct.unpack_from("<4sIII", body, 0)
    best = None
    for index in range(count):
        kind, subtype, position = struct.unpack_from("<III", body, 16 + index * 12)
        if kind != 0xFFFD0002:
            continue
        width, height, xhot, yhot, _ = struct.unpack_from("<IIIII", body, position + 16)
        score = abs(width - SIZE)
        if best is None or score < best[0]:
            best = (score, width, height, xhot, yhot, position + 36)
    if best is None:
        raise ValueError("no image chunk")
    _, width, height, xhot, yhot, pixels = best
    return width, height, xhot, yhot, body[pixels:pixels + width * height * 4]


def convert(path):
    width, height, xhot, yhot, data = find_image(path.read_bytes())
    canvas = bytearray(CANVAS * CANVAS * 4)
    dx = HOTSPOT - xhot
    dy = HOTSPOT - yhot
    for y in range(height):
        ty = y + dy
        if ty < 0 or ty >= CANVAS:
            continue
        for x in range(width):
            tx = x + dx
            if tx < 0 or tx >= CANVAS:
                continue
            blue = data[(y * width + x) * 4 + 0]
            green = data[(y * width + x) * 4 + 1]
            red = data[(y * width + x) * 4 + 2]
            alpha = data[(y * width + x) * 4 + 3]
            if alpha == 0:
                continue
            if red <= alpha and green <= alpha and blue <= alpha:
                red = min(255, round(red * 255 / alpha))
                green = min(255, round(green * 255 / alpha))
                blue = min(255, round(blue * 255 / alpha))
            offset = (ty * CANVAS + tx) * 4
            canvas[offset + 0] = red
            canvas[offset + 1] = green
            canvas[offset + 2] = blue
            canvas[offset + 3] = alpha
    return bytes(canvas)


def write_png(path, pixels):
    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)

    raw = bytearray()
    for y in range(CANVAS):
        raw.append(0)
        raw.extend(pixels[y * CANVAS * 4:(y + 1) * CANVAS * 4])
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", CANVAS, CANVAS, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


def main():
    data = Path(os.environ.get("LUPA_DATA") or Path(os.environ.get("HOME") or "") / "lupa-data")
    destination = Path(sys.argv[1]) if len(sys.argv) > 1 else data / "cursors"
    source = Path(sys.argv[2]) if len(sys.argv) > 2 else Path("/usr/share/icons")
    missing = []
    for variant, folder in VARIANTS:
        for shape in SHAPES:
            file = source / folder / "cursors" / shape
            if not file.is_file():
                missing.append(str(file))
                continue
            write_png(destination / variant / (shape + ".png"), convert(file))
    if missing:
        print("bibata-cursor-theme not installed, skipping lupa cursors (pacman -S bibata-cursor-theme): " + missing[0], file=sys.stderr)
        return 0
    print("installed Bibata Modern cursors into " + str(destination))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

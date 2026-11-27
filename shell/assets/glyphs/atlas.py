#!/usr/bin/env python3
"""Regenerates the terminal wallpaper glyph atlases. Run by hand; the PNGs and maps are committed.

python3 atlas.py [font.ttf]   (default DejaVu Sans Mono)
"""
import os
import sys

from PIL import Image, ImageDraw, ImageFont

GLYPH_W, GLYPH_H = 20, 40
COLUMNS = 32
HERE = os.path.dirname(os.path.abspath(__file__))
LOW = "☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼"


def ascii8():
    chars = [" "] + list(LOW) + [chr(c) for c in range(0x20, 0x7F)] + ["⌂"]
    chars += [bytes([b]).decode("cp437") for b in range(0x80, 0x100)]
    return chars


def mono():
    chars = ascii8()
    for lo, hi in [(0xA0, 0x100), (0x2190, 0x2200), (0x2500, 0x2600), (0x2800, 0x2900)]:
        chars += [chr(c) for c in range(lo, hi)]
    seen, out = set(), []
    for ch in chars:
        if ch not in seen:
            seen.add(ch)
            out.append(ch)
    return out


def braille(draw, x, y, ch):
    bits = ord(ch) - 0x2800
    dots = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)]
    r = 2.4
    for bit, (cx, cy) in enumerate(dots):
        if bits & (1 << bit):
            px = x + 5 + cx * 10
            py = y + 6 + cy * 9.5
            draw.ellipse([px - r, py - r, px + r, py + r], fill=255)


def blocks(draw, x, y, ch):
    c = ord(ch)
    w, h = GLYPH_W, GLYPH_H
    if c == 0x2588:
        draw.rectangle([x, y, x + w - 1, y + h - 1], fill=255)
    elif 0x2581 <= c <= 0x2587:
        top = y + h - round(h * (c - 0x2580) / 8)
        draw.rectangle([x, top, x + w - 1, y + h - 1], fill=255)
    elif 0x2589 <= c <= 0x258F:
        draw.rectangle([x, y, x + round(w * (0x2590 - c) / 8) - 1, y + h - 1], fill=255)
    elif c == 0x2580:
        draw.rectangle([x, y, x + w - 1, y + h // 2 - 1], fill=255)
    elif c == 0x2590:
        draw.rectangle([x + w // 2, y, x + w - 1, y + h - 1], fill=255)
    elif c in (0x2591, 0x2592, 0x2593):
        level = {0x2591: 64, 0x2592: 128, 0x2593: 192}[c]
        draw.rectangle([x, y, x + w - 1, y + h - 1], fill=level)
    else:
        return False
    return True


def build(name, chars, font):
    rows = (len(chars) + COLUMNS - 1) // COLUMNS
    image = Image.new("L", (COLUMNS * GLYPH_W, rows * GLYPH_H), 0)
    draw = ImageDraw.Draw(image)
    ascent, descent = font.getmetrics()
    baseline = (GLYPH_H - (ascent + descent)) // 2 + ascent
    for index, ch in enumerate(chars):
        x, y = (index % COLUMNS) * GLYPH_W, (index // COLUMNS) * GLYPH_H
        if 0x2800 <= ord(ch) <= 0x28FF:
            braille(draw, x, y, ch)
            continue
        if blocks(draw, x, y, ch):
            continue
        draw.text((x + GLYPH_W / 2, y + baseline), ch, font=font, fill=255, anchor="ms")
    rgba = Image.merge("RGBA", [Image.new("L", image.size, 255)] * 3 + [image])
    rgba.save(os.path.join(HERE, name + ".png"), optimize=True)
    with open(os.path.join(HERE, name + ".map"), "w") as out:
        out.write("%d %d %d %d\n" % (COLUMNS, rows, GLYPH_W, GLYPH_H))
        for i in range(0, len(chars), 16):
            out.write(" ".join("%x" % ord(ch) for ch in chars[i:i + 16]) + "\n")


def main():
    path = sys.argv[1] if len(sys.argv) > 1 else "/usr/share/fonts/TTF/DejaVuSansMono.ttf"
    font = ImageFont.truetype(path, 33)
    build("ascii8", ascii8(), font)
    build("mono", mono(), font)


if __name__ == "__main__":
    main()

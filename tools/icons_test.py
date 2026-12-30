#!/usr/bin/env python3
import os
import re
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from icons import LIGHT, VIEW, pack_icns, pack_ico, recolor

root = Path(os.environ["TEST_SRCDIR"]) if os.environ.get("TEST_SRCDIR") else Path(__file__).resolve().parent.parent
sources = sorted((root / "assets/icons").glob("*.svg"))
assert sources
for source in sources:
    svg = source.read_text()
    ET.fromstring(svg)
    assert VIEW in svg, source
    colors = set(re.findall(r'"(#[^"]+)"', svg))
    assert colors <= set(LIGHT), (source, colors - set(LIGHT))
    light = set(re.findall(r'"(#[^"]+)"', recolor(svg, "light")))
    assert light == {LIGHT[c] for c in colors}, source

ico = pack_ico([(16, b"abc"), (256, b"defgh")])
assert struct.unpack_from("<HHH", ico) == (0, 1, 2)
for index, (side, data) in enumerate([(16, b"abc"), (0, b"defgh")]):
    entry = struct.unpack_from("<BBBBHHII", ico, 6 + 16 * index)
    assert entry[0] == side
    assert ico[entry[7]:entry[7] + entry[6]] == data

icns = pack_icns([("ic07", b"abc")])
assert icns == b"icns" + struct.pack(">I", 19) + b"ic07" + struct.pack(">I", 11) + b"abc"
png = (root / "icon.png").read_bytes()
assert png[:8] == b"\x89PNG\r\n\x1a\n"
assert struct.unpack_from(">II", png, 16) == (512, 512)
assert (root / "favicon.png").read_bytes() == png
print("icons ok")

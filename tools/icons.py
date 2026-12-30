#!/usr/bin/env python3
import argparse
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import die, root

FORMATS = ["svg", "png", "pdf", "ico", "icns"]
TONES = ["dark", "light"]
PNG_SIZES = [16, 32, 48, 64, 128, 256, 512, 1024]
ICO_SIZES = [16, 32, 48, 64, 128, 256]
ICNS_SIZES = {
    "ic11": 32,
    "ic12": 64,
    "ic07": 128,
    "ic08": 256,
    "ic13": 256,
    "ic09": 512,
    "ic14": 512,
    "ic10": 1024,
}
LIGHT = {
    "#0b0b0c": "#f4f4f5",
    "#ffffff": "#0b0b0c",
    "#8b8b90": "#909096",
    "#3a3a3e": "#cfcfd4",
}
VIEW = 'viewBox="0 0 100 100"'
MAC_VIEW = 'viewBox="-12.136 -12.136 124.272 124.272"'


def recolor(svg, tone):
    if tone == "dark":
        return svg
    return re.sub("#[0-9a-f]{6}", lambda m: LIGHT.get(m[0], m[0]), svg)


def render(svg, kind, size):
    argv = ["rsvg-convert", "--format", kind, "--width", str(size), "--height", str(size)]
    return subprocess.run(argv, input=svg.encode(), stdout=subprocess.PIPE, check=True).stdout


def pack_ico(images):
    offset = 6 + 16 * len(images)
    head = struct.pack("<HHH", 0, 1, len(images))
    for size, png in images:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
    return head + b"".join(png for _, png in images)


def pack_icns(images):
    body = b"".join(kind.encode() + struct.pack(">I", len(png) + 8) + png for kind, png in images)
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def export(svg, stem, formats, sizes):
    if "svg" in formats:
        stem.with_suffix(".svg").write_text(svg)
    if "png" in formats:
        for size in sizes:
            stem.with_name(f"{stem.name}-{size}.png").write_bytes(render(svg, "png", size))
    if "pdf" in formats:
        stem.with_suffix(".pdf").write_bytes(render(svg, "pdf", 1024))
    if "ico" in formats:
        stem.with_suffix(".ico").write_bytes(pack_ico([(s, render(svg, "png", s)) for s in ICO_SIZES]))
    if "icns" in formats:
        mac = svg.replace(VIEW, MAC_VIEW)
        stem.with_suffix(".icns").write_bytes(pack_icns([(k, render(mac, "png", s)) for k, s in ICNS_SIZES.items()]))


def main():
    sources = {p.stem: p for p in sorted((root() / "assets/icons").glob("*.svg"))}
    parser = argparse.ArgumentParser(prog="nix run .#icons --", description="Export assets/icons.")
    parser.add_argument("names", nargs="*", metavar="icon", help=f"{', '.join(sources)}; all by default")
    parser.add_argument("--format", nargs="+", choices=FORMATS, default=FORMATS)
    parser.add_argument("--tone", nargs="+", choices=TONES, default=TONES)
    parser.add_argument("--size", nargs="+", type=int, default=PNG_SIZES, help="png sizes in pixels")
    parser.add_argument("--out", type=Path, default=root() / "build/icons")
    args = parser.parse_args()
    if unknown := set(args.names) - set(sources):
        parser.error(f"no icon named {', '.join(sorted(unknown))}; there is {', '.join(sources)}")
    if min(args.size) < 1:
        parser.error("sizes start at 1")
    if set(args.format) != {"svg"} and not shutil.which("rsvg-convert"):
        die("rsvg-convert is missing (package librsvg); only --format svg works without it")
    out = Path(os.environ.get("BUILD_WORKING_DIRECTORY", ".")) / args.out.expanduser()
    for name in args.names or sources:
        folder = out / name
        folder.mkdir(parents=True, exist_ok=True)
        for tone in args.tone:
            export(recolor(sources[name].read_text(), tone), folder / f"{name}-{tone}", args.format, args.size)
    if "png" in args.format and "dome" in (args.names or sources):
        png = render(recolor(sources["dome"].read_text(), "dark"), "png", 512)
        (root() / "icon.png").write_bytes(png)
        (root() / "favicon.png").write_bytes(png)
    print(f"exported to {out}")


if __name__ == "__main__":
    main()

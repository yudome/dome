#!/usr/bin/env python3
import argparse
import concurrent.futures
import io
import json
import random
import struct
import sys
import time
import urllib.request
import zlib
from collections import Counter, defaultdict
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DATA_ROOT = paths.data()
LINUX_MAP = {
    "push-button": "button",
    "link": "link",
    "label": "text",
    "text": "field",
    "toggle-button": "checkbox",
    "radio-button": "checkbox",
    "check-box": "checkbox",
    "slider": "slider",
    "icon": "icon",
    "combo-box": "field",
    "spin-button": "field",
    "menu": "other",
    "menu-item": "other",
    "tree-item": "other",
    "table-cell": "other",
    "page-tab": "other",
    "list-item": "other",
    "check-menu-item": "other",
    "radio-menu-item": "other",
    "canvas": "other",
    "scroll-bar": "other",
    "panel": "other",
    "page-tab-list": "other",
    "tool-bar": "other",
    "info-bar": "other",
}

MAC_MAP = {
    "AXStaticText": "text",
    "AXTextField": "field",
    "AXTextArea": "field",
    "AXComboBox": "field",
    "AXPopUpButton": "field",
    "AXIncrementor": "field",
    "AXButton": "button",
    "AXCheckBox": "checkbox",
    "AXRadioButton": "checkbox",
    "AXDisclosureTriangle": "checkbox",
    "AXSlider": "slider",
    "AXValueIndicator": "slider",
    "AXImage": "icon",
    "AXDockItem": "icon",
    "AXMenuItem": "other",
    "AXCell": "other",
    "AXGroup": "other",
    "AXRadioGroup": "other",
    "AXTabGroup": "other",
    "AXOutline": "other",
    "AXScrollBar": "other",
    "AXSplitter": "other",
    "AXRulerMarker": "other",
    "AXColorWell": "other",
    "AXProgressIndicator": "other",
}

BASE = "https://huggingface.co/datasets/OS-Copilot/OS-Atlas-data/resolve/main/desktop_domain/"


class RemoteFile:
    def __init__(self, url):
        self.url = url
        req = urllib.request.Request(url, headers={"Range": "bytes=0-0"})
        with urllib.request.urlopen(req, timeout=60) as r:
            self.size = int(r.headers["Content-Range"].split("/")[1])
        self.pos = 0

    def seekable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, off, whence=0):
        if whence == 0:
            self.pos = off
        elif whence == 1:
            self.pos += off
        else:
            self.pos = self.size + off
        return self.pos

    def read(self, n=-1):
        if n is None or n < 0:
            n = self.size - self.pos
        if n <= 0 or self.pos >= self.size:
            return b""
        end = min(self.size, self.pos + n) - 1
        for attempt in range(5):
            try:
                req = urllib.request.Request(self.url, headers={"Range": f"bytes={self.pos}-{end}"})
                with urllib.request.urlopen(req, timeout=120) as r:
                    b = r.read()
                self.pos += len(b)
                return b
            except Exception:
                if attempt == 4:
                    raise
                time.sleep(1 + attempt)

    def fetch_range(self, start, end):
        for attempt in range(5):
            try:
                req = urllib.request.Request(self.url, headers={"Range": f"bytes={start}-{end}"})
                with urllib.request.urlopen(req, timeout=180) as r:
                    return r.read()
            except Exception:
                if attempt == 4:
                    raise
                time.sleep(1 + attempt)


def build_index(os_name, out, cache):
    if cache.exists():
        return json.loads(cache.read_text())
    import zipfile
    url = f"{BASE}{os_name}_images.zip"
    rf = RemoteFile(url)
    z = zipfile.ZipFile(rf)
    idx = {}
    for inf in z.infolist():
        if inf.filename not in idx:
            idx[inf.filename] = {
                "size": inf.file_size,
                "csize": inf.compress_size,
                "method": inf.compress_type,
                "offset": inf.header_offset,
            }
    cache.write_text(json.dumps(idx))
    return idx


def load_annotations(os_name, out, mp):
    src = out / f"{os_name}_splited.json"
    if not src.exists():
        url = f"{BASE}{os_name}_splited.json"
        urllib.request.urlretrieve(url, src)
    data = json.loads(src.read_text())
    merged = defaultdict(list)
    for sample in data:
        fn = sample["img_filename"]
        for e in sample.get("elements", []):
            dt = e.get("data_type")
            if dt is None:
                if os_name == "macos":
                    dt = "AXStaticText"
                else:
                    continue
            cls = mp.get(dt)
            if cls is None:
                continue
            b = e.get("bbox")
            if not b or len(b) != 4:
                continue
            x1, y1, x2, y2 = [float(v) for v in b]
            x1 = max(0.0, min(1.0, x1))
            y1 = max(0.0, min(1.0, y1))
            x2 = max(0.0, min(1.0, x2))
            y2 = max(0.0, min(1.0, y2))
            if x2 - x1 < 0.001 or y2 - y1 < 0.001:
                continue
            merged[fn].append({"label": cls, "bbox": [x1, y1, x2, y2]})
    return merged


def select_images(merged, idx, count, seed):
    available = [fn for fn in merged if fn in idx and merged[fn]]
    rare = {"slider": 100, "icon": 15, "checkbox": 4, "field": 1}
    def score(fn):
        return sum(rare.get(b["label"], 0) for b in merged[fn])
    ranked = sorted(available, key=lambda fn: (-score(fn), capture(fn)))
    rare_cut = max(1, count // 2)
    chosen = ranked[:rare_cut]
    rest = [fn for fn in available if fn not in set(chosen)]
    rnd = random.Random(seed)
    rnd.shuffle(rest)
    chosen += rest[: max(0, count - len(chosen))]
    return chosen


def capture(fn):
    return fn


def extract_entry(url, entry, dest):
    if dest.exists() and dest.stat().st_size == entry["size"]:
        return
    rf = RemoteFile(url)
    head = rf.fetch_range(entry["offset"], entry["offset"] + 29)
    sig, ver, flags, method, mtime, mdate, crc, csize, usize, nlen, elen = struct.unpack("<IHHHHHIIIHH", head)
    if sig != 0x04034B50:
        raise RuntimeError("bad local header")
    data_start = entry["offset"] + 30 + nlen + elen
    data_end = data_start + entry["csize"] - 1
    raw = rf.fetch_range(data_start, data_end)
    if entry["method"] == 0:
        payload = raw
    elif entry["method"] == 8:
        payload = zlib.decompress(raw, -15)
    else:
        raise RuntimeError(f"method {entry['method']}")
    tmp = dest.with_suffix(".tmp")
    tmp.write_bytes(payload)
    tmp.replace(dest)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(DATA_ROOT / "train/detector/data/os-atlas"))
    ap.add_argument("--linux", type=int, default=600)
    ap.add_argument("--macos", type=int, default=400)
    ap.add_argument("--workers", type=int, default=8)
    ap.add_argument("--seed", type=int, default=42)
    args = ap.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    for os_name, count, mp, seed in [
        ("linux", args.linux, LINUX_MAP, args.seed),
        ("macos", args.macos, MAC_MAP, args.seed + 1),
    ]:
        if count <= 0:
            continue
        idx = build_index(os_name, out, out / f"{os_name}_zip_index.json")
        merged = load_annotations(os_name, out, mp)
        chosen = select_images(merged, idx, count, seed)
        img_dir = out / "images" / os_name
        img_dir.mkdir(parents=True, exist_ok=True)
        url = f"{BASE}{os_name}_images.zip"
        started = time.time()
        with concurrent.futures.ThreadPoolExecutor(args.workers) as ex:
            futs = []
            for fn in chosen:
                futs.append(ex.submit(extract_entry, url, idx[fn], img_dir / fn))
            done = 0
            for f in concurrent.futures.as_completed(futs):
                f.result()
                done += 1
                if done % 50 == 0:
                    print(f"{os_name}: {done}/{len(chosen)} {time.time() - started:.0f}s", flush=True)
        records = []
        counts = Counter()
        for fn in chosen:
            p = img_dir / fn
            with Image.open(p) as im:
                w, h = im.size
            boxes = []
            for b in merged[fn]:
                x1, y1, x2, y2 = b["bbox"]
                bx = x1 * w
                by = y1 * h
                bw = (x2 - x1) * w
                bh = (y2 - y1) * h
                if bw >= 2 and bh >= 2:
                    boxes.append({"label": b["label"], "bbox": [bx, by, bw, bh]})
                    counts[b["label"]] += 1
            records.append({"source": f"os_atlas_{os_name}", "image": str(p.relative_to(out)), "width": w, "height": h, "boxes": boxes})
        (out / f"{os_name}_selected.json").write_text(json.dumps(records))
        print(f"{os_name}: selected={len(records)} boxes={sum(counts.values())} classes={dict(counts)} bytes={sum(idx[fn]['size'] for fn in chosen)}")


if __name__ == "__main__":
    main()

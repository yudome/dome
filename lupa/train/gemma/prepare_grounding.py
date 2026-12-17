import argparse
import concurrent.futures
import hashlib
import io
import json
import math
import os
import random
import re
import struct
import time
import urllib.request
import zipfile
import zlib
from collections import Counter, defaultdict
from pathlib import Path

from PIL import Image, ImageFile

ImageFile.LOAD_TRUNCATED_IMAGES = True
Image.MAX_IMAGE_PIXELS = 64_000_000

ROOT = Path.home() / "lupa-data" / "train" / "gemma"
RAW = ROOT / "data" / "raw"
OUT = ROOT / "data" / "grounding"
BENCH = Path.home() / "lupa-data" / "bench" / "gemma"
DETECTOR = Path.home() / "lupa-data" / "train" / "detector" / "data"
MAX_SIDE = 1280
TARGET_PER_PLATFORM = 20000
TEST_FRACTION = 0.10
DHASH_LIMIT = 6

GROUND_PROMPT = (
    "Look at the screenshot and locate the UI element described by the target. "
    "Click the center of the target element. "
    'Output only a JSON object {"x": <int>, "y": <int>} where x and y are normalized '
    "coordinates between 0 and 1000 measured from the top-left of the image.\n"
    "Target: {instruction}"
)

SEEK_BASE = "https://huggingface.co/datasets/OS-Copilot/OS-Atlas-data/resolve/main/web_domain/seeclick_web_image_"
SEEK_PARTS = ["aa", "ab", "ac", "ad"]
SEEK_SIZES = [32212254720, 32212254720, 32212254720, 30544776307]


def dhash_img(img):
    g = img.convert("L").resize((9, 8), Image.BILINEAR)
    px = list(g.getdata())
    bits = 0
    for y in range(8):
        row = px[y * 9:(y + 1) * 9]
        for x in range(8):
            bits = (bits << 1) | (1 if row[x] > row[x + 1] else 0)
    return bits


def file_hashes(data):
    im = Image.open(io.BytesIO(data))
    im.load()
    return hashlib.sha256(data).hexdigest(), dhash_img(im), im


def load_eval_hashes():
    cache = OUT / "screenspot_hashes.json"
    if cache.exists():
        d = json.loads(cache.read_text())
        return set(d["sha"]), d["dhash"]
    eval_shas = set()
    eval_dh = []
    paths = []
    ss = BENCH / "screenspot-v2"
    for sub in ("images", "images100"):
        d = ss / sub
        if d.exists():
            paths.extend(p for p in d.rglob("*") if p.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp"))
    zpath = ss / "screenspotv2_image.zip"
    if zpath.exists():
        with zipfile.ZipFile(zpath) as z:
            for n in z.namelist():
                if n.lower().endswith((".png", ".jpg", ".jpeg", ".webp")):
                    data = z.read(n)
                    try:
                        sh, dh, _ = file_hashes(data)
                    except Exception:
                        continue
                    if sh not in eval_shas:
                        eval_shas.add(sh)
                        eval_dh.append(dh)
    for p in paths:
        data = p.read_bytes()
        try:
            sh, dh, _ = file_hashes(data)
        except Exception:
            continue
        if sh not in eval_shas:
            eval_shas.add(sh)
            eval_dh.append(dh)
    cache.parent.mkdir(parents=True, exist_ok=True)
    cache.write_text(json.dumps({"sha": sorted(eval_shas), "dhash": eval_dh, "count": len(eval_shas)}))
    return eval_shas, eval_dh


class Deduper:
    def __init__(self, eval_shas, eval_dh):
        self.eval_shas = eval_shas
        self.eval_dh = eval_dh
        self.seen_sha = set()
        self.checked = 0
        self.eval_exact = 0
        self.eval_near = 0
        self.cross_dup = 0
        self.kept = 0
        self.matches = []

    def check(self, data, source_id):
        self.checked += 1
        try:
            sh, dh, im = file_hashes(data)
        except Exception:
            return None
        if sh in self.eval_shas:
            self.eval_exact += 1
            self.matches.append({"id": source_id, "kind": "eval_exact"})
            return None
        for ed in self.eval_dh:
            if (ed ^ dh).bit_count() <= DHASH_LIMIT:
                self.eval_near += 1
                self.matches.append({"id": source_id, "kind": "eval_near"})
                return None
        if sh in self.seen_sha:
            self.cross_dup += 1
            return None
        self.seen_sha.add(sh)
        self.kept += 1
        return sh, dh, im


def normalize_bbox(bbox):
    if not bbox or len(bbox) != 4:
        return None
    x1, y1, x2, y2 = [float(v) for v in bbox]
    if not all(math.isfinite(v) for v in (x1, y1, x2, y2)):
        return None
    x1, y1, x2, y2 = max(0.0, min(1.0, x1)), max(0.0, min(1.0, y1)), max(0.0, min(1.0, x2)), max(0.0, min(1.0, y2))
    if x2 <= x1 or y2 <= y1:
        return None
    if x2 - x1 < 0.002 or y2 - y1 < 0.002:
        return None
    return [x1, y1, x2, y2]


def clean_instruction(text):
    if not isinstance(text, str):
        return None
    t = re.sub(r"\s+", " ", text).strip()
    if len(t) < 2 or len(t) > 300:
        return None
    if not re.search(r"[A-Za-z0-9]", t):
        return None
    return t


class ImageSink:
    def __init__(self, deduper):
        self.dedupe = deduper
        self.imgdir = OUT / "images"
        self.counter = 0
        self.manifest = []
        self.groups = defaultdict(list)
        self.source_rows = Counter()
        self.source_imgs = Counter()
        self.saved = {}

    def add_image(self, platform, source, source_id, data, elements):
        if not elements:
            return False
        res = self.dedupe.check(data, f"{source}:{source_id}")
        if res is None:
            return False
        sh, dh, im = res
        if im.width < 32 or im.height < 32:
            return False
        w, h = im.size
        scale = min(1.0, MAX_SIDE / max(w, h))
        nw, nh = max(1, int(round(w * scale))), max(1, int(round(h * scale)))
        if scale < 1.0:
            im = im.resize((nw, nh), Image.LANCZOS)
        if im.mode != "RGB":
            im = im.convert("RGB")
        name = f"{sh[:20]}.jpg"
        sub = self.imgdir / platform
        sub.mkdir(parents=True, exist_ok=True)
        path = sub / name
        if not path.exists():
            im.save(path, format="JPEG", quality=88, optimize=False)
        rel = f"{platform}/{name}"
        key = f"{platform}:{source}:{source_id}"
        rows = []
        for e in elements:
            ins = clean_instruction(e.get("instruction"))
            if not ins:
                continue
            bb = normalize_bbox(e.get("bbox"))
            if bb is None:
                continue
            cx, cy = (bb[0] + bb[2]) / 2.0, (bb[1] + bb[3]) / 2.0
            x1000 = max(0, min(1000, int(round(cx * 1000))))
            y1000 = max(0, min(1000, int(round(cy * 1000))))
            rows.append({
                "instruction": ins,
                "bbox": bb,
                "x1000": x1000,
                "y1000": y1000,
                "data_type": e.get("data_type", ""),
            })
        if not rows:
            return False
        self.groups[(platform, source)].append({
            "key": key,
            "platform": platform,
            "source": source,
            "source_id": source_id,
            "image": rel,
            "saved_w": nw if scale < 1.0 else w,
            "saved_h": nh if scale < 1.0 else h,
            "rows": rows,
        })
        self.source_imgs[(platform, source)] += 1
        self.source_rows[(platform, source)] += len(rows)
        return True


def add_os_atlas_existing(sink):
    base = RAW / "os-atlas"
    for os_name in ("linux", "macos"):
        js = base / f"{os_name}_splited.json"
        if not js.exists():
            continue
        items = json.loads(js.read_text())
        imgdir = DETECTOR / "os-atlas" / "images" / os_name
        if not imgdir.exists():
            continue
        for num, item in enumerate(items):
            fn = item.get("img_filename", "")
            p = imgdir / fn
            if not p.exists():
                continue
            sink.add_image("desktop", "os_atlas", f"{os_name}/{fn}", p.read_bytes(), item.get("elements", []))
            if num % 1000 == 0:
                print(f"os_atlas existing {os_name} {num}/{len(items)}", flush=True)


def add_zip_mobile(sink, json_name, zip_path, source, order_seed, min_rows=None):
    js = RAW / "os-atlas" / json_name
    zp = RAW / "os-atlas" / zip_path
    if not js.exists() or not zp.exists():
        print(f"missing mobile source {json_name} {zp.exists()}", flush=True)
        return
    items = json.loads(js.read_text())
    rng = random.Random(order_seed)
    idxs = list(range(len(items)))
    rng.shuffle(idxs)
    with zipfile.ZipFile(zp) as z:
        names = set(z.namelist())
        for j, i in enumerate(idxs):
            item = items[i]
            fn = item.get("img_filename", "")
            if fn not in names:
                if fn.lstrip("./") in names:
                    fn = fn.lstrip("./")
                else:
                    continue
            try:
                data = z.read(fn)
            except Exception:
                continue
            sink.add_image("mobile", source, fn, data, item.get("elements", []))
            if j % 2000 == 0:
                print(f"{source} {j}/{len(items)} groups={len(sink.groups[('mobile', source)])}", flush=True)
            if min_rows and sum(len(g["rows"]) for g in sink.groups[("mobile", source)]) >= min_rows:
                break


def iter_json_array(path, chunk=4 * 1024 * 1024):
    import codecs
    dec = json.JSONDecoder()
    decoder = codecs.getincrementaldecoder("utf-8")()
    buf = ""
    started = False
    with open(path, "rb") as f:
        while True:
            raw = f.read(chunk)
            buf += decoder.decode(raw, final=not raw)
            while True:
                s = buf.lstrip()
                if not s:
                    buf = ""
                    break
                if not started:
                    if s[0] == "[":
                        started = True
                        buf = s[1:]
                        continue
                    buf = s
                    break
                if s[0] == ",":
                    buf = s[1:]
                    continue
                if s[0] == "]":
                    return
                try:
                    obj, end = dec.raw_decode(s)
                except json.JSONDecodeError:
                    buf = s
                    break
                buf = s[end:]
                yield obj
            if not raw:
                return


def select_seeclick_items(path, reservoir=2600, seed=7):
    rng = random.Random(seed)
    kept = []
    total = 0
    total_el = 0
    for item in iter_json_array(path):
        total += 1
        els = item.get("elements") or []
        valid = []
        for e in els:
            ins = clean_instruction(e.get("instruction"))
            bb = normalize_bbox(e.get("bbox"))
            if ins and bb:
                valid.append({"instruction": ins, "bbox": bb, "data_type": e.get("data_type", "")})
        total_el += len(valid)
        if len(valid) < 3:
            continue
        rec = {"img_filename": item.get("img_filename"), "elements": valid[:14]}
        if len(kept) < reservoir:
            kept.append(rec)
        else:
            j = rng.randrange(total)
            if j < reservoir:
                kept[j] = rec
        if total % 50000 == 0:
            print(f"seeclick json scanned {total} items kept {len(kept)}", flush=True)
    print(f"seeclick json done items={total} valid_elements={total_el} kept={len(kept)}", flush=True)
    rng.shuffle(kept)
    return kept


class SplitZipRemote:
    def __init__(self):
        self.offs = [0, SEEK_SIZES[0], SEEK_SIZES[0] + SEEK_SIZES[1], SEEK_SIZES[0] + SEEK_SIZES[1] + SEEK_SIZES[2]]
        self.total = sum(SEEK_SIZES)
        self.urls = [SEEK_BASE + p for p in SEEK_PARTS]

    def part_for(self, pos):
        for i in range(3, -1, -1):
            if pos >= self.offs[i]:
                return i
        return 0

    def fetch_range(self, off, length, attempts=5):
        out = bytearray()
        end = off + length
        pos = off
        while pos < end:
            pi = self.part_for(pos)
            pe = min(end, self.offs[pi] + SEEK_SIZES[pi])
            for attempt in range(attempts):
                try:
                    req = urllib.request.Request(self.urls[pi], headers={"Range": f"bytes={pos - self.offs[pi]}-{pe - self.offs[pi] - 1}", "User-Agent": "lupa-train"})
                    with urllib.request.urlopen(req, timeout=180) as r:
                        b = r.read()
                    if len(b) != pe - pos:
                        raise IOError(f"short range {len(b)} {pe - pos}")
                    out += b
                    pos += len(b)
                    break
                except Exception:
                    if attempt == attempts - 1:
                        raise
                    time.sleep(1 + attempt)
        return bytes(out)

    def fetch_range_parallel(self, off, length, chunk=2 * 1024 * 1024, workers=8):
        if length <= chunk * 2:
            return self.fetch_range(off, length)
        pieces = [(a, min(length, a + chunk)) for a in range(0, length, chunk)]
        out = [None] * len(pieces)
        def get(idx):
            a, b = pieces[idx]
            return idx, self.fetch_range(off + a, b - a)
        with concurrent.futures.ThreadPoolExecutor(workers) as ex:
            for idx, data in ex.map(get, range(len(pieces))):
                out[idx] = data
        return b"".join(out)

    def read_cd(self, cache):
        if cache.exists():
            meta = json.loads((cache.parent / "seeclick_cd_meta.json").read_text())
            return cache.read_bytes(), meta
        tail = self.fetch_range(self.total - 22 - 65536, 22 + 65536)
        eocd = tail.rfind(b"PK\x05\x06")
        if eocd < 0:
            raise RuntimeError("no EOCD")
        loc = tail[eocd - 20:eocd]
        if loc[:4] != b"PK\x06\x07":
            raise RuntimeError("no zip64 locator")
        zoff = struct.unpack("<Q", loc[8:16])[0]
        zo = self.fetch_range(zoff, 56)
        if zo[:4] != b"PK\x06\x06":
            raise RuntimeError("no zip64 eocd")
        total_entries, cd_size, cd_off = struct.unpack("<QQQ", zo[32:56])
        print(f"seeclick zip64 entries={total_entries} cd_size={cd_size} cd_off={cd_off}", flush=True)
        t0 = time.time()
        cd = self.fetch_range_parallel(cd_off, cd_size, chunk=2 * 1024 * 1024, workers=10)
        print(f"seeclick cd fetched {len(cd)} bytes in {time.time()-t0:.1f}s", flush=True)
        cache.parent.mkdir(parents=True, exist_ok=True)
        cache.write_bytes(cd)
        meta = {"entries": total_entries, "cd_size": cd_size, "cd_off": cd_off}
        (cache.parent / "seeclick_cd_meta.json").write_text(json.dumps(meta))
        return cd, meta

    def parse_cd(self, cd, wanted):
        wanted_exact = set(wanted)
        wanted_base = defaultdict(list)
        for w in wanted:
            wanted_base[os.path.basename(w)].append(w)
        found = {}
        n = len(cd)
        pos = 0
        name_samples = []
        count = 0
        while pos + 46 <= n:
            sig = struct.unpack_from("<I", cd, pos)[0]
            if sig != 0x02014b50:
                break
            (flags, method, mtime, mdate, crc, csize, usize, nlen, elen, clen, disk, iattr, eattr, lho) = struct.unpack_from("<HHHHIIIHHHHHII", cd, pos + 8)
            name_start = pos + 46
            name = cd[name_start:name_start + nlen].decode("utf-8", "replace")
            extra = cd[name_start + nlen:name_start + nlen + elen]
            if csize == 0xFFFFFFFF or usize == 0xFFFFFFFF or lho == 0xFFFFFFFF:
                ep = 0
                while ep + 4 <= len(extra):
                    hid, hsz = struct.unpack_from("<HH", extra, ep)
                    if hid == 0x0001:
                        vals = extra[ep + 4:ep + 4 + hsz]
                        vp = 0
                        if usize == 0xFFFFFFFF:
                            usize = struct.unpack_from("<Q", vals, vp)[0]
                            vp += 8
                        if csize == 0xFFFFFFFF:
                            csize = struct.unpack_from("<Q", vals, vp)[0]
                            vp += 8
                        if lho == 0xFFFFFFFF:
                            lho = struct.unpack_from("<Q", vals, vp)[0]
                            vp += 8
                        break
                    ep += 4 + hsz
            count += 1
            if len(name_samples) < 12:
                name_samples.append(name)
            if name in wanted_exact:
                found[name] = {"name": name, "method": method, "flags": flags, "csize": csize, "usize": usize, "offset": lho}
            else:
                base = os.path.basename(name)
                if base in wanted_base:
                    for w in wanted_base[base]:
                        if w not in found:
                            found[w] = {"name": name, "method": method, "flags": flags, "csize": csize, "usize": usize, "offset": lho}
            pos = name_start + nlen + elen + clen
        print(f"seeclick cd parsed entries={count} found={len(found)}/{len(wanted)} samples={name_samples[:5]}", flush=True)
        return found

    def read_entry(self, ent):
        lh = self.fetch_range(ent["offset"], 30)
        sig, ver, flags, method, mtime, mdate, crc, csize, usize, nlen, elen = struct.unpack("<IHHHHHIIIHH", lh)
        if sig != 0x04034B50:
            raise RuntimeError("bad local header")
        data_start = ent["offset"] + 30 + nlen + elen
        comp = self.fetch_range(data_start, ent["csize"])
        if ent["method"] == 0:
            return comp
        if ent["method"] == 8:
            return zlib.decompress(comp, -15)
        raise RuntimeError(f"method {ent['method']}")


def add_seeclick_web(sink, target_rows=19000, reservoir=3200):
    js = RAW / "os-atlas" / "seeclick_web.json"
    if not js.exists():
        print("seeclick json missing", flush=True)
        return
    items = select_seeclick_items(js, reservoir=reservoir)
    selected = {it["img_filename"] for it in items if it.get("img_filename")}
    rz = SplitZipRemote()
    cd, meta = rz.read_cd(RAW / "os-atlas" / "seeclick_cd.bin")
    found = rz.parse_cd(cd, selected)
    todo = [(it, found[it["img_filename"]]) for it in items if it.get("img_filename") in found]
    print(f"seeclick selected={len(items)} found={len(todo)}", flush=True)
    rng = random.Random(99)
    rng.shuffle(todo)
    got_rows = 0
    t0 = time.time()
    done = 0
    with concurrent.futures.ThreadPoolExecutor(12) as ex:
        it = iter(todo)
        pending = {}
        for _ in range(24):
            try:
                item, ent = next(it)
            except StopIteration:
                break
            pending[ex.submit(rz.read_entry, ent)] = item
        while pending:
            done_set, _ = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
            for fut in done_set:
                it_item = pending.pop(fut)
                done += 1
                try:
                    data = fut.result()
                except Exception as e:
                    print("seeclick fetch fail", it_item.get("img_filename"), e, flush=True)
                    data = None
                if data is not None and len(data) <= 8 * 1024 * 1024:
                    sink.add_image("web", "os_atlas_seeclick", it_item["img_filename"], data, it_item.get("elements", []))
                    got_rows = sum(len(g["rows"]) for g in sink.groups[("web", "os_atlas_seeclick")])
                if done % 100 == 0:
                    print(f"seeclick fetched {done} pending={len(pending)} rows={got_rows} imgs={len(sink.groups[('web','os_atlas_seeclick')])} {time.time()-t0:.0f}s", flush=True)
                if got_rows < target_rows:
                    try:
                        ni, ne = next(iter(todo[done:done + 1])) if False else next(it)
                        pending[ex.submit(rz.read_entry, ne)] = ni
                    except StopIteration:
                        pass
            if got_rows >= target_rows:
                for f in pending:
                    f.cancel()
                break


def add_showui_desktop(sink, max_rows=8000):
    d = RAW / "showui_desktop"
    files = sorted(d.glob("*.parquet"))
    if not files:
        print("showui desktop missing", flush=True)
        return
    import pyarrow.parquet as pq
    groups = {}
    for fp in files:
        pf = pq.ParquetFile(fp)
        for batch in pf.iter_batches(batch_size=256, columns=["image_url", "image", "instruction", "bbox", "type"]):
            url_col = batch.column(0)
            img_col = batch.column(1)
            ins_col = batch.column(2)
            bb_col = batch.column(3)
            typ_col = batch.column(4)
            for i in range(batch.num_rows):
                url = url_col[i].as_py()
                ins = ins_col[i].as_py()
                if not isinstance(ins, str) or (re.fullmatch(r"[a-zA-Z0-9_]+_[a-zA-Z0-9_]+", ins) and " " not in ins):
                    continue
                g = groups.get(url)
                if g is None:
                    img_field = img_col[i].as_py()
                    data = img_field.get("bytes") if isinstance(img_field, dict) else img_field
                    if not data:
                        continue
                    g = {"data": data, "elements": []}
                    groups[url] = g
                g["elements"].append({"instruction": ins, "bbox": bb_col[i].as_py(), "data_type": str(typ_col[i].as_py())})
        print(f"showui {fp.name} groups={len(groups)}", flush=True)
    for url, g in groups.items():
        sink.add_image("desktop", "showui_desktop", url, g["data"], g["elements"])
    print(f"showui done images={len(sink.groups[('desktop','showui_desktop')])} rows={sum(len(x['rows']) for x in sink.groups[('desktop','showui_desktop')])}", flush=True)


def add_omniact(sink, max_rows_per_platform=6000):
    zp = DETECTOR / "omniact" / "data.zip"
    if not zp.exists():
        print("omniact missing", flush=True)
        return
    meta = {}
    for split in ("train.json", "val.json"):
        p = DETECTOR / "omniact" / split
        if p.exists():
            meta.update(json.loads(p.read_text()))
    print(f"omniact tasks={len(meta)}", flush=True)
    grouped = defaultdict(lambda: defaultdict(list))
    names = None
    with zipfile.ZipFile(zp) as z:
        names = set(z.namelist())
        skipped = 0
        for key, rec in meta.items():
            img = rec.get("image")
            task = rec.get("task")
            if img not in names or task not in names:
                skipped += 1
                continue
            try:
                txt = z.read(task).decode("utf-8", "replace")
            except Exception:
                skipped += 1
                continue
            m = re.search(r"Task:\s*(.*?)\s*Output Script:\s*(.*)", txt, re.S)
            if not m:
                skipped += 1
                continue
            instruction = clean_instruction(m.group(1))
            script = m.group(2)
            coords = re.findall(r"\(\s*(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)", script)
            if not instruction or len(coords) != 1:
                skipped += 1
                continue
            x, y = float(coords[0][0]), float(coords[0][1])
            if x < 0 or y < 0:
                skipped += 1
                continue
            domain = img.split("/")[2] if len(img.split("/")) > 2 else "desktop"
            platform = "web" if domain.startswith("web") else "desktop"
            grouped[(platform, img)]["elements"].append({"x": x, "y": y, "instruction": instruction, "task": task})
        print(f"omniact grouped images={len(grouped)} skipped={skipped}", flush=True)
        for (platform, img), info in sorted(grouped.items()):
            if sum(len(g["rows"]) for g in sink.groups[(platform, "omniact")]) >= max_rows_per_platform:
                continue
            if img not in names:
                continue
            try:
                data = z.read(img)
                im = Image.open(io.BytesIO(data))
                w, h = im.size
            except Exception:
                continue
            els = []
            for e in info["elements"]:
                if e["x"] > w * 1.05 or e["y"] > h * 1.05:
                    continue
                cx, cy = e["x"] / w, e["y"] / h
                if not (0 <= cx <= 1 and 0 <= cy <= 1):
                    continue
                els.append({"instruction": e["instruction"], "bbox": [cx - 0.01, cy - 0.01, cx + 0.01, cy + 0.01], "data_type": "action_target"})
            sink.add_image(platform, "omniact", img, data, els)
    print(f"omniact done desktop={len(sink.groups[('desktop','omniact')])} web={len(sink.groups[('web','omniact')])}", flush=True)


def add_vm(sink, root):
    imgroot = root / "images"
    if not imgroot.exists():
        print("vm images missing", flush=True)
        return
    syn = {"button": "button", "link": "link", "checkbox": "checkbox", "field": "text field", "slider": "slider", "icon": "icon", "text": "label", "other": "element"}
    ords = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth"]
    for meta_path in sorted(imgroot.glob("*/*.json")):
        try:
            meta = json.loads(meta_path.read_text())
            img_path = meta_path.with_suffix(".png")
            if not img_path.exists():
                continue
            data = img_path.read_bytes()
            im = Image.open(io.BytesIO(data))
            w, h = im.size
        except Exception:
            continue
        boxes = []
        for b in meta.get("boxes", []):
            x, y, bw, bh = b.get("bbox", [0, 0, 0, 0])
            if bw < 8 or bh < 8:
                continue
            if bw * bh > 0.55 * w * h:
                continue
            label = b.get("label", "other")
            if label not in syn:
                continue
            boxes.append((label, x, y, bw, bh))
        rows = []
        by_class = defaultdict(list)
        for label, x, y, bw, bh in boxes:
            by_class[label].append((y + bh / 2, x + bw / 2, x, y, bw, bh))
        for label, lst in by_class.items():
            lst.sort()
            bands = []
            for item in lst:
                if not bands or abs(item[0] - bands[-1][0][0]) > max(24, h * 0.035):
                    bands.append([item])
                else:
                    bands[-1].append(item)
            for band in bands:
                band.sort(key=lambda t: t[1])
                for rank, (cy, cx, x, y, bw, bh) in enumerate(band):
                    vdesc = "top" if cy < h / 3 else ("middle" if cy < 2 * h / 3 else "bottom")
                    hdesc = "left" if cx < w / 3 else ("center" if cx < 2 * w / 3 else "right")
                    ordw = ords[rank] if rank < len(ords) else f"number {rank + 1}"
                    desc = syn[label]
                    phrases = [
                        f"Click the {ordw} {desc} from the left in the {vdesc} {hdesc} row.",
                        f"Select the {desc} at the {vdesc} {hdesc} of the window, {ordw} in its row.",
                        f"Press the {ordw} {desc} in the {vdesc} row near the {hdesc} side.",
                    ]
                    ins = phrases[(rank + len(label)) % len(phrases)]
                    rows.append({"instruction": ins, "bbox": [x / w, y / h, (x + bw) / w, (y + bh) / h], "data_type": label})
        if rows:
            sink.add_image("desktop", "vm_atspi", f"{meta.get('app')}/{meta.get('theme')}", data, rows)
    print(f"vm done images={len(sink.groups[('desktop','vm_atspi')])} rows={sum(len(g['rows']) for g in sink.groups[('desktop','vm_atspi')])}", flush=True)


def finalize(sink, platform, quota):
    groups = []
    for src in sorted(k[1] for k in sink.groups if k[0] == platform):
        groups.extend(sink.groups[(platform, src)])
    rng = random.Random(int.from_bytes(hashlib.sha1(platform.encode()).digest()[:4], "big"))
    rng.shuffle(groups)

    def stable_test(key):
        h = hashlib.sha1(key.encode()).digest()
        return int.from_bytes(h[:4], "big") / 2**32 < TEST_FRACTION

    selected = []
    rows = 0
    for g in groups:
        selected.append(g)
        rows += len(g["rows"])
        if rows >= quota:
            break
    train_rows = []
    test_rows = []
    test_manifest = []
    for g in selected:
        is_test = stable_test(g["key"])
        for j, r in enumerate(g["rows"]):
            row = {
                "id": hashlib.sha1(f"{g['key']}:{j}:{r['instruction']}".encode()).hexdigest()[:16],
                "image": g["image"],
                "platform": platform,
                "source": g["source"],
                "instruction": r["instruction"],
                "prompt": GROUND_PROMPT.format(instruction=r["instruction"]),
                "answer": json.dumps({"x": r["x1000"], "y": r["y1000"]}, ensure_ascii=False),
                "data_type": r.get("data_type", ""),
            }
            if is_test:
                test_rows.append(row)
                bb = r["bbox"]
                x1, y1, x2, y2 = bb
                sw, sh = g["saved_w"], g["saved_h"]
                test_manifest.append({
                    "img_filename": g["image"],
                    "bbox": [x1 * sw, y1 * sh, (x2 - x1) * sw, (y2 - y1) * sh],
                    "instruction": r["instruction"],
                    "data_type": r.get("data_type", ""),
                    "data_source": g["source"],
                    "platform": platform,
                })
            else:
                train_rows.append(row)
    return selected, train_rows, test_rows, test_manifest


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--quick", action="store_true")
    args = ap.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    eval_shas, eval_dh = load_eval_hashes()
    print(f"screenspot eval images hashed={len(eval_dh)}", flush=True)
    ded = Deduper(eval_shas, eval_dh)
    sink = ImageSink(ded)
    t0 = time.time()
    if not args.quick:
        add_os_atlas_existing(sink)
        add_oppy = None
        add_zip_mobile(sink, "uibert_raw.json", "UIBert.zip", "os_atlas_uibert", 11, min_rows=18000)
        add_zip_mobile(sink, "aw_mobile.json", "mobile_images.zip", "os_atlas_aw_mobile", 12, min_rows=6000)
        add_omniact(sink, max_rows_per_platform=6500)
        add_showui_desktop(sink, max_rows=8000)
        add_vm(sink, RAW / "vm_own")
        add_seeclick_web(sink, target_rows=19000, reservoir=3200)
    for platform, quota in (("desktop", TARGET_PER_PLATFORM), ("mobile", TARGET_PER_PLATFORM), ("web", TARGET_PER_PLATFORM)):
        selected, train_rows, test_rows, test_manifest = finalize(sink, platform, quota)
        print(f"{platform}: selected_images={len(selected)} train={len(train_rows)} test={len(test_rows)}", flush=True)
        with open(OUT / f"train_{platform}.jsonl", "w") as f:
            for r in train_rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        with open(OUT / f"test_{platform}.jsonl", "w") as f:
            for r in test_rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        with open(OUT / f"test_samples_{platform}.json", "w") as f:
            json.dump(test_manifest, f)
        del selected
    train_all = []
    test_all = []
    for platform in ("desktop", "mobile", "web"):
        train_all += [json.loads(l) for l in open(OUT / f"train_{platform}.jsonl")]
        test_all += [json.loads(l) for l in open(OUT / f"test_{platform}.jsonl")]
    with open(OUT / "train.jsonl", "w") as f:
        for r in train_all:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    with open(OUT / "test.jsonl", "w") as f:
        for r in test_all:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    all_test_manifest = []
    for platform in ("desktop", "mobile", "web"):
        all_test_manifest += json.loads((OUT / f"test_samples_{platform}.json").read_text())
    (OUT / "test_samples.json").write_text(json.dumps(all_test_manifest))
    stats = {
        "train_total": len(train_all),
        "test_total": len(test_all),
        "total": len(train_all) + len(test_all),
        "train_by_platform": dict(Counter(r["platform"] for r in train_all)),
        "test_by_platform": dict(Counter(r["platform"] for r in test_all)),
        "train_by_source": dict(Counter(r["source"] for r in train_all)),
        "test_by_source": dict(Counter(r["source"] for r in test_all)),
        "labels_by_source": {f"{k[0]}/{k[1]}": v for k, v in sorted(sink.source_rows.items())},
        "images_by_source": {f"{k[0]}/{k[1]}": v for k, v in sorted(sink.source_imgs.items())},
        "dedupe": {
            "checked_images": ded.checked,
            "kept_images": ded.kept,
            "eval_exact_matches_dropped": ded.eval_exact,
            "eval_near_matches_dropped": ded.eval_near,
            "cross_source_duplicates_dropped": ded.cross_dup,
            "eval_hashes": len(eval_dh),
            "near_hamming_threshold": DHASH_LIMIT,
        },
        "seconds": round(time.time() - t0, 1),
    }
    (OUT / "stats.json").write_text(json.dumps(stats, indent=2))
    (OUT / "dedupe.json").write_text(json.dumps({"matches": ded.matches, **stats["dedupe"]}, indent=2))
    print(json.dumps(stats, indent=2))


if __name__ == "__main__":
    main()

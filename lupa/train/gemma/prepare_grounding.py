import argparse
import concurrent.futures
import hashlib
import io
import json
import math
import os
import random
import re
import shutil
import struct
import time
import urllib.request
import zipfile
import zlib
from collections import Counter, defaultdict
from pathlib import Path

from PIL import Image, ImageFile

from grounding_spec import load_runtime_prompt_template, parse_point

ImageFile.LOAD_TRUNCATED_IMAGES = True
Image.MAX_IMAGE_PIXELS = 64_000_000

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
ROOT = LUPA_DATA / "train" / "gemma"
RAW = ROOT / "data" / "raw"
OUT = ROOT / "data" / "grounding"
BENCH = LUPA_DATA / "bench" / "gemma"
EVAL_ROOT = LUPA_DATA / "eval"
DETECTOR = LUPA_DATA / "train" / "detector" / "data"
MAX_SIDE = 1280
TARGET_PER_PLATFORM = 17000
TEST_FRACTION = 0.10
DHASH_LIMIT = 6
IMAGE_PARAMS = {"desktop": (1280, 88), "mobile": (1280, 88), "web": (1280, 88)}
MAX_LABELS = 0
GROUND_PROMPT = None


SEEK_BASE = "https://huggingface.co/datasets/OS-Copilot/OS-Atlas-data/resolve/main/web_domain/seeclick_web_image_"
SEEK_PARTS = ["aa", "ab", "ac", "ad"]
SEEK_SIZES = [32212254720, 32212254720, 32212254720, 30544776307]


def dhash_img(img):
    g = img.resize((9, 8), Image.BILINEAR).convert("L")
    px = g.tobytes()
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


def prepare_image(data, max_side=None, quality=None):
    sh, dh, im = file_hashes(data)
    if im.width < 32 or im.height < 32:
        return None
    max_side = MAX_SIDE if max_side is None else max_side
    quality = 88 if quality is None else quality
    w, h = im.size
    scale = min(1.0, max_side / max(w, h))
    nw, nh = max(1, int(round(w * scale))), max(1, int(round(h * scale)))
    if scale < 1.0:
        im = im.resize((nw, nh), Image.LANCZOS)
    if im.mode != "RGB":
        im = im.convert("RGB")
    buf = io.BytesIO()
    im.save(buf, format="JPEG", quality=quality, optimize=False)
    return sh, dh, buf.getvalue(), nw, nh


def safe_prepare(data):
    try:
        return prepare_image(data)
    except Exception:
        return None


def safe_prepare_platform(args):
    data, max_side, quality = args
    try:
        return prepare_image(data, max_side, quality)
    except Exception:
        return None


def eval_image_roots():
    roots = []
    if EVAL_ROOT.exists():
        for d in sorted(EVAL_ROOT.iterdir()):
            if d.is_dir() and any(k in d.name.lower() for k in ("screenspot", "osworld", "ui-vision", "uivision", "grounding")):
                roots.append(d)
    ss = BENCH / "screenspot-v2"
    if ss.exists():
        roots.append(ss)
    return roots


def load_eval_hashes():
    cache = OUT / "eval_hashes.json"
    paths = []
    for root in eval_image_roots():
        paths.extend(p for p in root.rglob("*") if p.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp") and not p.name.startswith("._"))
    paths = sorted(set(paths))
    cached = {}
    if cache.exists():
        try:
            cached = json.loads(cache.read_text()).get("files", {})
        except Exception:
            cached = {}
    files = {}
    eval_shas = set()
    eval_dh = []
    for p in paths:
        st = p.stat()
        sig = [st.st_size, int(st.st_mtime)]
        key = str(p)
        rec = cached.get(key)
        if rec and rec.get("sig") == sig:
            sh, dh = rec["sha"], rec["dh"]
        else:
            try:
                data = p.read_bytes()
                sh, dh, _ = file_hashes(data)
            except Exception:
                continue
        files[key] = {"sig": sig, "sha": sh, "dh": dh}
        if sh not in eval_shas:
            eval_shas.add(sh)
            eval_dh.append(dh)
    cache.parent.mkdir(parents=True, exist_ok=True)
    cache.write_text(json.dumps({"files": files, "count": len(eval_shas)}))
    print(f"eval images hashed={len(eval_shas)} files={len(files)} roots={[str(r) for r in eval_image_roots()]}", flush=True)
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

    def check_hashes(self, sh, dh, im, source_id):
        self.checked += 1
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

    def check(self, data, source_id):
        try:
            sh, dh, im = file_hashes(data)
        except Exception:
            return None
        return self.check_hashes(sh, dh, im, source_id)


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
        self.reused = 0
        workers = int(os.environ.get("PREP_WORKERS", "0"))
        self.pool = concurrent.futures.ProcessPoolExecutor(max_workers=workers) if workers > 0 else None

    def decode_many(self, datas, platform="desktop"):
        if not datas:
            return []
        max_side, quality = IMAGE_PARAMS.get(platform, (MAX_SIDE, 88))
        args = [(d, max_side, quality) for d in datas]
        if self.pool is None:
            return [safe_prepare_platform(a) for a in args]
        try:
            return list(self.pool.map(safe_prepare_platform, args, chunksize=1))
        except Exception:
            return [safe_prepare_platform(a) for a in args]

    def saved_path(self, platform, sh):
        return self.imgdir / platform / f"{sh[:20]}.jpg"

    def add_rows(self, platform, source, source_id, sh, nw, nh, rows):
        if not rows:
            return False
        key = f"{platform}:{source}:{source_id}"
        self.groups[(platform, source)].append({
            "key": key,
            "platform": platform,
            "source": source,
            "source_id": source_id,
            "image": f"{platform}/{sh[:20]}.jpg",
            "saved_w": nw,
            "saved_h": nh,
            "rows": rows,
        })
        self.source_imgs[(platform, source)] += 1
        self.source_rows[(platform, source)] += len(rows)
        return True

    def build_rows(self, elements):
        rows = []
        seen = set()
        for e in elements:
            ins = clean_instruction(e.get("instruction"))
            if not ins:
                continue
            bb = normalize_bbox(e.get("bbox"))
            if bb is None:
                continue
            key = (ins, tuple(round(v, 4) for v in bb))
            if key in seen:
                continue
            seen.add(key)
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
        if MAX_LABELS and len(rows) > MAX_LABELS:
            rows.sort(key=lambda r: hashlib.sha1(json.dumps(r, sort_keys=True).encode()).digest())
            rows = rows[:MAX_LABELS]
        return rows

    def add_reused(self, platform, source, source_id, elements, sh):
        if not elements:
            return False
        if sh in self.dedupe.seen_sha:
            return False
        p = self.saved_path(platform, sh)
        if not p.exists():
            return False
        if getattr(self, "skip_existing", False):
            return False
        with Image.open(p) as im:
            nw, nh = im.size
        rows = self.build_rows(elements)
        if not rows:
            return False
        self.dedupe.seen_sha.add(sh)
        self.reused += 1
        return self.add_rows(platform, source, source_id, sh, nw, nh, rows)

    def add_many(self, platform, source, entries, chunk=16):
        for start in range(0, len(entries), chunk):
            part = entries[start:start + chunk]
            pending = []
            for entry in part:
                sh = hashlib.sha256(entry[1]).hexdigest()
                if self.saved_path(platform, sh).exists():
                    if self.add_reused(platform, source, entry[0], entry[2], sh):
                        continue
                pending.append(entry)
            if pending:
                pre = self.decode_many([entry[1] for entry in pending], platform)
                for entry, res in zip(pending, pre):
                    if res is not None:
                        self.add_prehashed(platform, source, entry[0], entry[2], res)

    def add_image(self, platform, source, source_id, data, elements):
        if not elements:
            return False
        sh = hashlib.sha256(data).hexdigest()
        if self.saved_path(platform, sh).exists() and self.add_reused(platform, source, source_id, elements, sh):
            return True
        max_side, quality = IMAGE_PARAMS.get(platform, (MAX_SIDE, 88))
        try:
            pre = prepare_image(data, max_side, quality)
        except Exception:
            return False
        if pre is None:
            return False
        return self.add_prehashed(platform, source, source_id, elements, pre)

    def add_prehashed(self, platform, source, source_id, elements, pre):
        if not elements or pre is None:
            return False
        sh0, dh0, jpeg, nw, nh = pre
        existing_prefixes = getattr(self, "existing_prefixes", None)
        if existing_prefixes is not None and sh0[:20] in existing_prefixes:
            return False
        res = self.dedupe.check_hashes(sh0, dh0, jpeg, f"{source}:{source_id}")
        if res is None:
            return False
        sh, dh, _ = res
        path = self.saved_path(platform, sh)
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.exists():
            path.write_bytes(jpeg)
        rows = self.build_rows(elements)
        return self.add_rows(platform, source, source_id, sh, nw, nh, rows)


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
        merged = {}
        for item in items:
            fn = item.get("img_filename", "")
            p = imgdir / fn
            if not p.exists():
                continue
            merged.setdefault(fn, []).extend(item.get("elements", []))
        buf = []
        for i, (fn, elements) in enumerate(sorted(merged.items())):
            buf.append((f"{os_name}/{fn}", (imgdir / fn).read_bytes(), elements))
            if len(buf) >= 16:
                sink.add_many("desktop", "os_atlas", buf)
                buf = []
            if i % 100 == 0:
                print(f"os_atlas existing {os_name} {i}/{len(merged)}", flush=True)
        if buf:
            sink.add_many("desktop", "os_atlas", buf)
        print(f"os_atlas existing {os_name} kept={len(sink.groups[('desktop','os_atlas')])}", flush=True)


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
        buf = []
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
            buf.append((fn, data, item.get("elements", [])))
            if len(buf) >= 16:
                sink.add_many("mobile", source, buf)
                buf = []
                if j % 2000 == 0:
                    print(f"{source} {j}/{len(items)} groups={len(sink.groups[('mobile', source)])}", flush=True)
                if min_rows and sum(len(g["rows"]) for g in sink.groups[("mobile", source)]) >= min_rows:
                    break
        if buf:
            sink.add_many("mobile", source, buf)
    print(f"{source} done images={len(sink.groups[('mobile',source)])} rows={sum(len(g['rows']) for g in sink.groups[('mobile',source)])}", flush=True)


def iter_json_array(path, chunk=1 * 1024 * 1024):
    import codecs
    dec = json.JSONDecoder()
    decoder = codecs.getincrementaldecoder("utf-8")()
    buf = ""
    pos = 0
    started = False
    eof = False
    with open(path, "rb") as f:
        while True:
            raw = f.read(chunk)
            if raw:
                buf += decoder.decode(raw, final=False)
            else:
                buf += decoder.decode(b"", final=True)
                eof = True
            while True:
                n = len(buf)
                while pos < n and buf[pos] in " \t\r\n":
                    pos += 1
                if pos >= n:
                    break
                if not started:
                    if buf[pos] == "[":
                        started = True
                        pos += 1
                        continue
                    break
                ch = buf[pos]
                if ch == ",":
                    pos += 1
                    continue
                if ch == "]":
                    return
                try:
                    obj, end = dec.raw_decode(buf, pos)
                except json.JSONDecodeError:
                    if eof:
                        return
                    buf = buf[pos:]
                    pos = 0
                    break
                pos = end
                yield obj
            if eof:
                return
            if pos > chunk:
                buf = buf[pos:]
                pos = 0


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
        rec = {"img_filename": item.get("img_filename"), "elements": valid[:30]}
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


def remote_size(url):
    req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "lupa-train"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return int(r.headers.get("Content-Length", "0"))


class SplitZipRemote:
    def __init__(self, urls=None, sizes=None):
        self.urls = [SEEK_BASE + p for p in SEEK_PARTS] if urls is None else list(urls)
        if sizes is None:
            sizes = SEEK_SIZES if urls is None else [remote_size(u) for u in self.urls]
        else:
            sizes = list(sizes)
        self.offs = []
        acc = 0
        for sz in sizes:
            self.offs.append(acc)
            acc += sz
        self.sizes = sizes
        self.total = acc

    def part_for(self, pos):
        for i in range(len(self.offs) - 1, -1, -1):
            if pos >= self.offs[i]:
                return i
        return 0

    def fetch_range(self, off, length, attempts=8):
        out = bytearray()
        end = off + length
        pos = off
        while pos < end:
            pi = self.part_for(pos)
            pe = min(end, self.offs[pi] + self.sizes[pi])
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
                    time.sleep(2 + attempt * 2)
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
        meta_path = cache.with_name(cache.stem + "_meta.json")
        if cache.exists() and meta_path.exists():
            meta = json.loads(meta_path.read_text())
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
        meta_path.write_text(json.dumps(meta))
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
    todo.sort(key=lambda pair: -len(pair[0].get("elements", [])))
    print(f"seeclick selected={len(items)} found={len(todo)}", flush=True)
    got_rows = 0
    t0 = time.time()
    done = 0
    total = len(todo)
    idx = 0
    pending = {}
    batch = []
    def fetch_only(ent):
        data = rz.read_entry(ent)
        if len(data) > 8 * 1024 * 1024:
            raise ValueError("image too large")
        return data
    def flush_batch():
        nonlocal got_rows
        if not batch:
            return
        pres = sink.decode_many([d for _, d in batch], "web")
        for (item, _), pre in zip(batch, pres):
            if pre is not None:
                sink.add_prehashed("web", "os_atlas_seeclick", item["img_filename"], item.get("elements", []), pre)
        batch.clear()
        got_rows = sum(len(g["rows"]) for g in sink.groups[("web", "os_atlas_seeclick")])
    with concurrent.futures.ThreadPoolExecutor(12) as ex:
        def fill():
            nonlocal idx
            while len(pending) < 24 and idx < total:
                ni, ne = todo[idx]
                idx += 1
                pending[ex.submit(fetch_only, ne)] = ni
        fill()
        while pending:
            done_set, _ = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
            for fut in done_set:
                it_item = pending.pop(fut)
                done += 1
                try:
                    data = fut.result()
                    sh = hashlib.sha256(data).hexdigest()
                    if sink.saved_path("web", sh).exists():
                        if not getattr(sink, "skip_existing", False):
                            sink.add_reused("web", "os_atlas_seeclick", it_item["img_filename"], it_item.get("elements", []), sh)
                            got_rows = sum(len(g["rows"]) for g in sink.groups[("web", "os_atlas_seeclick")])
                    else:
                        batch.append((it_item, data))
                except Exception as e:
                    print("seeclick fetch fail", it_item.get("img_filename"), e, flush=True)
                if done % 100 == 0:
                    print(f"seeclick fetched {done} pending={len(pending)} rows={got_rows} imgs={len(sink.groups[('web','os_atlas_seeclick')])} {time.time()-t0:.0f}s", flush=True)
                if len(batch) >= 16:
                    flush_batch()
            if got_rows >= target_rows:
                for f in pending:
                    f.cancel()
                break
            fill()
        flush_batch()


def add_showui_desktop(sink, max_rows=8000):
    d = RAW / "showui_desktop"
    files = sorted(d.glob("*.parquet"))
    if not files:
        print("showui desktop missing", flush=True)
        return
    import pyarrow.parquet as pq
    import gc
    total_groups = 0
    for fp in files:
        groups = {}
        pf = pq.ParquetFile(fp)
        for batch in pf.iter_batches(batch_size=64, columns=["image_url", "image", "instruction", "bbox", "type"]):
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
        entries = [(url, g["data"], g["elements"]) for url, g in groups.items()]
        for start in range(0, len(entries), 8):
            sink.add_many("desktop", "showui_desktop", entries[start:start + 8], chunk=8)
        total_groups += len(groups)
        print(f"showui {fp.name} groups={total_groups}", flush=True)
        groups.clear()
        entries.clear()
        gc.collect()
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


def add_os_atlas_local_desktop(sink):
    base = RAW / "os-atlas"
    local_names = {}
    for os_name, source in (("linux", "os_atlas_linux"), ("macos", "os_atlas_macos")):
        js = base / f"{os_name}_splited.json"
        imgdir = DETECTOR / "os-atlas" / "images" / os_name
        local_names[os_name] = set()
        if not js.exists() or not imgdir.exists():
            continue
        local_names[os_name] = {p.name for p in imgdir.iterdir() if p.is_file()}
        items = json.loads(js.read_text())
        merged = {}
        for item in items:
            fn = item.get("img_filename", "")
            if fn in local_names[os_name]:
                merged.setdefault(fn, []).extend(item.get("elements", []))
        buf = []
        for i, (fn, elements) in enumerate(sorted(merged.items())):
            buf.append((fn, (imgdir / fn).read_bytes(), elements))
            if len(buf) >= 16:
                sink.add_many("desktop", source, buf)
                buf = []
            if i % 100 == 0:
                print(f"os_atlas local {os_name} {i}/{len(merged)}", flush=True)
        if buf:
            sink.add_many("desktop", source, buf)
        print(f"os_atlas local {os_name} kept={len(sink.groups[('desktop', source)])} rows={sum(len(g['rows']) for g in sink.groups[('desktop', source)])}", flush=True)
    return local_names


def _os_atlas_items(json_path, exclude=None):
    items = json.loads(json_path.read_text())
    merged = {}
    for item in items:
        fn = item.get("img_filename", "")
        if not fn or (exclude and fn in exclude):
            continue
        els = []
        for e in item.get("elements", []):
            ins = clean_instruction(e.get("instruction"))
            bb = normalize_bbox(e.get("bbox"))
            if ins and bb:
                els.append({"instruction": ins, "bbox": bb, "data_type": e.get("data_type", "")})
        if els:
            merged.setdefault(fn, []).extend(els)
    return list(merged.items())


def _run_remote_zip_batches(sink, platform, source, remote, todo, cd_cache, target_total=0, workers=8):
    if not todo:
        return
    if target_total and len(sink.groups[(platform, source)]) >= target_total:
        return
    cd, meta = remote.read_cd(cd_cache)
    wanted = [fn for fn, els, _ in todo]
    found = remote.parse_cd(cd, wanted)
    work = [(fn, els, found[fn]) for fn, els, _ in todo if fn in found]
    print(f"{source} remote todo={len(todo)} found={len(work)} target={target_total}", flush=True)
    def fetch(ent):
        data = remote.read_entry(ent)
        if len(data) > 10 * 1024 * 1024:
            raise ValueError("image too large")
        return data
    batch = []
    t0 = time.time()
    with concurrent.futures.ThreadPoolExecutor(workers) as ex:
        it = iter(work)
        pending = {}
        def fill():
            while len(pending) < workers * 2:
                try:
                    fn, els, ent = next(it)
                except StopIteration:
                    return
                pending[ex.submit(fetch, ent)] = (fn, els)
        fill()
        def flush():
            if not batch:
                return
            entries = [(item[0], data, item[1]) for item, data in batch]
            sink.add_many(platform, source, entries, chunk=len(entries))
            batch.clear()
        while pending:
            done_set, _ = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
            for fut in done_set:
                item = pending.pop(fut)
                try:
                    data = fut.result()
                    batch.append((item, data))
                except Exception as e:
                    print(f"{source} fetch fail {item[0]}: {e}", flush=True)
                if len(batch) >= 16:
                    flush()
                if target_total and len(sink.groups[(platform, source)]) >= target_total:
                    for f in pending:
                        f.cancel()
                    pending.clear()
                    break
                fill()
            if target_total and len(sink.groups[(platform, source)]) >= target_total:
                break
        flush()
    print(f"{source} remote done groups={len(sink.groups[(platform, source)])} rows={sum(len(g['rows']) for g in sink.groups[(platform, source)])} {time.time()-t0:.0f}s", flush=True)


def add_os_atlas_remote_desktop(sink, local_names, targets):
    base = RAW / "os-atlas"
    hf = "https://huggingface.co/datasets/OS-Copilot/OS-Atlas-data/resolve/main/desktop_domain/"
    for os_name in ("linux", "macos"):
        source = f"os_atlas_{os_name}"
        js = base / f"{os_name}_splited.json"
        target = int(targets.get(os_name, 0))
        if target <= 0 or not js.exists():
            continue
        items = _os_atlas_items(js, exclude=local_names.get(os_name, set()))
        rng = random.Random(17 + len(os_name))
        rng.shuffle(items)
        todo = [(fn, els, None) for fn, els in items]
        remote = SplitZipRemote(urls=[hf + f"{os_name}_images.zip"])
        _run_remote_zip_batches(sink, "desktop", source, remote, todo, base / f"{os_name}_cd.bin", target_total=target)


def add_os_atlas_windows(sink, target_images=3500, candidates=7000):
    js = RAW / "os-atlas" / "windows_splited.json"
    if not js.exists():
        print("windows json missing", flush=True)
        return
    rng = random.Random(23)
    kept = []
    seen = set()
    total = 0
    for item in iter_json_array(js):
        fn = item.get("img_filename", "")
        if not fn:
            continue
        total += 1
        rec = (fn, item.get("elements", []))
        if len(kept) < candidates:
            kept.append(rec)
            seen.add(fn)
        else:
            j = rng.randrange(total)
            if j < candidates:
                old = kept[j]
                seen.discard(old[0])
                kept[j] = rec
                seen.add(fn)
    print(f"windows json scanned={total} reservoir={len(kept)}", flush=True)
    todo = []
    for fn, els in kept:
        norm = []
        for e in els:
            ins = clean_instruction(e.get("instruction"))
            bb = normalize_bbox(e.get("bbox"))
            if ins and bb:
                norm.append({"instruction": ins, "bbox": bb, "data_type": e.get("data_type", "")})
        if norm:
            todo.append((fn, norm, None))
    rng.shuffle(todo)
    hf = "https://huggingface.co/datasets/OS-Copilot/OS-Atlas-data/resolve/main/desktop_domain/windows_image_"
    remote = SplitZipRemote(urls=[hf + p for p in ("aa", "ab", "ac", "ad")])
    _run_remote_zip_batches(sink, "desktop", "os_atlas_windows", remote, todo, RAW / "os-atlas" / "windows_cd.bin", target_total=target_images)


def add_aria_ui_desktop(sink):
    d = RAW / "aria_ui"
    js = d / "aria_ui_desktop_fix_with_instructions.json"
    zp = d / "screenshots_fix.zip"
    if not js.exists() or not zp.exists():
        print("aria_ui missing", flush=True)
        return
    with zipfile.ZipFile(zp) as z:
        names = {os.path.basename(n): n for n in z.namelist() if not n.endswith("/")}
        buf = []
        processed = 0
        for item in iter_json_array(js):
            fn = item.get("img_file", "")
            member = names.get(os.path.basename(fn))
            if member is None:
                continue
            try:
                data = z.read(member)
                im = Image.open(io.BytesIO(data))
                w, h = im.size
            except Exception:
                continue
            els = []
            for e in item.get("elements", []):
                pos = e.get("position (top-left x&y)")
                sz = e.get("size (w&h)")
                if not pos or not sz:
                    continue
                try:
                    x, y = float(pos[0]), float(pos[1])
                    bw, bh = float(sz[0]), float(sz[1])
                except Exception:
                    continue
                if bw <= 0 or bh <= 0:
                    continue
                ins = None
                for cand in e.get("instructions") or []:
                    ci = clean_instruction(cand)
                    if ci:
                        ins = ci
                        break
                if ins is None:
                    ins = clean_instruction(e.get("element_caption")) or clean_instruction(e.get("name"))
                if not ins:
                    continue
                bb = normalize_bbox([x / w, y / h, (x + bw) / w, (y + bh) / h])
                if bb is None:
                    continue
                els.append({"instruction": ins, "bbox": bb, "data_type": str(e.get("tag", ""))})
            if els:
                buf.append((fn, data, els))
            processed += 1
            if len(buf) >= 16:
                sink.add_many("desktop", "aria_ui_desktop", buf)
                buf = []
            if processed % 500 == 0:
                print(f"aria_ui {processed} kept={len(sink.groups[('desktop', 'aria_ui_desktop')])}", flush=True)
        if buf:
            sink.add_many("desktop", "aria_ui_desktop", buf)
    print(f"aria_ui done processed={processed} groups={len(sink.groups[('desktop', 'aria_ui_desktop')])} rows={sum(len(g['rows']) for g in sink.groups[('desktop', 'aria_ui_desktop')])}", flush=True)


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
                "prompt": GROUND_PROMPT.replace("{instruction}", r["instruction"]),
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


def topup_web(extra):
    stats = json.loads((OUT / "stats.json").read_text())
    eval_shas, eval_dh = load_eval_hashes()
    ded = Deduper(eval_shas, eval_dh)
    sink = ImageSink(ded)
    sink.skip_existing = True
    sink.existing_prefixes = set()
    for sub in sink.imgdir.iterdir() if sink.imgdir.exists() else []:
        if sub.is_dir():
            for p in sub.glob("*.jpg"):
                sink.existing_prefixes.add(p.stem)
    t0 = time.time()
    add_seeclick_web(sink, target_rows=extra, reservoir=2200)
    selected, train_rows, test_rows, test_manifest = finalize(sink, "web", extra)
    print(f"topup web: new_images={len(selected)} train={len(train_rows)} test={len(test_rows)}", flush=True)
    with open(OUT / "train_web.jsonl", "a") as f:
        for r in train_rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    with open(OUT / "test_web.jsonl", "a") as f:
        for r in test_rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    old_manifest = json.loads((OUT / "test_samples_web.json").read_text())
    old_manifest.extend(test_manifest)
    (OUT / "test_samples_web.json").write_text(json.dumps(old_manifest))
    all_train = []
    all_test = []
    for platform in ("desktop", "mobile", "web"):
        all_train += [json.loads(l) for l in open(OUT / f"train_{platform}.jsonl")]
        all_test += [json.loads(l) for l in open(OUT / f"test_{platform}.jsonl")]
    with open(OUT / "train.jsonl", "w") as f:
        for r in all_train:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    with open(OUT / "test.jsonl", "w") as f:
        for r in all_test:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    manifests = []
    for platform in ("desktop", "mobile", "web"):
        manifests += json.loads((OUT / f"test_samples_{platform}.json").read_text())
    (OUT / "test_samples.json").write_text(json.dumps(manifests))
    stats["train_total"] = len(all_train)
    stats["test_total"] = len(all_test)
    stats["total"] = len(all_train) + len(all_test)
    stats["train_by_platform"] = dict(Counter(r["platform"] for r in all_train))
    stats["test_by_platform"] = dict(Counter(r["platform"] for r in all_test))
    stats["train_by_source"] = dict(Counter(r["source"] for r in all_train))
    stats["test_by_source"] = dict(Counter(r["source"] for r in all_test))
    for k, v in sink.source_rows.items():
        key = f"{k[0]}/{k[1]}"
        stats["labels_by_source"][key] = stats["labels_by_source"].get(key, 0) + v
    for k, v in sink.source_imgs.items():
        key = f"{k[0]}/{k[1]}"
        stats["images_by_source"][key] = stats["images_by_source"].get(key, 0) + v
    d = stats["dedupe"]
    d["checked_images"] += ded.checked
    d["kept_images"] += ded.kept
    d["eval_exact_matches_dropped"] += ded.eval_exact
    d["eval_near_matches_dropped"] += ded.eval_near
    d["cross_source_duplicates_dropped"] += ded.cross_dup
    stats["seconds"] = round(stats.get("seconds", 0) + (time.time() - t0), 1)
    (OUT / "stats.json").write_text(json.dumps(stats, indent=2))
    (OUT / "dedupe.json").write_text(json.dumps({"matches": ded.matches, **stats["dedupe"]}, indent=2))
    print(json.dumps(stats, indent=2), flush=True)


def reformat_json(src, dst):
    template = load_runtime_prompt_template()
    src = Path(src)
    dst = Path(dst)
    if src.resolve() == dst.resolve():
        raise SystemExit("src and dst must differ")
    dst.mkdir(parents=True, exist_ok=True)
    sha = {}
    for p in sorted(src.glob("*.jsonl")):
        out_rows = []
        for line in p.open():
            if not line.strip():
                continue
            row = json.loads(line)
            m = re.fullmatch(r"\[(\d+),(\d+)\]", row["answer"])
            if not m:
                raise RuntimeError(f"{p.name}: unexpected answer {row['answer']!r}")
            x, y = int(m.group(1)), int(m.group(2))
            if not (0 <= x <= 1000 and 0 <= y <= 1000):
                raise RuntimeError(f"{p.name}: coordinate out of range {row['answer']!r}")
            row["prompt"] = template.replace("{instruction}", row["instruction"])
            answer = json.dumps({"x": x, "y": y}, ensure_ascii=False)
            if parse_point(answer) != (x, y):
                raise RuntimeError(f"{p.name}: answer rejected by runtime parser {answer!r}")
            row["answer"] = answer
            out_rows.append(row)
        out_path = dst / p.name
        with open(out_path, "w") as f:
            for r in out_rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        sha[p.name] = hashlib.sha256(out_path.read_bytes()).hexdigest()
        print(f"{p.name}: rows={len(out_rows)} sha256={sha[p.name]}", flush=True)
    held = src / "heldout_desktop.json"
    if held.is_file():
        rows = json.loads(held.read_text())
        for r in rows:
            r["prompt"] = template.replace("{instruction}", r["instruction"])
        (dst / held.name).write_text(json.dumps(rows, indent=2))
        sha[held.name] = hashlib.sha256((dst / held.name).read_bytes()).hexdigest()
    for name in ("test_samples.json", "test_samples_desktop.json", "test_samples_mobile.json", "test_samples_web.json", "dedupe.json", "eval_hashes.json"):
        p = src / name
        if p.is_file():
            shutil.copy2(p, dst / name)
    stats = json.loads((src / "stats.json").read_text())
    stats["answer_format"] = "json"
    stats["converted_from"] = str(src)
    stats["sha256"] = sha
    (dst / "stats.json").write_text(json.dumps(stats, indent=2))
    images_src = src / "images"
    images_dst = dst / "images"
    if images_src.is_dir() and not images_dst.exists():
        shutil.copytree(images_src, images_dst, copy_function=os.link)
    print(json.dumps(sha, indent=2), flush=True)


def _allocate_rows(counts, total):
    keys = list(counts)
    if not keys or total <= 0:
        return {}
    weight_sum = sum(counts.values())
    raw = {k: counts[k] * total / weight_sum for k in keys}
    out = {k: int(math.floor(v)) for k, v in raw.items()}
    remaining = total - sum(out.values())
    for k in sorted(keys, key=lambda k: (-(raw[k] - out[k]), k))[:remaining]:
        out[k] += 1
    if total >= len(keys):
        for k in keys:
            if out[k] == 0 and counts[k] > 0:
                donor = max(keys, key=lambda j: (out[j], raw[j] - out[j]))
                if out[donor] > 1:
                    out[donor] -= 1
                    out[k] += 1
    return out


def make_dev(src, dst, total_rows=1000, max_images=200, seed=20261218):
    import sys
    import curate_round3 as c3
    src = Path(src)
    dst = Path(dst)
    if src.resolve() == dst.resolve():
        raise SystemExit("src and dst must differ")
    rows = [json.loads(line) for line in open(src / "train.jsonl") if line.strip()]
    boxes = json.loads((src / "boxes.json").read_text())
    dims = {}
    candidates = []
    for row in rows:
        entry = boxes.get(row["id"])
        if not entry:
            continue
        bb = entry[0]
        image = src / "images" / row["image"]
        if row["image"] not in dims:
            with Image.open(image) as im:
                dims[row["image"]] = im.size
        w, h = dims[row["image"]]
        point = parse_point(row["answer"])
        if point is None:
            raise RuntimeError(f"invalid answer for {row['id']}: {row['answer']!r}")
        px, py = point[0] / 1000.0, point[1] / 1000.0
        if not (bb[0] - 1e-4 <= px <= bb[2] + 1e-4 and bb[1] - 1e-4 <= py <= bb[3] + 1e-4):
            continue
        area = (bb[2] - bb[0]) * (bb[3] - bb[1])
        kind = c3.kind(dict(row, data_type=row.get("data_type") or ""), bb, w, h)
        typ = "icon" if kind in ("icon", "icon_proxy") else ("text" if kind == "text" else "other")
        size = "<0.25%" if area < 0.0025 else "0.25-1%" if area < 0.01 else "1-3%" if area < 0.03 else ">=3%"
        long_side = max(w, h)
        res = "<=1280" if long_side <= 1280 else "<=1600" if long_side <= 1600 else ">1600"
        candidates.append({
            "row": row, "bb": bb, "w": w, "h": h, "type": typ, "size": size, "res": res,
        })
    avail = {p: sum(1 for c in candidates if c["row"]["platform"] == p) for p in ("desktop", "mobile", "web")}
    if sum(avail.values()) < total_rows:
        raise RuntimeError(f"only {sum(avail.values())} candidate rows with boxes")
    platform_weights = {"desktop": 0.60, "mobile": 0.20, "web": 0.20}
    platform_rows = {p: min(avail[p], int(round(total_rows * platform_weights[p]))) for p in platform_weights}
    short = total_rows - sum(platform_rows.values())
    while short > 0:
        progressed = False
        for p in ("desktop", "mobile", "web"):
            if short <= 0:
                break
            if platform_rows[p] < avail[p]:
                platform_rows[p] += 1
                short -= 1
                progressed = True
        if not progressed:
            raise RuntimeError("not enough rows to satisfy dev split")

    def tie(value):
        return hashlib.sha1(f"{seed}:{value}".encode()).hexdigest()

    def images_for_platform(platform, quota):
        sub = [c for c in candidates if c["row"]["platform"] == platform]
        by_stratum = defaultdict(list)
        for c in sub:
            by_stratum[(c["type"], c["size"], c["res"])].append(c)
        targets = _allocate_rows({k: len(v) for k, v in by_stratum.items()}, quota)
        deficits = dict(targets)
        by_image = defaultdict(list)
        for c in sub:
            by_image[c["row"]["image"]].append(c)
        image_strata = {im: Counter((c["type"], c["size"], c["res"]) for c in rs) for im, rs in by_image.items()}
        used = set()
        while any(v > 0 for v in deficits.values()):
            best = None
            best_key = None
            for im, counts in image_strata.items():
                if im in used:
                    continue
                gain = sum(min(counts.get(s, 0), need) for s, need in deficits.items() if need > 0)
                if gain <= 0:
                    continue
                key = (-gain, -sum(counts.values()), tie(im))
                if best_key is None or key < best_key:
                    best_key = key
                    best = im
            if best is None:
                raise RuntimeError(f"cannot fill {platform} dev strata: {deficits}")
            used.add(best)
            for s, n in image_strata[best].items():
                if deficits.get(s, 0) > 0:
                    deficits[s] = max(0, deficits[s] - n)
        chosen = []
        for s, q in targets.items():
            if q <= 0:
                continue
            pool = sorted((c for c in by_stratum[s] if c["row"]["image"] in used), key=lambda c: tie(c["row"]["id"]))
            if len(pool) < q:
                raise RuntimeError(f"stratum {s} short: {len(pool)} < {q}")
            chosen.extend(pool[:q])
        return used, chosen, targets

    dev_images = set()
    dev_entries = []
    strata = {}
    for platform in ("desktop", "mobile", "web"):
        if platform_rows[platform] == 0:
            continue
        used, chosen, targets = images_for_platform(platform, platform_rows[platform])
        dev_images |= used
        dev_entries.extend(chosen)
        strata[platform] = {str(k): v for k, v in targets.items()}
        print(f"dev {platform}: rows={len(chosen)} images={len(used)}", flush=True)
    if len(dev_entries) != total_rows:
        raise RuntimeError(f"dev rows {len(dev_entries)} != {total_rows}")
    if len(dev_images) > max_images:
        raise RuntimeError(f"dev images {len(dev_images)} > {max_images}")
    dev_entries.sort(key=lambda c: (c["row"]["platform"], tie(c["row"]["id"])))

    if dst.exists():
        for name in ("dev.json", "train.jsonl", "stats.json"):
            p = dst / name
            if p.exists():
                p.unlink()
    dst.mkdir(parents=True, exist_ok=True)
    dev_out = []
    for c in dev_entries:
        row = dict(c["row"])
        x1, y1, x2, y2 = c["bb"]
        w, h = c["w"], c["h"]
        row["width"] = w
        row["height"] = h
        row["bbox"] = [x1 * w, y1 * h, (x2 - x1) * w, (y2 - y1) * h]
        dev_out.append(row)
    (dst / "dev.json").write_text(json.dumps(dev_out, indent=2))
    train_rows = [r for r in rows if r["image"] not in dev_images]
    with open(dst / "train.jsonl", "w") as f:
        for r in train_rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    dev_images_dir = dst / "images"
    dev_images_dir.mkdir(parents=True, exist_ok=True)
    for rel in sorted(dev_images):
        src_img = src / "images" / rel
        dst_img = dev_images_dir / rel
        dst_img.parent.mkdir(parents=True, exist_ok=True)
        if dst_img.exists() or dst_img.is_symlink():
            dst_img.unlink()
        os.link(src_img, dst_img)

    fp = {}
    for line in open(src / "hashes.jsonl"):
        path, *values = json.loads(line)
        if path.startswith("train/gemma/data/grounding_round2_json/images/"):
            fp[path.split("/images/", 1)[1]] = tuple(values)
        elif path.startswith(("eval/", "bench/")):
            fp[path] = tuple(values)
    for row in rows:
        if row["image"] not in fp:
            fp[row["image"]] = c3.fingerprint(src / "images" / row["image"])

    suites = ("screenspot-v2", "screenspot-pro", "osworld-g", "ui-vision")
    refs = {}
    for suite in suites:
        base = EVAL_ROOT / suite
        manifest = [json.loads(line) for line in open(base / "manifest.jsonl") if line.strip()]
        mapped = {f"eval/{suite}/{r['image']}" for r in manifest}
        ref_rows = [{"image": f"eval/{suite}/{r['image']}", "instruction": r.get("instruction", "")} for r in manifest]
        ref_rows += [{"image": p, "instruction": ""} for p in sorted(p for p in fp if p.startswith(f"eval/{suite}/") and p not in mapped)]
        refs[suite] = ref_rows
    refs["screenspot_bench"] = [{"image": p, "instruction": ""} for p in sorted(fp) if p.startswith("bench/gemma/screenspot-v2/")]
    desktop60 = json.loads((ROOT / "data" / "grounding_round2_json" / "heldout_desktop.json").read_text())
    ab120 = json.loads((EVAL_ROOT / "ab40_heldout120.json").read_text())
    refs["desktop60"] = [{"image": r["image"], "instruction": r["instruction"]} for r in desktop60]
    refs["ab120"] = [{"image": r["image"], "instruction": r["instruction"]} for r in ab120]
    check_rows = lambda items: [{"image": r["image"], "instruction": r["instruction"]} for r in items]

    def near_report(source_rows, ref_sets, label):
        report = {}
        for name, ref_rows in ref_sets.items():
            banned, _near, result = c3.overlap(check_rows(source_rows), {name: ref_rows}, fp)
            stats = result[name]
            report[name] = {
                "images": stats["images"], "exact_images": stats["exact_images"],
                "dh_pairs": stats["dh_pairs"], "ph_pairs": stats["ph_pairs"],
                "union_pairs": stats["union_pairs"], "matched_images": stats["matched_images"],
                "shared_texts": stats["shared_texts"], "shared_train_rows": stats["shared_train_rows"],
                "shared_ref_rows": stats["shared_ref_rows"],
            }
            if stats["exact_images"] or stats["union_pairs"] or stats["matched_images"]:
                raise RuntimeError(f"{label} near-dup against {name}: {report[name]}")
            if name in suites or name in ("desktop60", "ab120"):
                if stats["shared_texts"] or stats["shared_train_rows"]:
                    raise RuntimeError(f"{label} instruction overlap with {name}: {report[name]}")
        return report

    dev_ref_check = near_report(dev_out, refs, "dev")
    train_vs_test = near_report(train_rows, {k: refs[k] for k in (*suites, "screenspot_bench", "desktop60", "ab120")}, "train")
    dev_vs_train = near_report(dev_out, {"train_split": check_rows(train_rows)}, "dev-vs-train")

    stats = {
        "src": str(src), "dst": str(dst), "seed": seed, "total_rows": total_rows, "max_images": max_images,
        "candidate_rows": len(candidates), "dev_rows": len(dev_out), "dev_images": len(dev_images),
        "train_rows": len(train_rows), "train_images": len({r["image"] for r in train_rows}),
        "dropped_rows_on_dev_images": len([r for r in rows if r["image"] in dev_images]) - len(dev_out),
        "platform": dict(Counter(r["platform"] for r in dev_out)),
        "source": dict(Counter(r["source"] for r in dev_out)),
        "type": dict(Counter(c["type"] for c in dev_entries)),
        "size": dict(Counter(c["size"] for c in dev_entries)),
        "resolution": dict(Counter(c["res"] for c in dev_entries)),
        "strata_targets": strata,
        "near_dups": {"dev_vs_test": dev_ref_check, "train_vs_test": train_vs_test, "dev_vs_train": dev_vs_train},
        "sha256": {
            "dev.json": hashlib.sha256((dst / "dev.json").read_bytes()).hexdigest(),
            "train.jsonl": hashlib.sha256((dst / "train.jsonl").read_bytes()).hexdigest(),
        },
    }
    (dst / "stats.json").write_text(json.dumps(stats, indent=2))
    print(json.dumps({k: v for k, v in stats.items() if k != "near_dups"}, indent=2), flush=True)
    print("dev near-dup checks ok", flush=True)


def main():
    global OUT, MAX_LABELS, GROUND_PROMPT, IMAGE_PARAMS
    ap = argparse.ArgumentParser()
    ap.add_argument("--quick", action="store_true")
    ap.add_argument("--topup-web", type=int, default=0)
    ap.add_argument("--out", default=None)
    ap.add_argument("--round2", action="store_true")
    ap.add_argument("--max-labels", type=int, default=0)
    ap.add_argument("--reformat-json", default="")
    ap.add_argument("--make-dev", default="")
    ap.add_argument("--dev-rows", type=int, default=1000)
    ap.add_argument("--dev-images", type=int, default=200)
    ap.add_argument("--dev-seed", type=int, default=20261218)
    ap.add_argument("--desktop-quota", type=int, default=0)
    ap.add_argument("--mobile-quota", type=int, default=0)
    ap.add_argument("--web-quota", type=int, default=0)
    ap.add_argument("--linux-remote", type=int, default=1500)
    ap.add_argument("--macos-remote", type=int, default=1000)
    ap.add_argument("--windows-images", type=int, default=3500)
    args = ap.parse_args()
    if args.reformat_json:
        if not args.out:
            ap.error("--reformat-json requires --out")
        reformat_json(args.reformat_json, args.out)
        return
    if args.make_dev:
        if not args.out:
            ap.error("--make-dev requires --out")
        make_dev(args.make_dev, args.out, args.dev_rows, args.dev_images, args.dev_seed)
        return
    if args.out:
        OUT = Path(args.out)
    GROUND_PROMPT = load_runtime_prompt_template()
    if args.round2:
        if args.out is None:
            OUT = ROOT / "data" / "grounding_round2_json"
        MAX_LABELS = args.max_labels or 10
        IMAGE_PARAMS = {"desktop": (1600, 92), "mobile": (1280, 88), "web": (1280, 88)}
    elif args.max_labels:
        MAX_LABELS = args.max_labels
    OUT.mkdir(parents=True, exist_ok=True)
    if args.topup_web:
        topup_web(args.topup_web)
        return
    eval_shas, eval_dh = load_eval_hashes()
    ded = Deduper(eval_shas, eval_dh)
    sink = ImageSink(ded)
    t0 = time.time()
    if not args.quick:
        if args.round2:
            local_names = add_os_atlas_local_desktop(sink)
            add_os_atlas_remote_desktop(sink, local_names, {"linux": args.linux_remote, "macos": args.macos_remote})
            add_os_atlas_windows(sink, target_images=args.windows_images, candidates=max(args.windows_images * 2, 7000))
            add_aria_ui_desktop(sink)
        else:
            add_os_atlas_existing(sink)
        add_zip_mobile(sink, "uibert_raw.json", "UIBert.zip", "os_atlas_uibert", 11, min_rows=9000)
        add_zip_mobile(sink, "aw_mobile.json", "mobile_images.zip", "os_atlas_aw_mobile", 12, min_rows=8000)
        add_omniact(sink, max_rows_per_platform=6500)
        add_showui_desktop(sink, max_rows=8000)
        add_vm(sink, RAW / "vm_own")
        add_seeclick_web(sink, target_rows=17000, reservoir=2400)
    quotas = {"desktop": TARGET_PER_PLATFORM, "mobile": TARGET_PER_PLATFORM, "web": TARGET_PER_PLATFORM}
    if args.round2:
        quotas = {"desktop": args.desktop_quota or 65000, "mobile": args.mobile_quota or 16000, "web": args.web_quota or 14000}
    for platform, quota in quotas.items():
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
    all_rows = train_all + test_all
    final_platform = {}
    for p in ("desktop", "mobile", "web"):
        sub = [r for r in all_rows if r["platform"] == p]
        final_platform[p] = {
            "rows": len(sub),
            "unique_images": len({r["image"] for r in sub}),
            "row_share": round(len(sub) / max(1, len(all_rows)), 4),
        }
    final_by_source = {}
    for src in sorted({r["source"] for r in all_rows}):
        sub = [r for r in all_rows if r["source"] == src]
        final_by_source[src] = {
            "rows": len(sub),
            "unique_images": len({r["image"] for r in sub}),
        }
    stats = {
        "round2": bool(args.round2),
        "answer_format": "json",
        "max_labels": MAX_LABELS,
        "image_params": {k: list(v) for k, v in IMAGE_PARAMS.items()},
        "train_total": len(train_all),
        "test_total": len(test_all),
        "total": len(train_all) + len(test_all),
        "train_by_platform": dict(Counter(r["platform"] for r in train_all)),
        "test_by_platform": dict(Counter(r["platform"] for r in test_all)),
        "train_by_source": dict(Counter(r["source"] for r in train_all)),
        "test_by_source": dict(Counter(r["source"] for r in test_all)),
        "final_by_platform": final_platform,
        "labels_by_source": {f"{k[0]}/{k[1]}": v for k, v in sorted(sink.source_rows.items())},
        "images_by_source": {f"{k[0]}/{k[1]}": v for k, v in sorted(sink.source_imgs.items())},
        "final_by_source": final_by_source,
        "dedupe": {
            "checked_images": ded.checked,
            "kept_images": ded.kept,
            "reused_prefiltered_images": sink.reused,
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

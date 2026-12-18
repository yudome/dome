import hashlib
import json
import random
import re
import textwrap
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor

import numpy as np
from PIL import Image, ImageDraw, ImageFile, ImageFont

from prepare_grounding import (ROOT, RAW, EVAL_ROOT, BENCH, dhash_img, load_runtime_prompt_template,
                               add_aria_ui_desktop, iter_json_array, clean_instruction, normalize_bbox)

ImageFile.LOAD_TRUNCATED_IMAGES = False
src = ROOT / "data/grounding_round2_json"
dst = ROOT / "data/grounding_round3"
suites = ("screenspot-v2", "screenspot-pro", "osworld-g", "ui-vision")
overlays = {f"desktop/{name}.jpg" for name in ("d73605f2ae1c569610ed", "75af2e0ffc8f2b3b29cd",
            "4659256966a9426bbfaa", "7ee20b0a14349f4643bf", "5cbe4c5c0e74be15ae4c", "a68cc67858d8abec5494")}
basis = np.cos(np.pi * np.outer(np.arange(8), np.arange(32) + .5) / 32)


def rows(path):
    with path.open() as f:
        yield from map(json.loads, f)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def fingerprint(path):
    with Image.open(path) as im:
        small = im.convert("L").resize((32, 32), Image.Resampling.LANCZOS)
        dct = basis @ np.asarray(small) @ basis.T
        ph = int.from_bytes(np.packbits(dct > np.median(dct)).tobytes())
        return sha(path), dhash_img(im), ph, *im.size, im.getexif().get(274, 1)


def hashes():
    paths = {}
    for suite in suites:
        base = EVAL_ROOT / suite
        for r in rows(base / "image-sha256.jsonl"):
            p = base / r["relative"]
            if p.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp"):
                paths[p] = r["sha256"]
        assert all(base / r["image"] in paths for r in rows(base / "manifest.jsonl"))
    for sub in ("images", "images100"):
        for p in (BENCH / "screenspot-v2" / sub).glob("*.png"):
            paths[p] = None
    for split in ("train", "test"):
        for r in rows(src / f"{split}.jsonl"):
            paths[src / "images" / r["image"]] = None
    with ProcessPoolExecutor(4) as pool, (dst / "hashes.jsonl").open("x") as f:
        for p, h in zip(paths, pool.map(fingerprint, paths, chunksize=8)):
            assert paths[p] in (None, h[0]), p
            print(json.dumps([str(p.relative_to(EVAL_ROOT.parent)), *h]), file=f)


def point(r):
    a = json.loads(r["answer"])
    return a["x"], a["y"]


def boxes():
    wanted = defaultdict(dict)
    for r in rows(src / "train.jsonl"):
        wanted[r["source"], r["instruction"], *point(r)][r["id"]] = r["image"]
    found = {}

    def match(platform, source, filename, elements):
        labels = defaultdict(set)
        hits = []
        for e in elements:
            text = clean_instruction(e.get("instruction"))
            bb = normalize_bbox(e.get("bbox"))
            if not text or not bb:
                continue
            xy = tuple(round((a+b)/2*1000) for a, b in zip(bb[:2], bb[2:]))
            labels[text.casefold()].add(xy)
            ids = wanted.get((source, text, *xy))
            if ids:
                for j in range(10):
                    key = f"{platform}:{source}:{filename}:{j}:{text}"
                    rid = hashlib.sha1(key.encode()).hexdigest()[:16]
                    if rid in ids:
                        hits.append((rid, bb, text))
        for rid, bb, text in hits:
            found[rid] = bb, len(labels[text.casefold()])

    class Aria:
        groups = defaultdict(list)

        def add_many(self, platform, source, entries):
            for name, _, elements in entries:
                match(platform, source, name, elements)

    add_aria_ui_desktop(Aria())
    for name, file in (("linux", "linux_splited"), ("macos", "macos_splited"),
                       ("windows", "windows_splited"), ("uibert", "uibert_raw"),
                       ("aw_mobile", "aw_mobile"), ("seeclick", "seeclick_web")):
        platform = {"uibert": "mobile", "aw_mobile": "mobile", "seeclick": "web"}.get(name, "desktop")
        for item in iter_json_array(RAW / f"os-atlas/{file}.json"):
            match(platform, "os_atlas_" + name, item["img_filename"], item["elements"])
        print(name, len(found), flush=True)
    (dst / "boxes.json").write_text(json.dumps(found))


def samples():
    groups = defaultdict(list)
    for r in rows(src / "train.jsonl"):
        groups[r["source"]].append(r)
    font = ImageFont.truetype("DejaVuSans.ttf", 12)
    audit = {}
    for name, group in groups.items():
        sheet = Image.new("RGB", (1000, 1100), "white")
        draw = ImageDraw.Draw(sheet)
        sample = random.Random(307).sample(group, 50)
        audit[name] = [r["id"] for r in sample]
        for i, r in enumerate(sample):
            x, y = i % 5 * 200, i // 5 * 110
            with Image.open(src / "images" / r["image"]) as im:
                u, v = [round(a*b/1000) for a, b in zip(point(r), im.size)]
                sheet.paste(im.crop((u-99, v-34, u+99, v+34)), (x, y))
            draw.ellipse((x+94,y+29,x+104,y+39), outline="#ff1952", width=2)
            label = textwrap.wrap(f'{i+1} {r["instruction"]}', 29, max_lines=3, placeholder="…")
            draw.multiline_text((x, y+68), "\n".join(label), fill="black", font=font, spacing=0)
        sheet.save(dst / f"{name}.png")
    (dst / "sample_ids.json").write_text(json.dumps(audit))


def norm(s):
    return " ".join(re.findall(r"\w+", s.casefold()))


def overlap(train, refs, fingerprints):
    names = sorted({r["image"] for r in train})
    texts = Counter(norm(r["instruction"]) for r in train)
    banned = set()
    near = defaultdict(set)
    report = {}
    for suite, group in {**refs, "train": train}.items():
        paths = sorted({r["image"] for r in group})
        types = Counter(norm(r["instruction"]) for r in group if r["instruction"])
        common = texts.keys() & types.keys()
        if suite != "train":
            banned.update(types.keys())
        other = [fingerprints[p] for p in paths]
        exact = {h[0] for h in other}
        dh, ph = np.array([h[1:3] for h in other], dtype=np.uint64).T
        matches = Counter()
        for i, name in enumerate(names):
            sh, d, p = fingerprints[name][:3]
            end = i if suite == "train" else len(paths)
            a = np.bitwise_count(dh[:end] ^ d) <= 6
            b = np.bitwise_count(ph[:end] ^ p) <= 6
            indices = np.flatnonzero(a | b)
            matches["exact_images"] += int(sh in exact) if suite != "train" else int(any(other[j][0] == sh for j in indices))
            matches["dh_pairs"] += int(a.sum())
            matches["ph_pairs"] += int(b.sum())
            matches["union_pairs"] += len(indices)
            matches["matched_images"] += bool(len(indices))
            if suite == "train":
                for j in indices:
                    near[name].add(paths[j])
                    near[paths[j]].add(name)
            elif len(indices):
                near[name].add("eval")
        report[suite] = dict(matches, images=len(paths), texts=len(types), shared_texts=len(common),
                             shared_train_rows=sum(texts[t] for t in common), shared_ref_rows=sum(types[t] for t in common))
    return banned, near, report


def size(area):
    if area is None:
        return "unknown"
    return "small" if area <= .001 else "medium" if area <= .01 else "large"


def kind(r, bb, w, h):
    tag = (r["data_type"] or "").lower()
    if tag in ("icon", "android.widget.imagebutton", "axdockitem"):
        return "icon"
    if tag in ("text", "label", "axstatictext", "static", "paragraph", "android.widget.textview"):
        return "text"
    if re.search(r"\bicon\b", r["instruction"], re.I):
        return "icon_proxy"
    if bb:
        x, y, u, v = bb
        if .72 <= (u-x)*w/((v-y)*h) <= 1.4 and max((u-x)*w, (v-y)*h) <= 72:
            return "icon_proxy"
    return "unknown"


def describe(group, dims, boxes):
    summary = defaultdict(Counter)
    for r in group:
        if "answer" in r:
            w, h = dims[r["image"]]
            bb, _ = boxes.get(r["id"], (None, None))
            area = (bb[2]-bb[0])*(bb[3]-bb[1]) if bb else None
            k = kind(r, bb, w, h)
            platform = r["platform"]
        else:
            w, h = r["width"], r["height"]
            area = r["bbox"][2]*r["bbox"][3]/(w*h) if r["box_type"] == "bbox" else None
            k = r["ui_type"] or "unknown"
            platform = r["platform"] if r["platform"] in ("mobile", "web") else "desktop"
        summary["platform"][platform] += 1
        summary["type"][k] += 1
        summary["area"][size(area)] += 1
        summary["resolution"][f"{w}x{h}"] += 1
        summary["long_side"]["<=1280" if max(w,h)<=1280 else "<=1600" if max(w,h)<=1600 else ">1600"] += 1
    return dict(summary, rows=len(group), images=len({r["image"] for r in group}))


def collect():
    train = list(rows(src / "train.jsonl"))
    test = list(rows(src / "test.jsonl"))
    refs = {"test": test, "desktop60": json.loads((src / "heldout_desktop.json").read_text()),
            "ab120": json.loads((EVAL_ROOT / "ab40_heldout120.json").read_text())}
    dims = {}
    fp = {}
    bench = []
    for path, *h in rows(dst / "hashes.jsonl"):
        if path.startswith("train/"):
            path = path.split("/images/")[1]
            dims[path] = h[3:5]
            assert h[5] == 1 and max(dims[path]) <= (1600 if path.startswith("desktop/") else 1280)
        elif path.startswith("bench/"):
            bench.append({"image": path, "instruction": ""})
        fp[path] = h
    refs["bench"] = bench
    eval_stats = {}
    for suite in suites:
        group = list(rows(EVAL_ROOT / suite / "manifest.jsonl"))
        eval_stats[suite] = describe(group, None, None)
        for r in group:
            r["image"] = f'eval/{suite}/{r["image"]}'
        refs[suite] = group + [{"image": p, "instruction": ""} for p in fp if p.startswith(f"eval/{suite}/")]
    template = load_runtime_prompt_template()
    for r in train + test + refs["desktop60"]:
        assert r["prompt"] == template.replace("{instruction}", r["instruction"])
        if "answer" in r:
            assert json.dumps(dict(zip(("x", "y"), point(r)))) == r["answer"]
            assert all(type(x) is int and 0 <= x < 1000 for x in point(r))
    banned, near, report = overlap(train, refs, fp)
    return train, dims, banned, near, dict(overlap=report, eval=eval_stats)


def desktop_labels(train, dims):
    template = load_runtime_prompt_template()
    lookup = defaultdict(dict)
    for r in train:
        if r["platform"] == "desktop" and r["source"].startswith("os_atlas"):
            lookup[r["source"], r["instruction"], *point(r)][r["id"]] = r["image"]
    labels = defaultdict(dict)
    sources = {r["image"]:r["source"] for r in train}
    for os_name in ("windows", "linux", "macos"):
        source = "os_atlas_" + os_name
        for item in iter_json_array(RAW / f"os-atlas/{os_name}_splited.json"):
            matches = set()
            candidates = {}
            for e in item["elements"]:
                text = clean_instruction(e.get("instruction"))
                bb = normalize_bbox(e.get("bbox"))
                if not text or not bb:
                    continue
                x, y = (round((a+b)/2*1000) for a,b in zip(bb[:2],bb[2:]))
                candidates[text,x,y] = bb, e.get("data_type", "")
                ids = lookup.get((source, text, x, y))
                if ids:
                    for j in range(10):
                        key = f'desktop:{source}:{item["img_filename"]}:{j}:{text}'
                        rid = hashlib.sha1(key.encode()).hexdigest()[:16]
                        if rid in ids:
                            matches.add(ids[rid])
            if matches:
                assert len(matches) == 1
                labels[matches.pop()].update(candidates)
    with (dst / "extra.jsonl").open("x") as f:
        for image, group in labels.items():
            source = sources[image]
            counts = Counter(norm(t) for t,_,_ in group)
            for (text,x,y), (bb, tag) in group.items():
                if counts[norm(text)] != 1:
                    continue
                rid = hashlib.sha256(f"{image}:{text}:{x}:{y}".encode()).hexdigest()[:16]
                row = dict(id=rid, image=image, platform="desktop", source=source, instruction=text,
                           prompt=template.replace("{instruction}",text), answer=json.dumps(dict(x=x,y=y)), data_type=tag)
                if "icon" in kind(row, bb, *dims[image]) or (bb[2]-bb[0])*(bb[3]-bb[1]) <= .001:
                    print(json.dumps([row, bb]), file=f)


def curate():
    train, dims, banned, near, stats = collect()
    boxes = json.loads((dst / "boxes.json").read_text())
    stats["before"] = describe(train, dims, boxes)
    stats["before_sources"] = Counter(r["source"] for r in train)
    stats["ambiguous_raw"] = Counter(r["source"] for r in train if boxes.get(r["id"], (None,0))[1] > 1)
    ids = json.loads((dst / "sample_ids.json").read_text())
    flagged = {"os_atlas_windows":[2,4,8,19,31,32,44,45,50], "os_atlas_linux":[9,11,14,43],
               "os_atlas_macos":[10,15,16,27,41], "os_atlas_aw_mobile":[6,9,19,20,28,30,40,48],
               "os_atlas_seeclick":[12,35,37], "omniact":[21,27,34], "vm_atspi":[25,27,29,35,41]}
    bad = {ids[s][n-1] for s, ns in flagged.items() for n in ns}
    original = {r["id"] for r in train}
    for r, bb in rows(dst / "extra.jsonl"):
        train.append(r)
        boxes[r["id"]] = bb, 1
    rejected = Counter()
    candidates = defaultdict(dict)
    points = defaultdict(set)
    template = load_runtime_prompt_template()
    for r in train:
        name = r["image"]
        text = re.sub(r"\s+", " ", re.sub("[\ue000-\uf8ff]", " ", r["instruction"])).strip()
        if r["id"] == "59a362c0942eeb57":
            text = "Click the green window control at the top left"
        key = norm(text)
        xy = point(r)
        bb, count = boxes.get(r["id"], (None,1))
        if bb:
            assert all(a <= v/1000 <= b for v,a,b in zip(xy,bb[:2],bb[2:]))
        if r["source"] in ("aria_ui_desktop", "showui_desktop"):
            rejected["quarantined_source"] += 1
        elif "eval" in near[name] or key in banned:
            rejected["eval_image_or_text"] += 1
        elif r["id"] in bad or count > 1:
            rejected["review_or_ambiguous"] += 1
        elif not 2 <= len(text) <= 120 or not re.search("[a-zA-Z]", text) or re.search(
                r"(?i)^(class:|https?://|:1\.|____|advertisement$|untitled$)|[a-f0-9]{20}", text):
            rejected["junk"] += 1
        else:
            points[name,key].add(xy)
            candidates[name].setdefault(key, dict(r, instruction=text, prompt=template.replace("{instruction}", text)))
    usable = {}
    for name, group in candidates.items():
        targets = []
        with Image.open(src / "images" / name) as im:
            for key,r in group.items():
                if len(points[name,key]) != 1:
                    continue
                bb = boxes.get(r["id"], (None,))[0]
                area = (bb[2]-bb[0])*(bb[3]-bb[1]) if bb else None
                if bb:
                    crop = im.crop(tuple(round(v*d) for v,d in zip(bb,im.size*2))).convert("L")
                    low,high = crop.getextrema()
                    if high-low < 24 or area > .08:
                        rejected["flat_or_large"] += 1
                        continue
                icon = "icon" in kind(r, bb, *im.size)
                score = 2*icon + (size(area) == "small")
                targets.append((score,r))
        if targets:
            usable[name] = sorted(targets, key=lambda pair:-pair[0])[:10]
    selected = []
    seen = set()
    for name in sorted(usable, key=lambda n:-sum(1+s for s,_ in usable[n])):
        if not near[name] & seen:
            seen.add(name)
            selected.extend(usable[name])
    rng = random.Random(307)
    rng.shuffle(selected)
    selected.sort(key=lambda pair:-pair[0])
    counts = Counter()
    result = []
    desktop = sum(r["platform"] == "desktop" for _,r in selected)
    limits = {"desktop": desktop, "web": desktop//6, "mobile": desktop//6}
    for _,r in selected:
        key = norm(r["instruction"])
        if counts[key] >= 8 or limits[r["platform"]] <= 0:
            continue
        limits[r["platform"]] -= 1
        counts[key] += 1
        result.append(r)
    rng.shuffle(result)
    rejected["debug_overlay"] = sum(r["image"] in overlays for r in result)
    result = [r for r in result if r["image"] not in overlays]
    assert len(result) == len({r["id"] for r in result})
    assert not set(counts) & banned
    assert not any("eval" in near[name] or near[name] & seen for name in seen)
    stats["after"] = describe(result, dims, boxes)
    stats["after_sources"] = Counter(r["source"] for r in result)
    stats["rejected_candidates"] = rejected
    stats["added"] = sum(r["id"] not in original for r in result)
    before = {r["id"]:r["instruction"] for r in train}
    stats["fixed"] = sum(before[r["id"]] != r["instruction"] for r in result)
    for name in sorted({r["image"] for r in result}):
        dest = dst / "images" / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.hardlink_to(src / "images" / name)
    with (dst / "train.jsonl").open("x") as f:
        for r in result:
            print(json.dumps(r, ensure_ascii=False), file=f)
    (dst / "stats.json").write_text(json.dumps(stats, indent=2, sort_keys=True))
    (dst / "extra.jsonl").unlink()


def verify():
    result = list(rows(dst / "train.jsonl"))
    digest = {p.split("/images/")[1]:h[0] for p,*h in rows(dst / "hashes.jsonl") if p.startswith("train/")}
    template = load_runtime_prompt_template()
    for r in result:
        assert r["prompt"] == template.replace("{instruction}", r["instruction"])
        assert r["answer"] == json.dumps(dict(zip(("x","y"), point(r))))
        assert all(type(v) is int and 0 <= v < 1000 for v in point(r))
    files = {dst / "images" / r["image"] for r in result}
    assert len(files) == len({digest[r["image"]] for r in result})
    for path in [src / "test.jsonl", *(EVAL_ROOT / suite / "manifest.jsonl" for suite in suites)]:
        assert not {norm(r["instruction"]) for r in result} & {norm(r["instruction"]) for r in rows(path)}
    with (dst / "images.sha256").open("w") as f:
        for p in sorted(files):
            expected = digest[str(p.relative_to(dst / "images"))]
            assert sha(p) == expected
            print(expected, p.relative_to(dst), sep="  ", file=f)
    print(len(result), len(files), sha(dst / "train.jsonl"), sha(dst / "images.sha256"))


if __name__ == "__main__":
    dst.mkdir()
    hashes()
    samples()
    boxes()
    desktop_labels(list(rows(src / "train.jsonl")), {p.split("/images/")[1]:h[3:5] for p,*h in rows(dst / "hashes.jsonl") if p.startswith("train/")})
    curate()
    verify()

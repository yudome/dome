#!/usr/bin/env python3
import concurrent.futures
import hashlib
import json
import os
import shutil
import sys
import time
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "train"))
import paths

DATA = paths.data()
ROOT = paths.eval()
UA = {"User-Agent": "lupa-eval-grounding/0.1"}
SSV2 = "https://huggingface.co/datasets/OS-Copilot/ScreenSpot-v2/resolve/main"
SSPRO = "https://huggingface.co/datasets/likaixin/ScreenSpot-Pro/resolve/main"
UIVISION = "https://huggingface.co/datasets/ServiceNow/ui-vision/resolve/main"
OSW_RAW = "https://raw.githubusercontent.com/xlang-ai/OSWorld-G/main"
BENCH_DIR = DATA / "bench" / "gemma"


def get_json(url):
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=120) as r:
        return json.load(r)


def download(url, dest, expected=None):
    dest = Path(dest)
    if dest.is_file() and (expected is None or dest.stat().st_size == expected):
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    part = dest.with_suffix(dest.suffix + ".part")
    for attempt in range(4):
        try:
            req = urllib.request.Request(url, headers=UA)
            with urllib.request.urlopen(req, timeout=300) as r, open(part, "wb") as f:
                while True:
                    chunk = r.read(1024 * 1024)
                    if not chunk:
                        break
                    f.write(chunk)
            if expected is not None and part.stat().st_size != expected:
                raise IOError(f"size {part.stat().st_size} != {expected}")
            part.replace(dest)
            return dest
        except Exception:
            if attempt == 3:
                raise
            time.sleep(1 + attempt)


def hf_tree(repo):
    url = f"https://huggingface.co/api/datasets/{repo}/tree/main?recursive=true&limit=1000"
    entries = []
    while url:
        req = urllib.request.Request(url, headers=UA)
        with urllib.request.urlopen(req, timeout=120) as r:
            entries.extend(json.load(r))
            link = r.headers.get("Link")
        url = None
        if link and 'rel="next"' in link:
            url = link.split("<")[1].split(">")[0]
    return entries


def image_size(path):
    with Image.open(path) as im:
        return im.size


def write_jsonl(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w") as f:
        for row in rows:
            f.write(json.dumps(row, separators=(",", ":")) + "\n")


def fetch_screenspot_v2():
    out = ROOT / "screenspot-v2"
    out.mkdir(parents=True, exist_ok=True)
    for name in ["screenspot_desktop_v2.json", "screenspot_mobile_v2.json", "screenspot_web_v2.json"]:
        download(f"{SSV2}/{name}", out / name)
    zip_path = out / "screenspotv2_image.zip"
    local = BENCH_DIR / "screenspot-v2" / "screenspotv2_image.zip"
    if not zip_path.is_file() and local.is_file():
        print("using local screenspot-v2 zip mirror", flush=True)
        shutil.copyfile(local, zip_path)
    if not zip_path.is_file():
        download(f"{SSV2}/screenspotv2_image.zip", zip_path, 1331012233)
    imgdir = out / "images"
    imgdir.mkdir(exist_ok=True)
    if len(list(imgdir.glob("*.png"))) < 756:
        with zipfile.ZipFile(zip_path) as z:
            for info in z.infolist():
                if info.is_dir():
                    continue
                name = Path(info.filename).name
                target = imgdir / name
                if target.is_file():
                    continue
                with z.open(info) as src, open(target, "wb") as dst:
                    shutil.copyfileobj(src, dst)
    rows = []
    for platform, name in [
        ("desktop", "screenspot_desktop_v2.json"),
        ("mobile", "screenspot_mobile_v2.json"),
        ("web", "screenspot_web_v2.json"),
    ]:
        items = json.load(open(out / name))
        for i, item in enumerate(items):
            path = imgdir / item["img_filename"]
            w, h = image_size(path)
            rows.append(
                {
                    "id": f"{platform}:{i}",
                    "platform": platform,
                    "ui_type": item["data_type"],
                    "group": platform,
                    "application": item.get("data_source", ""),
                    "image": f"images/{item['img_filename']}",
                    "instruction": item["instruction"],
                    "width": w,
                    "height": h,
                    "box_type": "bbox",
                    "bbox": [float(v) for v in item["bbox"]],
                }
            )
    write_jsonl(out / "manifest.jsonl", rows)
    print(f"screenspot-v2: {len(rows)} rows", flush=True)
    return rows


def fetch_screenspot_pro():
    out = ROOT / "screenspot-pro"
    out.mkdir(parents=True, exist_ok=True)
    entries = hf_tree("likaixin/ScreenSpot-Pro")
    files = [e for e in entries if e.get("type") == "file" and (e["path"].startswith("annotations/") or e["path"].startswith("images/"))]
    print(f"screenspot-pro: {len(files)} files to fetch", flush=True)

    def grab(entry):
        dest = out / entry["path"]
        encoded = urllib.parse.quote(entry["path"])
        download(f"{SSPRO}/{encoded}", dest, entry.get("size"))
        return dest

    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as ex:
        list(ex.map(grab, files))
    rows = []
    for path in sorted((out / "annotations").glob("*.json")):
        items = json.load(open(path))
        for i, item in enumerate(items):
            bbox = item["bbox"]
            w, h = item.get("img_size") or image_size(out / "images" / item["img_filename"])
            rows.append(
                {
                    "id": item.get("id") or f"{path.stem}:{i}",
                    "platform": item.get("platform", ""),
                    "ui_type": item.get("ui_type", ""),
                    "group": item.get("group", ""),
                    "application": item.get("application", ""),
                    "image": f"images/{item['img_filename']}",
                    "instruction": item["instruction"],
                    "width": w,
                    "height": h,
                    "box_type": "bbox",
                    "bbox": [
                        float(bbox[0]),
                        float(bbox[1]),
                        float(bbox[2] - bbox[0]),
                        float(bbox[3] - bbox[1]),
                    ],
                }
            )
    write_jsonl(out / "manifest.jsonl", rows)
    print(f"screenspot-pro: {len(rows)} rows", flush=True)
    return rows


def fetch_osworld_g():
    out = ROOT / "osworld-g"
    out.mkdir(parents=True, exist_ok=True)
    for name in ["OSWorld-G.json", "OSWorld-G_refined.json", "classification_result.json"]:
        download(f"{OSW_RAW}/benchmark/{name}", out / name)
    download(f"{OSW_RAW}/LICENSE", out / "LICENSE")
    tree = get_json("https://api.github.com/repos/xlang-ai/OSWorld-G/git/trees/main?recursive=1")
    images = [e for e in tree.get("tree", []) if e.get("path", "").startswith("benchmark/images/") and e.get("type") == "blob"]
    print(f"osworld-g: {len(images)} images to fetch", flush=True)

    def grab(entry):
        name = Path(entry["path"]).name
        download(f"{OSW_RAW}/benchmark/images/{name}", out / "images" / name, entry.get("size"))

    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as ex:
        list(ex.map(grab, images))
    annotations = json.load(open(out / "OSWorld-G.json"))
    refined_path = out / "OSWorld-G_refined.json"
    refined = {item["id"]: item for item in json.load(open(refined_path))} if refined_path.is_file() else {}
    classification = json.load(open(out / "classification_result.json"))
    by_id = {}
    for group, items in classification.get("classified", {}).items():
        for item in items:
            by_id.setdefault(item["id"], []).append(group)
    rows = []
    for item in annotations:
        image = item["image_path"]
        w, h = item.get("image_size") or image_size(out / "images" / image)
        refined_item = refined.get(item["id"], item)
        groups = by_id.get(item["id"], [])
        row = {
            "id": item["id"],
            "platform": "osworld",
            "ui_type": "",
            "group": "",
            "groups": groups,
            "application": "",
            "image": f"images/{image}",
            "instruction": refined_item["instruction"],
            "width": w,
            "height": h,
            "box_type": item["box_type"],
        }
        if item["box_type"] == "bbox":
            row["bbox"] = [float(v) for v in item["box_coordinates"]]
        elif item["box_type"] == "polygon":
            row["polygon"] = [float(v) for v in item["box_coordinates"]]
        rows.append(row)
    write_jsonl(out / "manifest.jsonl", rows)
    print(f"osworld-g: {len(rows)} rows", flush=True)
    return rows


def fetch_ui_vision():
    out = ROOT / "ui-vision"
    out.mkdir(parents=True, exist_ok=True)
    download(f"{UIVISION}/README.md", out / "README.md")
    entries = hf_tree("ServiceNow/ui-vision")
    files = [
        e
        for e in entries
        if e.get("type") == "file"
        and (
            e["path"].startswith("annotations/element_grounding/")
            or e["path"].startswith("images/element_grounding/")
        )
    ]
    print(f"ui-vision: {len(files)} files to fetch", flush=True)

    def grab(entry):
        dest = out / entry["path"]
        encoded = urllib.parse.quote(entry["path"])
        download(f"{UIVISION}/{encoded}", dest, entry.get("size"))
        return dest

    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as ex:
        list(ex.map(grab, files))
    rows = []
    for path in sorted((out / "annotations" / "element_grounding").glob("*.json")):
        subset = path.stem.replace("element_grounding_", "")
        items = json.load(open(path))
        for i, item in enumerate(items):
            bbox = item["bbox"]
            w, h = item["image_size"]
            rows.append(
                {
                    "id": f"ui-vision:{subset}:{i}",
                    "platform": item.get("platform", ""),
                    "ui_type": item.get("element_type", ""),
                    "group": subset,
                    "application": item.get("category", ""),
                    "image": f"images/{item['image_path']}",
                    "instruction": item["prompt_to_evaluate"],
                    "width": w,
                    "height": h,
                    "box_type": "bbox",
                    "bbox": [
                        float(bbox[0]),
                        float(bbox[1]),
                        float(bbox[2] - bbox[0]),
                        float(bbox[3] - bbox[1]),
                    ],
                }
            )
    write_jsonl(out / "manifest.jsonl", rows)
    print(f"ui-vision: {len(rows)} rows", flush=True)
    return rows


def write_image_sha256(bench_dir, images_dir):
    manifest = bench_dir / "image-sha256.jsonl"
    if not images_dir.exists():
        return
    rows = []
    for path in sorted(p for p in images_dir.rglob("*") if p.is_file()):
        digest = hashlib.sha256()
        with open(path, "rb") as f:
            while True:
                chunk = f.read(1024 * 1024)
                if not chunk:
                    break
                digest.update(chunk)
        rows.append(
            {
                "path": str(path),
                "relative": str(path.relative_to(bench_dir)),
                "sha256": digest.hexdigest(),
            }
        )
    with open(manifest, "w") as f:
        for row in rows:
            f.write(json.dumps(row, separators=(",", ":")) + "\n")
    print(f"{bench_dir.name}: wrote {len(rows)} image hashes", flush=True)


def dir_bytes(path):
    return sum(p.stat().st_size for p in Path(path).rglob("*") if p.is_file())


def write_provenance(counts):
    lines = [
        "# Screenshot grounding benchmark provenance",
        "",
        "Downloaded by `lupa/eval/scripts/fetch_grounding.py`; no data is committed to git.",
        "",
        "| Dataset | Source | Licence | Items | Images | Local size | Local path |",
        "|---|---|---|---:|---:|---:|---|",
    ]
    ssv2 = ROOT / "screenspot-v2"
    sspro = ROOT / "screenspot-pro"
    osw = ROOT / "osworld-g"
    uiv = ROOT / "ui-vision"
    for name, source, lic, count, path, imgdir in [
        ("ScreenSpot-v2", "https://huggingface.co/datasets/OS-Copilot/ScreenSpot-v2", "Apache-2.0", counts.get("screenspot-v2", 0), ssv2, ssv2 / "images"),
        ("ScreenSpot-Pro", "https://huggingface.co/datasets/likaixin/ScreenSpot-Pro", "MIT", counts.get("screenspot-pro", 0), sspro, sspro / "images"),
        ("OSWorld-G", "https://github.com/xlang-ai/OSWorld-G (benchmark/OSWorld-G_refined.json + benchmark/images; mirror https://huggingface.co/datasets/MMInstruction/OSWorld-G)", "Apache-2.0 (xlang-ai/OSWorld-G LICENSE)", counts.get("osworld-g", 0), osw, osw / "images"),
        ("UI-Vision", "https://huggingface.co/datasets/ServiceNow/ui-vision", "MIT", counts.get("ui-vision", 0), uiv, uiv / "images"),
    ]:
        nimg = len(list(imgdir.rglob("*.*"))) if imgdir.exists() else 0
        lines.append(f"| {name} | {source} | {lic} | {count} | {nimg} | {dir_bytes(path)} B | `{path}` |")
    lines += [
        "",
        f"Fetched: {time.strftime('%Y-%m-%d')}",
        "",
        "ScreenSpot-v2 files: `screenspot_desktop_v2.json`, `screenspot_mobile_v2.json`, `screenspot_web_v2.json`, `screenspotv2_image.zip`, extracted `images/`.",
        "ScreenSpot-Pro files: `annotations/*.json`, `images/<application>/...` from the `likaixin/ScreenSpot-Pro` HF repo.",
        "OSWorld-G files: `OSWorld-G.json`, `OSWorld-G_refined.json` (manifest instructions), `classification_result.json`, `images/`, `LICENSE`.",
        "UI-Vision files: `annotations/element_grounding/*.json`, `images/element_grounding/*` from the `ServiceNow/ui-vision` HF repo.",
        "Per-benchmark image manifests: `<bench>/image-sha256.jsonl` (`path`, `relative`, `sha256`).",
        "",
    ]
    (ROOT / "PROVENANCE.md").write_text("\n".join(lines))


def main():
    ROOT.mkdir(parents=True, exist_ok=True)
    only = set(sys.argv[1:])
    counts = {}
    if not only or "screenspot-v2" in only:
        counts["screenspot-v2"] = len(fetch_screenspot_v2())
    else:
        counts["screenspot-v2"] = sum(1 for _ in open(ROOT / "screenspot-v2" / "manifest.jsonl"))
    if not only or "screenspot-pro" in only:
        counts["screenspot-pro"] = len(fetch_screenspot_pro())
    else:
        counts["screenspot-pro"] = sum(1 for _ in open(ROOT / "screenspot-pro" / "manifest.jsonl"))
    if not only or "osworld-g" in only:
        counts["osworld-g"] = len(fetch_osworld_g())
    else:
        counts["osworld-g"] = sum(1 for _ in open(ROOT / "osworld-g" / "manifest.jsonl"))
    if not only or "ui-vision" in only:
        counts["ui-vision"] = len(fetch_ui_vision())
    else:
        counts["ui-vision"] = sum(1 for _ in open(ROOT / "ui-vision" / "manifest.jsonl"))
    for bench in ["screenspot-v2", "screenspot-pro", "osworld-g", "ui-vision"]:
        write_image_sha256(ROOT / bench, ROOT / bench / "images")
    write_provenance(counts)


if __name__ == "__main__":
    main()

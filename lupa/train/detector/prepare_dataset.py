#!/usr/bin/env python3
import argparse
import hashlib
import json
import random
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

from PIL import Image, ImageEnhance

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DATA_ROOT = paths.data()
CLASSES = ["button", "icon", "field", "text", "checkbox", "slider", "link", "other"]
CLASS_ID = {name: i for i, name in enumerate(CLASSES)}

PUBLIC_MAP = {
    0: "link", 1: "button", 2: "field", 3: "field", 4: "field", 5: "text",
    6: "checkbox", 7: "checkbox", 8: "field", 9: "slider", 10: "checkbox",
    11: "other", 12: "other", 13: "icon", 14: "other", 15: "text",
}

VM_SPLITS = {
    "train": ["gtk-form", "gtk-settings", "qt-dashboard", "qt-media", "qt-chat"],
    "val": ["gtk-dialog", "qt-files"],
    "test": ["gtk-files", "qt-settings"],
}

RESIZE = 640


def source_path(path):
    return Path(path).expanduser()


def mask_rule_field(label):
    l = label.lower()
    if any(k in l for k in [
        "search bar", "search box", "search field", "search_city", "type_area", "type area",
        "find a setting", "text field", "text input", "input field", "input box", "address bar",
        "url bar", "textarea", "text area", "message input", "filter files", "filter files",
    ]):
        return True
    return False


def omniact_class(label, w, h, img_w, img_h):
    l = label.lower()
    area = (w * h) / max(1.0, img_w * img_h)
    if area > 0.7 or "right_click_area" in l:
        return None
    if mask_rule_field(l):
        return "field"
    if any(k in l for k in ["checkbox", "check box", "toggle", "switch", "radio", "expand_", "expand "]):
        return "checkbox"
    if any(k in l for k in ["slider", "volume", "brightness", "seek", "progress", "timeline", "scroll"]):
        return "slider"
    if l in {"website", "hyperlink", "web link", "open website"}:
        return "link"
    if l.startswith(("file_", "folder_")) or any(k in l for k in ["thumbnail", "avatar", "album", "logo", "_icon", "video one", "video two"]):
        return "icon"
    action_kw = [
        "play", "pause", "stop", "open", "close", "save", "back", "next", "previous", "forward",
        "share", "settings", "preferences", "add", "delete", "remove", "edit", "cancel", "done",
        "submit", "apply", "send", "upload", "download", "menu", "more", "option", "help",
        "account", "notification", "sort", "filter", "refresh", "reload", "mute", "calendar",
        "bold", "italic", "underline", "copy", "paste", "cut", "undo", "redo", "print", "export",
        "import", "login", "sign", "logout", "continue", "accept", "decline", "find", "search",
        "select", "create", "like", "goto", "loop", "shuffle", "beginning", "minimize", "maximize",
        "restore", "full_screen", "tab", "button", "btn",
    ]
    if any(k in l for k in action_kw):
        if w / img_w < 0.06 and h / img_h < 0.09 and 0.4 < w / max(h, 1) < 2.5 and len(label.split()) <= 2:
            return "icon"
        return "button"
    if w / max(img_w, 1) < 0.06 and h / max(img_h, 1) < 0.09 and 0.4 < w / max(h, 1) < 2.5 and len(label.split()) <= 2:
        return "icon"
    if len(label.replace("_", " ").split()) >= 2 or w / max(img_w, 1) > 0.25:
        return "text"
    return "other"


def load_public(public_root, records, stats):
    for split in ["train", "val", "test"]:
        split_root = public_root / split
        img_root = split_root / "images"
        lbl_root = split_root / "labels"
        if not img_root.exists() or not lbl_root.exists():
            continue
        img_by_stem = {p.stem: p for p in img_root.iterdir() if p.is_file()}
        for lbl in sorted(lbl_root.glob("*.txt")):
            src = img_by_stem.get(lbl.stem)
            if src is None:
                continue
            with Image.open(src) as im:
                w_img, h_img = im.size
            boxes = []
            for line in lbl.read_text().splitlines():
                parts = line.split()
                if len(parts) < 5:
                    continue
                cid = int(float(parts[0]))
                if cid not in PUBLIC_MAP:
                    continue
                cx, cy, bw, bh = (float(v) for v in parts[1:5])
                boxes.append((PUBLIC_MAP[cid], (cx - bw / 2) * w_img, (cy - bh / 2) * h_img, bw * w_img, bh * h_img))
            if not boxes:
                continue
            records.append({
                "split": split, "source": "public", "app": None,
                "src": src, "name": f"pub_{split}_{src.name}",
                "width": w_img, "height": h_img, "boxes": boxes, "oversample": 1,
            })


def load_vm(vm_root, records, stats):
    for split, apps in VM_SPLITS.items():
        for app in apps:
            app_dir = vm_root / "images" / app
            if not app_dir.exists():
                continue
            for meta_path in sorted(app_dir.glob("*.json")):
                meta = json.loads(meta_path.read_text())
                src = app_dir / meta_path.with_suffix(".png").name
                with Image.open(src) as im:
                    w_img, h_img = im.size
                boxes = []
                for b in meta["boxes"]:
                    label = b["label"]
                    if label not in CLASS_ID:
                        continue
                    x, y, w, h = b["bbox"]
                    boxes.append((label, float(x), float(y), float(w), float(h)))
                if not boxes:
                    continue
                records.append({
                    "split": split, "source": "vm", "app": app,
                    "src": src, "name": f"vm_{app}__{meta_path.stem}.png",
                    "width": w_img, "height": h_img, "boxes": boxes, "oversample": 1,
                })


def load_os_atlas(root, records, stats):
    if not root.exists():
        return
    for os_name in ["linux", "macos"]:
        sel = root / f"{os_name}_selected.json"
        if not sel.exists():
            continue
        data = json.loads(sel.read_text())
        for rec in data:
            src = root / rec["image"]
            boxes = []
            for b in rec["boxes"]:
                if b["label"] not in CLASS_ID:
                    continue
                x, y, w, h = b["bbox"]
                boxes.append((b["label"], float(x), float(y), float(w), float(h)))
            if not boxes:
                continue
            records.append({
                "split": "train", "source": f"os_atlas_{os_name}", "app": None,
                "src": src, "name": f"osatlas_{os_name}_{Path(rec['image']).name}",
                "width": rec["width"], "height": rec["height"], "boxes": boxes, "oversample": 1,
            })


def load_omniact(root, records, stats):
    extracted = root / "extracted"
    boxes_root = extracted / "data/metadata/desktop/boxes"
    img_root = extracted / "data/data/desktop"
    if not boxes_root.exists():
        return
    for box_path in sorted(boxes_root.rglob("*.json")):
        app = box_path.parent.name
        stem = box_path.stem
        img_candidates = list((img_root / app).glob(stem + "*.png"))
        if not img_candidates:
            continue
        src = img_candidates[0]
        with Image.open(src) as im:
            w_img, h_img = im.size
        raw = json.loads(box_path.read_text())
        boxes = []
        for _, item in raw.items():
            label = item.get("label", "")
            x1, y1 = item["top_left"]
            x2, y2 = item["bottom_right"]
            w = x2 - x1
            h = y2 - y1
            if w < 3 or h < 3:
                continue
            cls = omniact_class(label, w, h, w_img, h_img)
            if cls is None:
                continue
            x1 = max(0.0, min(float(w_img), float(x1)))
            y1 = max(0.0, min(float(h_img), float(y1)))
            w = min(max(0.0, float(w)), w_img - x1)
            h = min(max(0.0, float(h)), h_img - y1)
            if w < 2 or h < 2:
                continue
            boxes.append((cls, x1, y1, w, h))
        if not boxes:
            continue
        records.append({
            "split": "train", "source": "omniact", "app": app,
            "src": src, "name": f"omniact_{app}_{src.name}",
            "width": w_img, "height": h_img, "boxes": boxes, "oversample": 1,
        })


def cap_boxes(boxes, max_gt, key):
    if max_gt <= 0 or len(boxes) <= max_gt:
        return boxes, 0
    order = {"slider": 0, "checkbox": 1, "icon": 2, "field": 3, "text": 4, "other": 5, "button": 6, "link": 7}
    rng = random.Random(int(hashlib.sha256(key.encode()).hexdigest()[:8], 16))
    grouped = defaultdict(list)
    for b in boxes:
        grouped[b[0]].append(b)
    for k in grouped:
        rng.shuffle(grouped[k])
    chosen = []
    for cls in sorted(grouped, key=lambda c: order.get(c, 8)):
        for b in grouped[cls]:
            if len(chosen) < max_gt:
                chosen.append(b)
    return chosen, len(boxes) - len(chosen)


def oversample_plan(records, slider_mult, checkbox_mult, icon_mult):
    for rec in records:
        if rec["split"] != "train":
            continue
        present = {b[0] for b in rec["boxes"]}
        mult = 1
        if "slider" in present:
            mult = max(mult, slider_mult)
        if "checkbox" in present:
            mult = max(mult, checkbox_mult)
        if "icon" in present:
            mult = max(mult, icon_mult)
        rec["oversample"] = mult
        rec["aug_copies"] = max(0, mult - 1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--public", default=str(DATA_ROOT / "train/detector/data/ui-elements-detection"))
    ap.add_argument("--vm", default=str(DATA_ROOT / "train/detector/data/vm"))
    ap.add_argument("--os-atlas", default=str(DATA_ROOT / "train/detector/data/os-atlas"))
    ap.add_argument("--omniact", default=str(DATA_ROOT / "train/detector/data/omniact"))
    ap.add_argument("--out", default=str(DATA_ROOT / "train/detector/data/dataset_r2"))
    ap.add_argument("--resize", type=int, default=640)
    ap.add_argument("--max-gt", type=int, default=150)
    ap.add_argument("--slider-mult", type=int, default=4)
    ap.add_argument("--checkbox-mult", type=int, default=2)
    ap.add_argument("--icon-mult", type=int, default=2)
    args = ap.parse_args()
    global RESIZE
    RESIZE = args.resize
    public_root = source_path(args.public)
    vm_root = source_path(args.vm)
    os_root = source_path(args.os_atlas)
    omni_root = source_path(args.omniact)
    out = Path(args.out)
    records = []
    load_public(public_root, records, None)
    load_vm(vm_root, records, None)
    load_os_atlas(os_root, records, None)
    load_omniact(omni_root, records, None)
    stats = {
        "classes": CLASSES,
        "sources": {},
        "max_gt": args.max_gt,
        "oversample": {"slider": args.slider_mult, "checkbox": args.checkbox_mult, "icon": args.icon_mult},
        "splits": {},
    }
    for rec in records:
        src_stats = stats["sources"].setdefault(rec["source"], {
            "images": 0, "boxes": Counter(), "classes": Counter(),
        })
        src_stats["images"] += 1
        for b in rec["boxes"]:
            src_stats["classes"][b[0]] += 1
    removed_total = 0
    for rec in records:
        if rec["split"] == "train":
            rec["boxes"], removed = cap_boxes(rec["boxes"], args.max_gt, rec["name"])
            rec["removed_by_cap"] = removed
            removed_total += removed
    oversample_plan(records, args.slider_mult, args.checkbox_mult, args.icon_mult)
    stats["train_boxes_removed_by_max_gt"] = removed_total
    for split_name in ["train", "val", "test"]:
        split_dir = out / split_name
        img_dir = split_dir / "images"
        ann_dir = split_dir / "annotations"
        img_dir.mkdir(parents=True, exist_ok=True)
        ann_dir.mkdir(parents=True, exist_ok=True)
        for p in img_dir.glob("*"):
            if p.is_file() or p.is_symlink():
                p.unlink()
        images = []
        anns = []
        img_id = 1
        ann_id = 1
        split_stats = {
            "images": 0,
            "original_images": 0,
            "oversampled_images": 0,
            "boxes": Counter(),
            "original_boxes": Counter(),
            "sources": Counter(),
            "source_classes": defaultdict(Counter),
            "source_classes_original": defaultdict(Counter),
        }
        for rec in records:
            if rec["split"] != split_name:
                continue
            copies = 1 + (rec.get("aug_copies", 0) if split_name == "train" else 0)
            for copy_idx in range(copies):
                stem = Path(rec["name"]).stem
                suffix = Path(rec["name"]).suffix or ".png"
                name = rec["name"] if copy_idx == 0 else f"{stem}_aug{copy_idx}{suffix}"
                src = rec["src"]
                boxes = rec["boxes"]
                if copy_idx == 0:
                    with Image.open(src) as im:
                        im = im.convert("RGB").resize((RESIZE, RESIZE), Image.BILINEAR)
                        im.save(img_dir / name)
                else:
                    with Image.open(src) as im:
                        im = im.convert("RGB")
                        factors = [
                            (1.18, 1.08, 1.10), (0.82, 0.92, 0.90), (1.10, 0.88, 1.15),
                            (0.88, 1.12, 0.85), (1.25, 1.00, 0.80),
                        ]
                        br, co, sa = factors[(copy_idx - 1) % len(factors)]
                        im = ImageEnhance.Brightness(im).enhance(br)
                        im = ImageEnhance.Contrast(im).enhance(co)
                        im = ImageEnhance.Color(im).enhance(sa)
                        im = im.resize((RESIZE, RESIZE), Image.BILINEAR)
                        im.save(img_dir / name)
                sx = RESIZE / rec["width"]
                sy = RESIZE / rec["height"]
                images.append({"id": img_id, "file_name": name, "width": RESIZE, "height": RESIZE})
                for label, x, y, w, h in boxes:
                    bx = max(0.0, min(float(RESIZE), x * sx))
                    by = max(0.0, min(float(RESIZE), y * sy))
                    bw = min(w * sx, RESIZE - bx)
                    bh = min(h * sy, RESIZE - by)
                    if bw < 1 or bh < 1:
                        continue
                    anns.append({
                        "id": ann_id, "image_id": img_id, "category_id": CLASS_ID[label],
                        "bbox": [round(bx, 2), round(by, 2), round(bw, 2), round(bh, 2)],
                        "area": round(bw * bh, 2), "iscrowd": 0, "segmentation": [],
                    })
                    ann_id += 1
                    split_stats["boxes"][label] += 1
                    if copy_idx == 0:
                        split_stats["original_boxes"][label] += 1
                    split_stats["source_classes"][rec["source"]][label] += 1
                    if copy_idx == 0:
                        split_stats["source_classes_original"][rec["source"]][label] += 1
                img_id += 1
                split_stats["sources"][rec["source"]] += 1
                split_stats["images"] += 1
                if copy_idx == 0:
                    split_stats["original_images"] += 1
                else:
                    split_stats["oversampled_images"] += 1
        coco = {
            "images": images,
            "annotations": anns,
            "categories": [{"id": i, "name": name, "supercategory": "ui"} for i, name in enumerate(CLASSES)],
        }
        (ann_dir / f"instances_{split_name}.json").write_text(json.dumps(coco))
        stats["splits"][split_name] = {
            "images": split_stats["images"],
            "original_images": split_stats["original_images"],
            "oversampled_images": split_stats["oversampled_images"],
            "boxes": {k: split_stats["boxes"].get(k, 0) for k in CLASSES},
            "original_boxes": {k: split_stats["original_boxes"].get(k, 0) for k in CLASSES},
            "sources": dict(split_stats["sources"]),
            "source_classes": {s: {k: split_stats["source_classes"][s].get(k, 0) for k in CLASSES} for s in split_stats["source_classes"]},
            "source_classes_original": {s: {k: split_stats["source_classes_original"][s].get(k, 0) for k in CLASSES} for s in split_stats["source_classes_original"]},
        }
        print(f"{split_name}: images={len(images)} boxes={len(anns)} orig_imgs={split_stats['original_images']} aug_imgs={split_stats['oversampled_images']}")
        print("  " + " ".join(f"{k}={split_stats['boxes'].get(k, 0)}" for k in CLASSES))
    stats["sources"] = {s: {"images": v["images"], "classes": {k: v["classes"].get(k, 0) for k in CLASSES}} for s, v in stats["sources"].items()}
    stats["train_boxes_removed_by_max_gt"] = removed_total
    (out / "stats.json").write_text(json.dumps(stats, indent=2))
    print(f"removed_by_max_gt={removed_total}")
    print(f"sources={json.dumps(stats['sources'])}")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

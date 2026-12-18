#!/usr/bin/env python3
import argparse
import json
import sys
import tempfile
from collections import Counter
from pathlib import Path

import torch
from pycocotools.coco import COCO
from pycocotools.cocoeval import COCOeval

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DATA_ROOT = paths.data()
CLASSES = ["button", "icon", "field", "text", "checkbox", "slider", "link", "other"]


def load_state(path, model):
    ck = torch.load(path, map_location="cpu", weights_only=False)
    if isinstance(ck, dict) and "ema" in ck:
        state = ck["ema"]["module"] if isinstance(ck["ema"], dict) else ck["ema"]
    elif isinstance(ck, dict) and "model" in ck:
        state = ck["model"]
    elif isinstance(ck, dict) and "state_dict" in ck:
        state = ck["state_dict"]
    else:
        state = ck
    state = {k[7:] if k.startswith("module.") else k: v for k, v in state.items()}
    missing, unexpected = model.load_state_dict(state, strict=False)
    if unexpected:
        print(f"unexpected keys: {len(unexpected)} e.g. {unexpected[:3]}")
    if missing:
        print(f"missing keys: {len(missing)} e.g. {missing[:3]}")
    return state


def build_model(dfine, config, checkpoint=None):
    sys.path.insert(0, str(Path(dfine).resolve()))
    from src.core import YAMLConfig
    cfg = YAMLConfig(str(config))
    cfg.yaml_cfg["HGNetv2"]["pretrained"] = False
    model = cfg.model
    if checkpoint:
        load_state(checkpoint, model)
    deploy_model = model.deploy()
    post = cfg.postprocessor.deploy()
    deploy_model.eval()
    post.eval()
    return deploy_model, post, cfg


def build_model_deim(deim, config, checkpoint=None):
    sys.path.insert(0, str(Path(deim).resolve()))
    from engine.core import YAMLConfig
    cfg = YAMLConfig(str(config))
    cfg.yaml_cfg["HGNetv2"]["pretrained"] = False
    model = cfg.model
    if checkpoint:
        load_state(checkpoint, model)
    deploy_model = model.deploy()
    post = cfg.postprocessor.deploy()
    deploy_model.eval()
    post.eval()
    return deploy_model, post, cfg


def metric_from_precision(evaluator):
    precision = evaluator.eval["precision"]
    iou_thrs = evaluator.params.iouThrs
    cat_ids = evaluator.params.catIds
    iou50 = int(abs(iou_thrs - 0.5).argmin())
    per_class = {}
    for k, cid in enumerate(cat_ids):
        pk = precision[:, :, k, 0, 2]
        valid = pk[pk > -1]
        ap5095 = float(valid.mean()) if valid.size else None
        p50 = pk[iou50]
        valid50 = p50[p50 > -1]
        ap50 = float(valid50.mean()) if valid50.size else None
        name = CLASSES[int(cid)] if int(cid) < len(CLASSES) else str(cid)
        per_class[name] = {"ap50": ap50, "ap50_95": ap5095}
    ap50s = [v["ap50"] for v in per_class.values() if v["ap50"] is not None]
    ap5095s = [v["ap50_95"] for v in per_class.values() if v["ap50_95"] is not None]
    return {
        "map50": float(sum(ap50s) / len(ap50s)) if ap50s else None,
        "map50_95": float(sum(ap5095s) / len(ap5095s)) if ap5095s else None,
        "per_class": per_class,
    }


def eval_coco(gt_dict, detections):
    with tempfile.TemporaryDirectory() as td:
        gt_path = Path(td) / "gt.json"
        dt_path = Path(td) / "dt.json"
        gt_path.write_text(json.dumps(gt_dict))
        dt_path.write_text(json.dumps(detections))
        coco_gt = COCO(str(gt_path))
        if len(detections) == 0:
            empty = {name: {"ap50": None, "ap50_95": None} for name in CLASSES}
            return {"map50": None, "map50_95": None, "per_class": empty}
        coco_dt = coco_gt.loadRes(str(dt_path))
        ev = COCOeval(coco_gt, coco_dt, "bbox")
        ev.evaluate()
        ev.accumulate()
        return metric_from_precision(ev)


def subset_eval(gt_dict, detections, image_ids, name):
    ids = set(image_ids)
    sub_gt = {
        "images": [im for im in gt_dict["images"] if im["id"] in ids],
        "annotations": [a for a in gt_dict["annotations"] if a["image_id"] in ids],
        "categories": gt_dict["categories"],
    }
    sub_dt = [d for d in detections if d["image_id"] in ids]
    result = eval_coco(sub_gt, sub_dt)
    result["images"] = len(sub_gt["images"])
    result["annotations"] = len(sub_gt["annotations"])
    print(f"subset {name}: images={result['images']} anns={result['annotations']} mAP50={result['map50']} mAP50:95={result['map50_95']}")
    return result


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dfine", default=str(DATA_ROOT / "train/detector/D-FINE"))
    ap.add_argument("--deim", default=str(DATA_ROOT / "train/detector/DEIM"))
    ap.add_argument("--framework", choices=["dfine", "deim"], default="dfine")
    ap.add_argument("--config", required=True)
    ap.add_argument("--checkpoint", required=True)
    ap.add_argument("--dataset", default=str(DATA_ROOT / "train/detector/data/dataset"))
    ap.add_argument("--split", default="test")
    ap.add_argument("--out", required=True)
    ap.add_argument("--score-thr", type=float, default=0.01)
    args = ap.parse_args()
    dataset = Path(args.dataset) / args.split
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    ann = json.loads((dataset / "annotations" / f"instances_{args.split}.json").read_text())
    gt_counts = Counter(a["category_id"] for a in ann["annotations"])
    detections = []
    if args.framework == "deim":
        from PIL import Image
        from torchvision.transforms import ToTensor
        import torchvision.transforms.functional as TF
        model, post, cfg = build_model_deim(args.deim, args.config, args.checkpoint)
        model.to(device)
        post.to(device)
        for i, im_info in enumerate(ann["images"]):
            im = Image.open(dataset / "images" / im_info["file_name"]).convert("RGB")
            w, h = im.size
            tensor = ToTensor()(TF.resize(im, [640, 640])).unsqueeze(0).to(device)
            size = torch.tensor([[w, h]], dtype=torch.int64, device=device)
            with torch.no_grad():
                outputs = model(tensor)
                lab_t, box_t, score_t = post(outputs, size)
            labels = lab_t[0].cpu().tolist()
            boxes = box_t[0].cpu()
            scores = score_t[0].cpu().tolist()
            image_id = int(im_info["id"])
            for label, box, score in zip(labels, boxes, scores):
                if score < args.score_thr:
                    continue
                x1, y1, x2, y2 = box.tolist()
                detections.append({
                    "image_id": image_id,
                    "category_id": int(label),
                    "bbox": [x1, y1, x2 - x1, y2 - y1],
                    "score": float(score),
                })
            if (i + 1) % 20 == 0:
                print(f"infer {i + 1}/{len(ann['images'])}", flush=True)
    else:
        from src.data import CocoDetection
        from src.data.transforms import Compose
        import src.data.transforms as T
        model, post, cfg = build_model(args.dfine, args.config, args.checkpoint)
        dataset_cfg = cfg.yaml_cfg["val_dataloader"]["dataset"]
        transform_list = []
        for op in dataset_cfg["transforms"]["ops"]:
            op = dict(op)
            cls = getattr(T, op.pop("type"))
            transform_list.append(cls(**op))
        transform = Compose(transform_list)
        ds = CocoDetection(str(dataset / "images"), str(dataset / "annotations" / f"instances_{args.split}.json"), transforms=transform)
        model.to(device)
        for i in range(len(ds)):
            img, target = ds[i]
            with torch.no_grad():
                outputs = model(img.unsqueeze(0).to(device))
                lab_t, box_t, score_t = post(outputs, target["orig_size"].unsqueeze(0).to(device))
            labels = lab_t[0].cpu().tolist()
            boxes = box_t[0].cpu()
            scores = score_t[0].cpu().tolist()
            image_id = int(target["image_id"].item())
            for label, box, score in zip(labels, boxes, scores):
                if score < args.score_thr:
                    continue
                x1, y1, x2, y2 = box.tolist()
                detections.append({
                    "image_id": image_id,
                    "category_id": int(label),
                    "bbox": [x1, y1, x2 - x1, y2 - y1],
                    "score": float(score),
                })
            if (i + 1) % 20 == 0:
                print(f"infer {i + 1}/{len(ds)}", flush=True)
    gt = {"images": ann["images"], "annotations": ann["annotations"], "categories": ann["categories"]}
    overall = eval_coco(gt, detections)
    print(f"overall: images={len(ann['images'])} anns={len(ann['annotations'])} mAP50={overall['map50']:.4f} mAP50:95={overall['map50_95']:.4f}")
    for k, name in enumerate(CLASSES):
        pc = overall["per_class"][name]
        print(f"  {name:9s} gt={gt_counts.get(k, 0):5d} ap50={pc['ap50'] if pc['ap50'] is None else round(pc['ap50'], 4)} ap50_95={pc['ap50_95'] if pc['ap50_95'] is None else round(pc['ap50_95'], 4)}")
    public_ids = [im["id"] for im in ann["images"] if im["file_name"].startswith("pub_")]
    vm_ids = [im["id"] for im in ann["images"] if im["file_name"].startswith("vm_")]
    report = {
        "framework": args.framework,
        "checkpoint": args.checkpoint,
        "config": args.config,
        "split": args.split,
        "images": len(ann["images"]),
        "annotations": len(ann["annotations"]),
        "gt_per_class": {CLASSES[k]: gt_counts.get(k, 0) for k in range(len(CLASSES))},
        "overall": overall,
        "subsets": {},
        "detections": len(detections),
    }
    for name, ids in [("public", public_ids), ("vm", vm_ids)]:
        if ids:
            report["subsets"][name] = subset_eval(gt, detections, ids, name)
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(report, indent=2))
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()

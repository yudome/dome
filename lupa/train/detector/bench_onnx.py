#!/usr/bin/env python3
import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch
from PIL import Image
from torchvision.transforms import ToTensor
import torchvision.transforms.functional as TF

from eval_detector import build_model, build_model_deim

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DATA_ROOT = paths.data()


def box_iou(a, b):
    x1 = max(a[0], b[0])
    y1 = max(a[1], b[1])
    x2 = min(a[2], b[2])
    y2 = min(a[3], b[3])
    inter = max(0.0, x2 - x1) * max(0.0, y2 - y1)
    area_a = max(0.0, a[2] - a[0]) * max(0.0, a[3] - a[1])
    area_b = max(0.0, b[2] - b[0]) * max(0.0, b[3] - b[1])
    return inter / (area_a + area_b - inter + 1e-9)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--onnx", default=str(DATA_ROOT / "models/detector/dfine_n_ui.onnx"))
    ap.add_argument("--dfine", default=str(DATA_ROOT / "train/detector/D-FINE"))
    ap.add_argument("--deim", default=str(DATA_ROOT / "train/detector/DEIM"))
    ap.add_argument("--framework", choices=["dfine", "deim"], default="dfine")
    ap.add_argument("--config", required=True)
    ap.add_argument("--checkpoint", required=True)
    ap.add_argument("--images", default=str(DATA_ROOT / "train/detector/data/dataset/test/images"))
    ap.add_argument("--out", default=str(DATA_ROOT / "models/detector/dfine_n_ui.bench.json"))
    ap.add_argument("--runs", type=int, default=200)
    ap.add_argument("--score-thr", type=float, default=0.2)
    args = ap.parse_args()
    torch.backends.cuda.matmul.allow_tf32 = False
    torch.backends.cudnn.allow_tf32 = False
    so = ort.SessionOptions()
    so.log_severity_level = 3
    sess = ort.InferenceSession(args.onnx, sess_options=so, providers=["CUDAExecutionProvider", "CPUExecutionProvider"])
    avail = sess.get_providers()
    print("ort providers:", avail)
    if args.framework == "deim":
        torch_model, torch_post, _ = build_model_deim(args.deim, args.config, args.checkpoint)
    else:
        torch_model, torch_post, _ = build_model(args.dfine, args.config, args.checkpoint)
    device = torch.device("cuda")
    torch_model.to(device)
    torch_model.eval()
    torch_post.to(device)
    torch_post.eval()
    img_paths = sorted(Path(args.images).iterdir())[:10]
    match_records = []
    for p in img_paths:
        im = Image.open(p).convert("RGB")
        w, h = im.size
        tensor = ToTensor()(TF.resize(im, [640, 640]))
        batch = tensor.unsqueeze(0)
        size = torch.tensor([[w, h]], dtype=torch.int64)
        with torch.no_grad():
            t_lab, t_box, t_scr = torch_post(torch_model(batch.to(device)), size.to(device))
            t_lab, t_box, t_scr = t_lab[0].cpu().numpy(), t_box[0].cpu().numpy(), t_scr[0].cpu().numpy()
        o_lab, o_box, o_scr = sess.run(None, {
            "images": batch.numpy(),
            "orig_target_sizes": size.numpy(),
        })
        o_lab, o_box, o_scr = o_lab[0], o_box[0], o_scr[0]
        sorted_score_diff = float(np.abs(np.sort(t_scr)[::-1] - np.sort(o_scr)[::-1]).max())
        hi = np.where(t_scr >= args.score_thr)[0]
        matched = 0
        min_iou = 1.0
        max_box_diff = 0.0
        max_score_diff = 0.0
        for idx in hi:
            best_iou = 0.0
            best_j = -1
            for j in range(len(o_scr)):
                if o_lab[j] != t_lab[idx]:
                    continue
                iou = box_iou(t_box[idx], o_box[j])
                if iou > best_iou:
                    best_iou = iou
                    best_j = j
            if best_j >= 0 and best_iou >= 0.95:
                matched += 1
                min_iou = min(min_iou, best_iou)
                max_box_diff = max(max_box_diff, float(np.abs(t_box[idx] - o_box[best_j]).max()))
                max_score_diff = max(max_score_diff, float(abs(t_scr[idx] - o_scr[best_j])))
        rec = {
            "image": p.name,
            "high_conf_torch": int(len(hi)),
            "matched_iou95": matched,
            "min_iou": float(min_iou) if matched else None,
            "max_box_diff": float(max_box_diff),
            "max_score_diff": float(max_score_diff),
            "sorted_score_max_diff": float(sorted_score_diff),
        }
        match_records.append(rec)
        print(f"match {p.name}: high={len(hi)} matched={matched} min_iou={rec['min_iou']} box_diff={max_box_diff:.3f} score_diff={max_score_diff:.2e} sorted_score_diff={sorted_score_diff:.2e}")
    del torch_model, torch_post
    torch.cuda.empty_cache()
    tensor = ToTensor()(TF.resize(Image.open(img_paths[0]).convert("RGB"), [640, 640])).unsqueeze(0).numpy()
    size = np.array([[1536, 864]], dtype=np.int64)
    feed = {"images": tensor, "orig_target_sizes": size}
    for _ in range(20):
        sess.run(None, feed)
    times = []
    for _ in range(args.runs):
        t0 = time.perf_counter()
        sess.run(None, feed)
        times.append((time.perf_counter() - t0) * 1000.0)
    arr = np.array(times)
    total_hi = sum(r["high_conf_torch"] for r in match_records)
    total_matched = sum(r["matched_iou95"] for r in match_records)
    report = {
        "onnx": args.onnx,
        "onnx_bytes": Path(args.onnx).stat().st_size,
        "providers": avail,
        "score_threshold": args.score_thr,
        "verification": match_records,
        "high_conf_total": total_hi,
        "high_conf_matched_iou95": total_matched,
        "high_conf_match_fraction": total_matched / total_hi if total_hi else None,
        "max_sorted_score_diff": float(max(r["sorted_score_max_diff"] for r in match_records)),
        "max_matched_box_diff": float(max(r["max_box_diff"] for r in match_records)),
        "max_matched_score_diff": float(max(r["max_score_diff"] for r in match_records)),
        "latency_ms": {
            "runs": args.runs,
            "p50": float(np.percentile(arr, 50)),
            "p90": float(np.percentile(arr, 90)),
            "p99": float(np.percentile(arr, 99)),
            "mean": float(arr.mean()),
        },
        "input": [1, 3, 640, 640],
    }
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(report, indent=2))
    print(f"match fraction={report['high_conf_match_fraction']} max box diff={report['max_matched_box_diff']:.3f} max sorted score diff={report['max_sorted_score_diff']:.2e}")
    print(f"latency p50={report['latency_ms']['p50']:.2f}ms p99={report['latency_ms']['p99']:.2f}ms")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()

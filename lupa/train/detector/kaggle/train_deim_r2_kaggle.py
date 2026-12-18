import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import zipfile
from collections import Counter
from pathlib import Path

WORK = Path("/kaggle/working")
INPUT = Path("/kaggle/input")
SCRATCH = Path("/kaggle/temp") if Path("/kaggle/temp").exists() else WORK / "_scratch"
MAX_TRAIN_SECONDS = int(os.environ.get("LUPA_MAX_TRAIN_SECONDS", str(10 * 3600)))
TARGET_EPOCHS = 120
KEEP = WORK / "keep"
OUT = WORK / "output" / "deim_n_ui_r2"
METRICS = WORK / "metrics.json"

CLASSES = ["button", "icon", "field", "text", "checkbox", "slider", "link", "other"]


def log(*args):
    print(*args, flush=True)


def pip_install():
    pkgs = [
        "faster-coco-eval", "PyYAML", "scipy", "loguru", "transformers", "calflops",
        "tqdm", "tensorboard", "matplotlib", "onnx", "onnxscript", "pycocotools",
        "pillow", "numpy", "six",
    ]
    log("pip install", " ".join(pkgs))
    subprocess.run([sys.executable, "-m", "pip", "install", "-q", *pkgs], check=True)


def extract_inputs():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    extracted = []
    for z in sorted(INPUT.rglob("*.zip")):
        stem = z.stem
        parent = z.parent.name
        name = f"{parent}__{stem}"
        dest = SCRATCH / "input" / name
        if not dest.exists():
            dest.mkdir(parents=True, exist_ok=True)
            with zipfile.ZipFile(z) as zf:
                zf.extractall(dest)
            log("extracted", z, "->", dest)
        extracted.append(dest)
    return [SCRATCH / "input", INPUT]


def find_one(roots, rel_parts):
    for root in roots:
        if not root.exists():
            continue
        for p in root.rglob(rel_parts[-1]):
            if list(p.parts[-len(rel_parts):]) == rel_parts:
                return p
    for root in roots:
        if not root.exists():
            continue
        for p in root.rglob(rel_parts[-1]):
            return p
    return None


def locate_assets():
    roots = extract_inputs()
    ann = find_one(roots, ["train", "annotations", "instances_train.json"])
    if ann is None:
        raise RuntimeError("instances_train.json not found in /kaggle/input")
    dataset_root = ann.parents[2]
    det_solver = find_one(roots, ["engine", "solver", "det_solver.py"])
    if det_solver is None:
        deim_files = list((SCRATCH / "input").rglob("det_solver.py"))
        if not deim_files:
            raise RuntimeError("DEIM engine not found in input")
        det_solver = deim_files[0]
    deim_root = det_solver.parents[2]
    train_wrapper = find_one(roots, ["detector", "train_deim.py"]) or find_one(roots, ["train_deim.py"])
    if train_wrapper is None:
        raise RuntimeError("train_deim.py not found in input")
    wpath = find_one(roots, ["weights", "deim_n_coco.pth"]) or find_one(roots, ["deim_n_coco.pth"])
    if wpath is None:
        raise RuntimeError("deim_n_coco.pth not found in input")
    log("assets", dataset_root, deim_root, train_wrapper, wpath)
    return dataset_root, deim_root, train_wrapper, wpath


def checkpoint_epoch(path):
    try:
        import torch
        ck = torch.load(str(path), map_location="cpu", weights_only=False)
        if isinstance(ck, dict):
            return int(ck.get("last_epoch", -1))
    except Exception as exc:
        log("bad checkpoint", path, exc)
    return -1


def find_resume_checkpoints(roots):
    last_cands = {}
    best_cands = {}
    for root in roots:
        if not root.exists():
            continue
        for p in root.rglob("*"):
            if not p.is_file() or p.stat().st_size < 5_000_000:
                continue
            name = p.name
            if name in ("last.pth", "resume_last.pth", "deim_n_ui_r2_last.pth"):
                last_cands[p] = checkpoint_epoch(p)
            elif name in ("best_stg1.pth", "resume_best_stg1.pth", "deim_n_ui_r2.pth"):
                best_cands[p] = checkpoint_epoch(p)
    last = max(last_cands.items(), key=lambda kv: kv[1])[0] if last_cands else None
    best = max(best_cands.items(), key=lambda kv: kv[1])[0] if best_cands else None
    if last:
        log("found resume last", last, "epoch", last_cands[last])
    if best:
        log("found resume best", best, "epoch", best_cands[best])
    return last, best


def atomic_copy(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_name(dst.name + ".tmp")
    shutil.copy2(src, tmp)
    tmp.replace(dst)


def snapshot_outputs(signal_state, seen):
    for name, keep_name in [("last.pth", "resume_last.pth"), ("best_stg1.pth", "resume_best_stg1.pth")]:
        p = OUT / name
        if not p.exists():
            continue
        try:
            st = (p.stat().st_size, int(p.stat().st_mtime))
        except FileNotFoundError:
            continue
        prev = seen.get(name)
        seen[name] = st
        if prev == st and st[0] > 5_000_000:
            try:
                if (not (KEEP / keep_name).exists()) or st[1] > int((KEEP / keep_name).stat().st_mtime):
                    atomic_copy(p, KEEP / keep_name)
            except FileNotFoundError:
                pass


def run_training(start_flag, ckpt, dataset_root, deim_run, wrapper, log_path):
    torchrun = shutil.which("torchrun")
    if torchrun is None:
        torchrun = str(Path(sys.executable).parent / "torchrun")
    cmd = [
        torchrun, "--standalone", "--nnodes=1", "--nproc_per_node=2",
        str(wrapper), "train.py",
        "-c", "configs/deim_dfine/custom/deim_n_ui_r2.yml",
        start_flag, str(ckpt),
        "--device", "cuda", "--use-amp", "--seed", "42",
        "--output-dir", str(OUT),
        "-u",
        f"train_dataloader.dataset.img_folder={dataset_root}/train/images",
        f"train_dataloader.dataset.ann_file={dataset_root}/train/annotations/instances_train.json",
        f"val_dataloader.dataset.img_folder={dataset_root}/val/images",
        f"val_dataloader.dataset.ann_file={dataset_root}/val/annotations/instances_val.json",
        "train_dataloader.total_batch_size=16",
        "val_dataloader.total_batch_size=16",
        "checkpoint_freq=999",
    ]
    env = os.environ.copy()
    env.update({
        "PYTHONUNBUFFERED": "1",
        "OMP_NUM_THREADS": "2",
        "MKL_NUM_THREADS": "2",
        "NCCL_P2P_DISABLE": "1",
        "NCCL_IB_DISABLE": "1",
    })
    log("launch", " ".join(cmd))
    logf = open(log_path, "w")

    def pump():
        for line in proc.stdout:
            if logf:
                logf.write(line)
                logf.flush()
            s = line.strip()
            if any(k in s for k in ["Epoch", "Total time", "Start training", "FLOPs", "Error", "Traceback", "Starting", "Initial lr", "building "]):
                log(s)

    proc = subprocess.Popen(cmd, cwd=str(deim_run), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1, start_new_session=True)
    reader = threading.Thread(target=pump, daemon=True)
    reader.start()
    return proc, logf, reader


def wait_training(proc, logf, reader, start_time):
    seen = {}
    stopped = False
    while proc.poll() is None:
        snapshot_outputs(None, seen)
        if (time.time() - start_time) >= MAX_TRAIN_SECONDS:
            log("time budget reached, stopping training")
            stopped = True
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            for _ in range(30):
                if proc.poll() is not None:
                    break
                time.sleep(1)
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            break
        time.sleep(10)
    ret = proc.wait()
    reader.join(timeout=10)
    snapshot_outputs(None, seen)
    logf.close()
    log("training subprocess return", ret, "stopped_by_time", stopped)
    return ret, stopped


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
    from pycocotools.coco import COCO
    from pycocotools.cocoeval import COCOeval
    with tempfile.TemporaryDirectory() as td:
        gt_path = Path(td) / "gt.json"
        dt_path = Path(td) / "dt.json"
        gt_path.write_text(json.dumps(gt_dict))
        dt_path.write_text(json.dumps(detections))
        coco_gt = COCO(str(gt_path))
        if not detections:
            empty = {name: {"ap50": None, "ap50_95": None} for name in CLASSES}
            return {"map50": None, "map50_95": None, "per_class": empty}
        coco_dt = coco_gt.loadRes(str(dt_path))
        ev = COCOeval(coco_gt, coco_dt, "bbox")
        ev.evaluate()
        ev.accumulate()
        return metric_from_precision(ev)


def subset_eval(gt_dict, detections, image_ids):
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
    return result


def load_state(path, model):
    import torch
    ck = torch.load(str(path), map_location="cpu", weights_only=False)
    if isinstance(ck, dict) and "ema" in ck:
        ema = ck["ema"]
        state = ema["module"] if isinstance(ema, dict) and "module" in ema else ema
    elif isinstance(ck, dict) and "model" in ck:
        state = ck["model"]
    elif isinstance(ck, dict) and "state_dict" in ck:
        state = ck["state_dict"]
    else:
        state = ck
    state = {k[7:] if k.startswith("module.") else k: v for k, v in state.items() if isinstance(v, torch.Tensor)}
    missing, unexpected = model.load_state_dict(state, strict=False)
    log("state load missing", len(missing), "unexpected", len(unexpected))
    return ck


def build_deim(deim_root, config_path, checkpoint, device):
    import torch
    root = str(deim_root)
    if root not in sys.path:
        sys.path.insert(0, root)
    from engine.core import YAMLConfig
    cfg = YAMLConfig(str(config_path))
    cfg.yaml_cfg["HGNetv2"]["pretrained"] = False
    model = cfg.model
    load_state(checkpoint, model)
    model = model.deploy()
    post = cfg.postprocessor.deploy()
    model.to(device).eval()
    post.to(device).eval()
    return model, post


def evaluate_checkpoint(deim_root, config_path, checkpoint, dataset_root, device):
    import torch
    from PIL import Image
    from torchvision.transforms import ToTensor
    import torchvision.transforms.functional as TF
    model, post = build_deim(deim_root, config_path, checkpoint, device)
    ann_path = dataset_root / "test/annotations/instances_test.json"
    ann = json.loads(ann_path.read_text())
    img_root = dataset_root / "test/images"
    detections = []
    for i, im_info in enumerate(ann["images"]):
        im = Image.open(img_root / im_info["file_name"]).convert("RGB")
        w, h = im.size
        tensor = ToTensor()(TF.resize(im, [640, 640])).unsqueeze(0).to(device)
        size = torch.tensor([[w, h]], dtype=torch.int64, device=device)
        with torch.no_grad():
            outputs = model(tensor)
            lab_t, box_t, score_t = post(outputs, size)
        labels = lab_t[0].cpu().tolist()
        boxes = box_t[0].cpu().tolist()
        scores = score_t[0].cpu().tolist()
        image_id = int(im_info["id"])
        for label, box, score in zip(labels, boxes, scores):
            if score < 0.01:
                continue
            x1, y1, x2, y2 = box
            detections.append({
                "image_id": image_id, "category_id": int(label),
                "bbox": [x1, y1, x2 - x1, y2 - y1], "score": float(score),
            })
        if (i + 1) % 20 == 0:
            log("infer", i + 1, "/", len(ann["images"]))
    gt = {"images": ann["images"], "annotations": ann["annotations"], "categories": ann["categories"]}
    overall = eval_coco(gt, detections)
    gt_counts = Counter(a["category_id"] for a in ann["annotations"])
    report = {
        "images": len(ann["images"]),
        "annotations": len(ann["annotations"]),
        "gt_per_class": {CLASSES[k]: gt_counts.get(k, 0) for k in range(len(CLASSES))},
        "overall": overall,
        "subsets": {},
        "detections": len(detections),
    }
    public_ids = [im["id"] for im in ann["images"] if im["file_name"].startswith("pub_")]
    vm_ids = [im["id"] for im in ann["images"] if im["file_name"].startswith("vm_")]
    if public_ids:
        report["subsets"]["public"] = subset_eval(gt, detections, public_ids)
    if vm_ids:
        report["subsets"]["vm"] = subset_eval(gt, detections, vm_ids)
    log("test mAP50", report["overall"]["map50"], "mAP50:95", report["overall"]["map50_95"])
    return report


def export_onnx(deim_root, config_path, checkpoint, out_path, device):
    import torch
    import torch.nn as nn
    model, post = build_deim(deim_root, config_path, checkpoint, device)

    class Wrapper(nn.Module):
        def __init__(self, model, post):
            super().__init__()
            self.model = model
            self.post = post

        def forward(self, images, orig_target_sizes):
            return self.post(self.model(images), orig_target_sizes)

    wrapper = Wrapper(model, post).eval()
    data = torch.rand(1, 3, 640, 640, device=device)
    size = torch.tensor([[640, 640]], dtype=torch.int64, device=device)
    args = (
        (data, size), str(out_path),
    )
    kwargs = dict(
        input_names=["images", "orig_target_sizes"],
        output_names=["labels", "boxes", "scores"],
        dynamic_axes={"images": {0: "N"}, "orig_target_sizes": {0: "N"}},
        opset_version=16,
        do_constant_folding=True,
    )
    try:
        torch.onnx.export(wrapper, *args, **kwargs)
    except Exception as exc:
        log("default onnx export failed", exc)
        torch.onnx.export(wrapper, *args, dynamo=False, **kwargs)
    import onnx
    m = onnx.load(str(out_path), load_external_data=True)
    for init in m.graph.initializer:
        init.external_data.clear()
        init.data_location = onnx.TensorProto.DEFAULT
    onnx.save(m, str(out_path))
    data_file = Path(str(out_path) + ".data")
    if data_file.exists():
        data_file.unlink()
    onnx.checker.check_model(onnx.load(str(out_path)))
    log("wrote onnx", out_path, out_path.stat().st_size)
    return out_path.stat().st_size


def choose_checkpoint(name, fallback):
    a = OUT / name
    b = KEEP / ("resume_" + name)
    best = None
    best_ep = -2
    for p in [a, b]:
        if p.exists():
            ep = checkpoint_epoch(p)
            if ep > best_ep:
                best_ep = ep
                best = p
    if best is None:
        return fallback, best_ep
    return best, best_ep


def main():
    started = time.time()
    KEEP.mkdir(parents=True, exist_ok=True)
    OUT.mkdir(parents=True, exist_ok=True)
    WORK.mkdir(parents=True, exist_ok=True)
    log("gpu devices", os.environ.get("CUDA_VISIBLE_DEVICES"), "start", time.strftime("%H:%M:%S"))
    subprocess.run(["nvidia-smi"], check=False)
    pip_install()
    import torch
    log("torch", torch.__version__, "cuda", torch.cuda.is_available(), "count", torch.cuda.device_count())
    if torch.cuda.is_available():
        log("devices", [torch.cuda.get_device_name(i) for i in range(torch.cuda.device_count())])
    dataset_root, deim_root, train_wrapper, weight_path = locate_assets()
    roots = [SCRATCH / "input", INPUT]
    prev_last, prev_best = find_resume_checkpoints(roots)
    deim_run = SCRATCH / "DEIM"
    if deim_run.exists():
        shutil.rmtree(deim_run)
    shutil.copytree(deim_root, deim_run, ignore=shutil.ignore_patterns(".git", "__pycache__", "output"))
    tf_path = deim_run / "engine/data/transforms/_transforms.py"
    if tf_path.exists():
        tf_src = tf_path.read_text()
        marker = "torchvision.disable_beta_transforms_warning()"
        if marker in tf_src and "_lupa_tv_transform" not in tf_src:
            shim = (
                marker + "\n"
                "_orig_tv_transform = T.Transform.transform\n"
                "def _lupa_tv_transform(self, inpt, params):\n"
                "    try:\n"
                "        return _orig_tv_transform(self, inpt, params)\n"
                "    except NotImplementedError:\n"
                "        return self._transform(inpt, params)\n"
                "T.Transform.transform = _lupa_tv_transform\n"
            )
            tf_path.write_text(tf_src.replace(marker, shim, 1))
    cfg_dir = deim_run / "configs/deim_dfine/custom"
    cfg_dir.mkdir(parents=True, exist_ok=True)
    cfg_src = train_wrapper.parent / "deim_n_ui_r2.yml"
    if not cfg_src.exists():
        cfg_src = Path(__file__).resolve().parent.parent / "deim_n_ui_r2.yml"
    shutil.copy2(cfg_src, cfg_dir / "deim_n_ui_r2.yml")
    wrapper_copy = SCRATCH / "train_deim.py"
    shutil.copy2(train_wrapper, wrapper_copy)
    if prev_last is not None:
        atomic_copy(prev_last, OUT / "last.pth")
        atomic_copy(prev_last, KEEP / "resume_last.pth")
    if prev_best is not None:
        atomic_copy(prev_best, OUT / "best_stg1.pth")
        atomic_copy(prev_best, KEEP / "resume_best_stg1.pth")
    start_epoch = checkpoint_epoch(OUT / "last.pth") if (OUT / "last.pth").exists() else -1
    log("starting epoch", start_epoch + 1)
    stopped_by_time = False
    ret = 0
    if start_epoch + 1 < TARGET_EPOCHS:
        if (OUT / "last.pth").exists():
            start_flag, ckpt = "-r", OUT / "last.pth"
        else:
            start_flag, ckpt = "-t", weight_path
        proc, logf, reader = run_training(start_flag, ckpt, dataset_root, deim_run, wrapper_copy, WORK / "train_console.log")
        ret, stopped_by_time = wait_training(proc, logf, reader, started)
    last_ckpt, last_ep = choose_checkpoint("last.pth", None)
    if last_ckpt is not None:
        atomic_copy(last_ckpt, WORK / "deim_n_ui_r2_last.pth")
    epochs_done = max(start_epoch, last_ep) + 1
    best_ckpt, best_ep = choose_checkpoint("best_stg1.pth", last_ckpt)
    if best_ckpt is None:
        best_ckpt = last_ckpt
    if best_ckpt is not None:
        atomic_copy(best_ckpt, WORK / "deim_n_ui_r2.pth")
    metrics = {
        "framework": "deim-n",
        "target_epochs": TARGET_EPOCHS,
        "epochs_done": int(epochs_done),
        "last_checkpoint_epoch": int(best_ep if best_ep > -2 else last_ep),
        "complete": bool(epochs_done >= TARGET_EPOCHS),
        "stopped_by_time": bool(stopped_by_time),
        "train_returncode": int(ret),
        "elapsed_train_sec": float(time.time() - started),
        "world_size": 2,
        "batch_size_total": 16,
        "checkpoint": str(WORK / "deim_n_ui_r2.pth"),
        "last_checkpoint": str(WORK / "deim_n_ui_r2_last.pth"),
    }
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    config_path = cfg_dir / "deim_n_ui_r2.yml"
    try:
        if best_ckpt is not None:
            test_report = evaluate_checkpoint(deim_run, config_path, best_ckpt, dataset_root, device)
            metrics["test"] = test_report
            onnx_path = WORK / "deim_n_ui_r2.onnx"
            metrics["onnx"] = {
                "path": str(onnx_path),
                "bytes": export_onnx(deim_run, config_path, best_ckpt, onnx_path, device),
            }
        else:
            metrics["error"] = "no checkpoint produced"
    except Exception as exc:
        metrics["error"] = f"{type(exc).__name__}: {exc}"
        metrics["traceback"] = traceback.format_exc()
        log(metrics["traceback"])
    for d in [OUT / "train_samples", OUT / "val_samples", OUT / "summary", OUT / "eval"]:
        if d.exists():
            shutil.rmtree(d, ignore_errors=True)
    for p in OUT.glob("checkpoint*.pth"):
        p.unlink()
    metrics["session_wall_sec"] = float(time.time() - started)
    METRICS.write_text(json.dumps(metrics, indent=2))
    log("metrics", json.dumps({k: v for k, v in metrics.items() if k != "test"}))
    log("done", time.strftime("%H:%M:%S"))


if __name__ == "__main__":
    main()

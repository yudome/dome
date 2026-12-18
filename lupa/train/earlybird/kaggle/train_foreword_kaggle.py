import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path

WORK = Path("/kaggle/working")
INPUT = Path("/kaggle/input")
SCRATCH = Path("/kaggle/temp") if Path("/kaggle/temp").exists() else WORK / "_scratch"
MAX_TRAIN_SECONDS = int(os.environ.get("LUPA_MAX_TRAIN_SECONDS", str(2400)))
TARGET_STEPS = int(os.environ.get("LUPA_TARGET_STEPS", "3000"))
SAVE_EVERY = int(os.environ.get("LUPA_SAVE_EVERY", "250"))
EVAL_EVERY = int(os.environ.get("LUPA_EVAL_EVERY", "1000"))
L2SP = float(os.environ.get("LUPA_L2SP", "0.03"))
LR = float(os.environ.get("LUPA_LR", "4e-7"))
OUT = WORK / "output" / "foreword_kaggle_r5"
METRICS = WORK / "metrics.json"


def log(*args):
    print(*args, flush=True)


def ensure_deps():
    pkgs = ["transformers>=5.0", "soundfile>=0.14.0", "safetensors", "huggingface_hub>=0.30"]
    try:
        import transformers
        ok = hasattr(transformers, "MoonshineStreamingForConditionalGeneration")
    except Exception:
        ok = False
    if ok:
        return
    log("pip install", " ".join(pkgs))
    subprocess.run([sys.executable, "-m", "pip", "install", "-q", *pkgs], check=True)


def dataset_roots():
    out = []
    if not INPUT.exists():
        return out
    for top in INPUT.iterdir():
        if top.is_dir():
            if top.name == "datasets":
                for owner in sorted(top.iterdir()):
                    if owner.is_dir():
                        for slug in sorted(owner.iterdir()):
                            if slug.is_dir():
                                out.append(slug)
            else:
                out.append(top)
    return out


def extract_inputs():
    roots = dataset_roots()
    for top in list(roots):
        for z in list(top.glob("*.zip")) + list(top.glob("*/*.zip")):
            dest = SCRATCH / "input" / f"{top.name}__{z.stem}"
            if not dest.exists():
                dest.mkdir(parents=True, exist_ok=True)
                with zipfile.ZipFile(z) as zf:
                    zf.extractall(dest)
                log("extracted", z, "->", dest)
            roots.append(dest)
    return roots


def find_asset_dir(roots, hint, required):
    def ok(d):
        return d.is_dir() and all((d / f).exists() for f in required)
    for root in roots:
        if hint in root.name.lower() and ok(root):
            return root
        if ok(root / hint):
            return root / hint
    for root in roots:
        if not root.is_dir():
            continue
        for p in sorted(root.iterdir()):
            if p.is_dir() and hint in p.name.lower() and ok(p):
                return p
    for root in roots:
        if not root.exists():
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            p = Path(dirpath)
            try:
                depth = len(p.relative_to(root).parts)
            except ValueError:
                depth = 0
            if depth >= 4:
                dirnames[:] = []
            if hint in p.name.lower() and ok(p):
                return p
    raise RuntimeError(f"asset {hint} not found in input")


def find_split_dir(roots, name):
    def is_split(d):
        if d.name != name or not d.is_dir():
            return False
        for c in d.iterdir():
            if c.is_dir() and c.name.isdigit():
                return True
        return False
    for root in roots:
        if is_split(root):
            return root
        if is_split(root / name):
            return root / name
        for p in sorted(root.iterdir()) if root.is_dir() else []:
            if is_split(p):
                return p
            if p.is_dir() and p.name == "LibriSpeech" and is_split(p / name):
                return p / name
    for root in roots:
        if not root.exists():
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            p = Path(dirpath)
            if is_split(p):
                return p
            try:
                depth = len(p.relative_to(root).parts)
            except ValueError:
                depth = 0
            if depth >= 3:
                dirnames[:] = []
            dirnames[:] = [d for d in dirnames if not d.isdigit()]
    return None


def build_libri_manifests(private_root, clean_root, other_root, data_dir):
    libri_src = private_root
    clean_root = Path(clean_root)
    other_root = Path(other_root)
    out_dirs = []
    for src in sorted(libri_src.glob("*.jsonl")):
        stem = src.stem
        split_root = other_root if "other" in stem else clean_root
        dst_dir = data_dir / stem
        dst_dir.mkdir(parents=True, exist_ok=True)
        n = 0
        missing = 0
        with open(src) as f, open(dst_dir / "manifest.jsonl", "w") as out:
            for line in f:
                if not line.strip():
                    continue
                r = json.loads(line)
                uid = r["id"]
                parts = uid.split("-")
                if len(parts) < 3:
                    missing += 1
                    continue
                audio = split_root / parts[0] / parts[1] / f"{uid}.flac"
                if not audio.exists():
                    missing += 1
                    continue
                r["audio"] = str(audio)
                out.write(json.dumps(r) + "\n")
                n += 1
        log("libri", stem, "rows", n, "missing", missing)
        if n:
            out_dirs.append((stem, dst_dir))
    return out_dirs


def copy_resume(roots, out_dir):
    for root in roots:
        if not root.exists():
            continue
        cands = [root / "checkpoint", root]
        if root.is_dir():
            cands += [p for p in sorted(root.iterdir()) if p.is_dir()]
            cands += [p / "checkpoint" for p in sorted(root.iterdir()) if p.is_dir()]
        for cp in cands:
            if not (cp / "state.pt").exists():
                continue
            out_dir.mkdir(parents=True, exist_ok=True)
            shutil.copy2(cp / "state.pt", out_dir / "state.pt")
            for d in cp.glob("step*"):
                if d.is_dir():
                    dst = out_dir / d.name
                    if dst.exists():
                        shutil.rmtree(dst)
                    shutil.copytree(d, dst)
            log("resume from", cp)
            return True
    return False


def find_checkpoints(out_dir):
    steps = []
    for p in out_dir.glob("step*"):
        if p.is_dir() and p.name[4:].isdigit():
            steps.append((int(p.name[4:]), p))
    steps.sort()
    return steps


def run_training(cmd, cwd, log_path):
    env = os.environ.copy()
    env.update({
        "PYTHONUNBUFFERED": "1",
        "OMP_NUM_THREADS": "2",
        "MKL_NUM_THREADS": "2",
        "TOKENIZERS_PARALLELISM": "false",
        "NCCL_P2P_DISABLE": "1",
        "NCCL_IB_DISABLE": "1",
    })
    log("launch", " ".join(cmd))
    logf = open(log_path, "w")
    proc = subprocess.Popen(cmd, cwd=str(cwd), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1, start_new_session=True)

    def pump():
        for line in proc.stdout:
            logf.write(line)
            logf.flush()
            s = line.strip()
            if any(k in s for k in ["step ", "saved ", "resuming", "model from", "ddp rank", "dev_", "loss", "Error", "Traceback", "libri ", "stop"]):
                log(s)

    reader = threading.Thread(target=pump, daemon=True)
    reader.start()
    return proc, logf, reader


def wait_training(proc, logf, reader, start_time):
    stopped = False
    limit = MAX_TRAIN_SECONDS + 120
    while proc.poll() is None:
        if time.time() - start_time >= limit:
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
        time.sleep(5)
    ret = proc.wait()
    reader.join(timeout=10)
    logf.close()
    log("training subprocess return", ret, "stopped_by_time", stopped)
    return ret, stopped


def main():
    started = time.time()
    WORK.mkdir(parents=True, exist_ok=True)
    SCRATCH.mkdir(parents=True, exist_ok=True)
    log("gpu devices", os.environ.get("CUDA_VISIBLE_DEVICES"), "start", time.strftime("%H:%M:%S"))
    subprocess.run(["nvidia-smi"], check=False)
    ensure_deps()
    import torch
    log("torch", torch.__version__, "cuda", torch.cuda.is_available(), "count", torch.cuda.device_count())
    if torch.cuda.is_available():
        log("devices", [torch.cuda.get_device_name(i) for i in range(torch.cuda.device_count())])
    roots = extract_inputs()
    code_dir = find_asset_dir(roots, "code", ["train.py", "lib.py"])
    init_dir = find_asset_dir(roots, "r4-step2000", ["config.json", "model.safetensors"])
    stock_dir = find_asset_dir(roots, "stock", ["config.json", "model.safetensors"])
    libri_dir = find_asset_dir(roots, "libri", ["libri_train_clean_a.jsonl"])
    cmd_data = find_asset_dir(roots, "data", ["kokoro_train/manifest.jsonl"])
    clean_root = find_split_dir(roots, "train-clean-100")
    other_root = find_split_dir(roots, "train-other-500")
    if clean_root is None or other_root is None:
        raise RuntimeError(f"librispeech splits missing: clean={clean_root} other={other_root}")
    log("assets", code_dir, init_dir, stock_dir, libri_dir, cmd_data, clean_root, other_root)
    OUT.mkdir(parents=True, exist_ok=True)
    data_dir = SCRATCH / "lupa_data"
    data_dir.mkdir(parents=True, exist_ok=True)
    libri_dirs = build_libri_manifests(libri_dir, clean_root, other_root, data_dir)
    copy_resume(roots, OUT)
    weights = {
        "kokoro_train": 4, "kokoro_train_aug": 4, "piper_train": 4, "piper_train_aug": 4,
        "targeted_kokoro_train": 4, "targeted_kokoro_aug": 4, "targeted_piper_train": 4, "targeted_piper_aug": 4,
        "targeted2_kokoro_train": 4, "targeted2_kokoro_aug": 4, "targeted2_piper_train": 4, "targeted2_piper_aug": 4,
        "targeted3_kokoro_train": 4, "targeted3_kokoro_aug": 4, "targeted3_piper_train": 4, "targeted3_piper_aug": 4,
    }
    data_args = []
    for name, w in weights.items():
        d = cmd_data / name
        if not d.is_dir():
            raise RuntimeError(f"missing command dataset {d}")
        data_args += ["--data", f"{d}:{w}"]
    gen_clean = find_asset_dir(roots, "gen_kokoro_train", ["manifest.jsonl"])
    gen_aug = find_asset_dir(roots, "gen_kokoro_aug", ["manifest.jsonl"])
    for d in (gen_clean, gen_aug):
        data_args += ["--data", f"{d}:4"]
    for name, w in {"targeted4_kokoro_train": 6, "targeted4_kokoro_aug": 6}.items():
        d = cmd_data / name
        if not d.is_dir():
            raise RuntimeError(f"missing command dataset {d}")
        data_args += ["--data", f"{d}:{w}"]
    dev_dir = find_asset_dir(roots, "internal_dev", ["manifest.jsonl"])
    for stem, d in libri_dirs:
        w = 2 if "other" in stem else 1
        data_args += ["--data", f"{d}:{w}"]
    torchrun = shutil.which("torchrun") or str(Path(sys.executable).parent / "torchrun")
    cmd = [
        torchrun, "--standalone", "--nnodes=1", "--nproc_per_node=2",
        str(code_dir / "train.py"), str(OUT),
        "--init", str(init_dir),
        "--l2sp-ref", str(stock_dir),
        "--l2sp", str(L2SP),
        *data_args,
        "--steps", str(TARGET_STEPS),
        "--batch", "48",
        "--lr", str(LR),
        "--warmup", "100",
        "--workers", "2",
        "--device", "cuda",
        "--batch-secs", "6",
        "--lead", "0.12",
        "--command-lead", "0.18",
        "--command-min-heard", "0.07",
        "--eval-every", str(EVAL_EVERY),
        "--save-every", str(SAVE_EVERY),
        "--dev-data", str(dev_dir),
        "--amp", "fp16",
        "--max-seconds", str(MAX_TRAIN_SECONDS),
        "--seed", "1",
    ]
    steps_before = find_checkpoints(OUT)
    start_step = steps_before[-1][0] if steps_before else 0
    stopped_by_time = False
    ret = 0
    if start_step < TARGET_STEPS:
        proc, logf, reader = run_training(cmd, code_dir, WORK / "train_console.log")
        ret, stopped_by_time = wait_training(proc, logf, reader, started)
    steps = find_checkpoints(OUT)
    last_step = steps[-1][0] if steps else start_step
    metrics = {
        "framework": "earlybird-foreword",
        "target_steps": TARGET_STEPS,
        "last_step": int(last_step),
        "complete": bool(last_step >= TARGET_STEPS),
        "stopped_by_time": bool(stopped_by_time),
        "train_returncode": int(ret),
        "elapsed_train_sec": float(time.time() - started),
        "world_size": 2,
        "batch_size_per_rank": 48,
        "lr": LR,
        "l2sp": L2SP,
        "command_lead": 0.18,
        "command_min_heard": 0.07,
        "checkpoints": [p.name for _, p in steps],
        "checkpoint_dir": str(OUT),
        "session_wall_sec": float(time.time() - started),
    }
    if not steps:
        metrics["error"] = "no checkpoint produced"
    METRICS.write_text(json.dumps(metrics, indent=2))
    log("metrics", json.dumps(metrics))
    log("done", time.strftime("%H:%M:%S"))


if __name__ == "__main__":
    main()

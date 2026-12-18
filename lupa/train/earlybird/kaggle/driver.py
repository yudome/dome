#!/usr/bin/env python3
import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CODE = HERE.parent
sys.path.insert(0, str(HERE.parents[1] / "kaggle"))
import common

DATA_ROOT = Path(os.environ.get("LUPA_DATA") or (Path.home() / "lupa-data")).expanduser()
WORK = DATA_ROOT / "train/earlybird"
STAGE = WORK / "kaggle_stage"
PKG = STAGE / "dataset_pkg"
KERNEL_STAGE = STAGE / "kernel"
RESUME_PKG = STAGE / "resume_pkg"
RUNS = WORK / "kaggle_runs"
KAGGLE_CANDIDATES = [
    str(Path(sys.executable).parent / "kaggle"),
    shutil.which("kaggle") or "",
    str(DATA_ROOT / "train/detector/venv/bin/kaggle"),
]
KAGGLE = next((p for p in KAGGLE_CANDIDATES if p and Path(p).exists()), "kaggle")

BASE_META = json.loads((HERE / "kernel-metadata.json").read_text())
DATASET_META = json.loads((HERE / "dataset-metadata.json").read_text())
KERNEL_SLUG = BASE_META["id"]
DATASET_SLUG = DATASET_META["id"]
RESUME_SLUG = "yyyumeniku/lupa-foreword-lupa-resume"


def run(cmd, check=True, timeout=None, capture=True):
    return common.run(cmd, check=check, timeout=timeout, capture=capture)


def kaggle(*args, check=True, timeout=None, capture=True):
    return common.kaggle_cmd(KAGGLE, *args, check=check, timeout=timeout, capture=capture)


def get_username():
    return common.get_username(KAGGLE, BASE_META["id"])


def package_dataset(force=False):
    if force or not (PKG / "dataset-metadata.json").exists():
        run([sys.executable, str(HERE / "build_package.py"), "--out", str(PKG)], timeout=900)
    return PKG


def upsert_dataset(pkg, message="update"):
    return common.upsert_dataset(KAGGLE, pkg, message=message)


def write_kernel_stage(dataset_sources):
    if KERNEL_STAGE.exists():
        shutil.rmtree(KERNEL_STAGE)
    KERNEL_STAGE.mkdir(parents=True)
    common.make_notebook(HERE / "train_foreword_kaggle.py", KERNEL_STAGE / BASE_META["code_file"])
    meta = dict(BASE_META)
    meta["dataset_sources"] = dataset_sources
    meta["kernel_sources"] = BASE_META.get("kernel_sources", [])
    (KERNEL_STAGE / "kernel-metadata.json").write_text(json.dumps(meta, indent=2))
    return KERNEL_STAGE


def push_kernel(dataset_sources, accelerator="NvidiaTeslaT4"):
    stage = write_kernel_stage(dataset_sources)
    return common.push_kernel(KAGGLE, stage, KERNEL_SLUG, accelerator=accelerator)


def kernel_status(slug):
    return common.kernel_status(KAGGLE, slug)


def download_output(slug, dest):
    return common.download_output(KAGGLE, slug, dest)


def find_state(dest):
    cands = [p for p in Path(dest).rglob("state.pt") if p.is_file() and p.stat().st_size > 50_000_000]
    if not cands:
        return None
    return max(cands, key=lambda p: p.stat().st_size)


def find_steps(dest):
    found = []
    for p in Path(dest).rglob("step*"):
        if p.is_dir() and p.name[4:].isdigit():
            found.append((int(p.name[4:]), p))
    found.sort()
    return found


def stage_resume_dataset(session_dir, session_num):
    state = find_state(session_dir)
    steps = find_steps(session_dir)
    if state is None or not steps:
        return None
    latest_num, latest = steps[-1]
    files = [(state, "checkpoint/state.pt")]
    for p in latest.rglob("*"):
        if p.is_file():
            rel = p.relative_to(latest)
            files.append((p, f"checkpoint/{latest.name}/{rel}"))
    meta = {
        "title": "Lupa Foreword Lupa Resume",
        "id": RESUME_SLUG,
        "licenses": [{"name": "CC0-1.0"}],
        "description": f"Resume checkpoint from Lupa Foreword retrain, session {session_num} step {latest_num}.",
    }
    common.build_resume_pkg(RESUME_PKG, meta, files)
    upsert_dataset(RESUME_PKG, message=f"session {session_num} step {latest_num}")
    return RESUME_SLUG


def copy_final(session_dir):
    RUNS.mkdir(parents=True, exist_ok=True)
    final = RUNS / "final"
    if final.exists():
        shutil.rmtree(final)
    final.mkdir(parents=True)
    for p in Path(session_dir).rglob("*"):
        if p.is_file() and (p.name == "metrics.json" or p.name == "train_console.log" or p.name == "state.pt" or (p.parent.name.startswith("step") and p.parent.name[4:].isdigit())):
            rel = p.relative_to(session_dir)
            dst = final / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(p, dst)
    print("artifacts in", RUNS, flush=True)


def upload_once(force_package=False, force_dataset=False):
    username = get_username()
    print("account", username, flush=True)
    pkg = package_dataset(force=force_package)
    st = kaggle("datasets", "status", DATASET_SLUG, "--format", "json", check=False).stdout or ""
    dataset_ready = "ready" in st.lower()
    if force_dataset or force_package or not dataset_ready:
        upsert_dataset(pkg, message="dataset update")
    else:
        print("dataset already ready:", DATASET_SLUG, flush=True)
    resume = RESUME_SLUG if (RESUME_PKG / "dataset-metadata.json").exists() else None
    base_sources = list(BASE_META["dataset_sources"])
    sources = base_sources + ([resume] if resume and resume not in base_sources else [])
    try:
        push_kernel(sources)
    except common.AccountTooNew:
        print("account too new", flush=True)
        return "account_too_new"
    text = kernel_status(KERNEL_SLUG)
    print("kernel", KERNEL_SLUG, "status:", text, flush=True)
    return text


def chain(poll_seconds=300, max_sessions=2):
    def complete(dest, session):
        metrics = {}
        mp = next(iter(Path(dest).rglob("metrics.json")), None)
        if mp:
            metrics = json.loads(mp.read_text())
        if metrics.get("complete"):
            copy_final(dest)
            print("training complete, artifacts in", RUNS, flush=True)
            return True
        if metrics.get("error"):
            print("session error:", metrics["error"], flush=True)
        return False

    def resume(dest, session):
        return stage_resume_dataset(dest, session) is not None

    def push():
        sources = list(BASE_META["dataset_sources"]) + [RESUME_SLUG]
        push_kernel(sources)

    return common.chain_sessions(KAGGLE, KERNEL_SLUG, poll_seconds, max_sessions, lambda s: RUNS / f"session_{s}", complete, resume, push)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["upload", "status", "wait", "run"])
    ap.add_argument("--poll", type=int, default=120)
    ap.add_argument("--max-sessions", type=int, default=2)
    ap.add_argument("--force-package", action="store_true")
    ap.add_argument("--force-dataset", action="store_true")
    args = ap.parse_args()
    if args.mode == "upload":
        upload_once(force_package=args.force_package, force_dataset=args.force_dataset)
    elif args.mode == "status":
        print(kernel_status(KERNEL_SLUG))
    elif args.mode == "wait":
        return chain(poll_seconds=args.poll, max_sessions=args.max_sessions)
    elif args.mode == "run":
        result = upload_once(force_package=args.force_package, force_dataset=args.force_dataset)
        if result == "account_too_new":
            return 0
        return chain(poll_seconds=args.poll, max_sessions=args.max_sessions)
    return 0


if __name__ == "__main__":
    sys.exit(main() or 0)

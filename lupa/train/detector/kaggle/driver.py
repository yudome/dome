#!/usr/bin/env python3
import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "kaggle"))
import common

DETECTOR = HERE.parent
DATA_ROOT = Path(os.environ.get("LUPA_DATA") or (Path.home() / "lupa-data")).expanduser()
WORK = DATA_ROOT / "train/detector"
STAGE = WORK / "kaggle_stage"
PKG = STAGE / "dataset_pkg"
KERNEL_STAGE = STAGE / "kernel"
RESUME_PKG = STAGE / "resume_pkg"
MODELS_R2 = DATA_ROOT / "models/detector/r2"
KAGGLE = str(Path(sys.executable).parent / "kaggle") if (Path(sys.executable).parent / "kaggle").exists() else (shutil.which("kaggle") or "kaggle")

BASE_META = json.loads((HERE / "kernel-metadata.json").read_text())
DATASET_META = json.loads((HERE / "dataset-metadata.json").read_text())
KERNEL_SLUG = BASE_META["id"]
DATASET_SLUG = DATASET_META["id"]
RESUME_SLUG = "yyyumeniku/lupa-detector-r2-resume"


def run(cmd, check=True, timeout=None, capture=True):
    return common.run(cmd, check=check, timeout=timeout, capture=capture)


def kaggle(*args, check=True, timeout=None, capture=True):
    return common.kaggle_cmd(KAGGLE, *args, check=check, timeout=timeout, capture=capture)


def get_username():
    return common.get_username(KAGGLE, BASE_META["id"])


def package_dataset(force=False):
    pkg_script = HERE / "build_package.py"
    if force or not (PKG / "dataset-metadata.json").exists():
        run([sys.executable, str(pkg_script), "--out", str(PKG), "--work", str(WORK)], timeout=600)
    return PKG


def wait_dataset_ready(slug, timeout=1800):
    return common.wait_dataset_ready(KAGGLE, slug, timeout=timeout)


def upsert_dataset(pkg, message="update"):
    return common.upsert_dataset(KAGGLE, pkg, message=message)


class AccountTooNew(common.AccountTooNew):
    pass


def make_notebook(src_path, out_path):
    return common.make_notebook(src_path, out_path)


def write_kernel_stage(dataset_sources):
    if KERNEL_STAGE.exists():
        shutil.rmtree(KERNEL_STAGE)
    KERNEL_STAGE.mkdir(parents=True)
    common.make_notebook(HERE / "train_deim_r2_kaggle.py", KERNEL_STAGE / BASE_META["code_file"])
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


def status_is(text, word):
    return common.status_is(text, word)


def download_output(slug, dest):
    return common.download_output(KAGGLE, slug, dest)


def find_checkpoint(root, names):
    return common.find_checkpoint(root, names)


def stage_resume_dataset(session_dir, session_num):
    leftovers = find_checkpoint(session_dir, {"deim_n_ui_r2_last.pth", "resume_last.pth", "last.pth"})
    bests = find_checkpoint(session_dir, {"deim_n_ui_r2.pth", "resume_best_stg1.pth", "best_stg1.pth"})
    if not leftovers:
        return None
    files = [(next(iter(leftovers.values())), "checkpoint/last.pth")]
    if bests:
        files.append((next(iter(bests.values())), "checkpoint/best_stg1.pth"))
    meta = {
        "title": "Lupa Detector R2 Resume",
        "id": RESUME_SLUG,
        "licenses": [{"name": "Apache-2.0"}],
        "description": f"Resume checkpoint from Lupa detector round 2, session {session_num}.",
    }
    common.build_resume_pkg(RESUME_PKG, meta, files)
    upsert_dataset(RESUME_PKG, message=f"session {session_num} checkpoint")
    return RESUME_SLUG


def copy_final(session_dir):
    MODELS_R2.mkdir(parents=True, exist_ok=True)
    for pat in ["metrics.json", "deim_n_ui_r2.pth", "deim_n_ui_r2.onnx", "deim_n_ui_r2_last.pth", "train_console.log"]:
        hits = list(session_dir.rglob(pat))
        if hits:
            shutil.copy2(hits[0], MODELS_R2 / pat)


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
    resume = RESUME_SLUG if (WORK / "kaggle_stage/resume_pkg/dataset-metadata.json").exists() else None
    sources = [DATASET_SLUG] + ([resume] if resume and resume != DATASET_SLUG else [])
    try:
        push_kernel(sources)
    except common.AccountTooNew:
        print("account too new; waiting for next retry tick", flush=True)
        return "account_too_new"
    text = kernel_status(KERNEL_SLUG)
    print("kernel", KERNEL_SLUG, "status:", text, flush=True)
    return text


def chain(poll_seconds=300, max_sessions=5):
    def complete(dest, session):
        metrics = {}
        mp = next(iter(dest.rglob("metrics.json")), None)
        if mp:
            metrics = json.loads(mp.read_text())
        if metrics.get("complete"):
            copy_final(dest)
            print("training complete, artifacts in", MODELS_R2, flush=True)
            return True
        if metrics.get("error"):
            print("session error:", metrics["error"], flush=True)
        return False

    def resume(dest, session):
        return stage_resume_dataset(dest, session) is not None

    def push():
        sources = [DATASET_SLUG, RESUME_SLUG]
        push_kernel(sources)

    return common.chain_sessions(KAGGLE, KERNEL_SLUG, poll_seconds, max_sessions, lambda s: MODELS_R2 / f"session_{s}", complete, resume, push)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["upload", "status", "wait", "run"])
    ap.add_argument("--poll", type=int, default=300)
    ap.add_argument("--max-sessions", type=int, default=5)
    ap.add_argument("--force-package", action="store_true")
    ap.add_argument("--force-dataset", action="store_true")
    args = ap.parse_args()
    if args.mode == "upload":
        upload_once(force_package=args.force_package, force_dataset=args.force_dataset)
    elif args.mode == "status":
        print(kernel_status(KERNEL_SLUG))
    elif args.mode == "wait":
        chain(poll_seconds=args.poll, max_sessions=args.max_sessions)
    elif args.mode == "run":
        result = upload_once(force_package=args.force_package, force_dataset=args.force_dataset)
        if result == "account_too_new":
            return 0
        subprocess.run(["systemctl", "--user", "disable", "--now", "lupa-kaggle-retry.timer"], check=False)
        rc = chain(poll_seconds=args.poll, max_sessions=args.max_sessions)
        if rc != 0:
            subprocess.run(["systemctl", "--user", "enable", "--now", "lupa-kaggle-retry.timer"], check=False)
        return rc
    return 0


if __name__ == "__main__":
    main()

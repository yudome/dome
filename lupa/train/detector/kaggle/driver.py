#!/usr/bin/env python3
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
DETECTOR = HERE.parent
WORK = Path.home() / ".local/share/lupa/train/detector"
STAGE = WORK / "kaggle_stage"
PKG = STAGE / "dataset_pkg"
KERNEL_STAGE = STAGE / "kernel"
RESUME_PKG = STAGE / "resume_pkg"
MODELS_R2 = Path.home() / ".local/share/lupa/models/detector/r2"
KAGGLE = str(Path(sys.executable).parent / "kaggle") if (Path(sys.executable).parent / "kaggle").exists() else (shutil.which("kaggle") or "kaggle")

BASE_META = json.loads((HERE / "kernel-metadata.json").read_text())
DATASET_META = json.loads((HERE / "dataset-metadata.json").read_text())
KERNEL_SLUG = BASE_META["id"]
DATASET_SLUG = DATASET_META["id"]
RESUME_SLUG = "yyyumeniku/lupa-detector-r2-resume"


def run(cmd, check=True, timeout=None, capture=True):
    print("+", " ".join(cmd), flush=True)
    p = subprocess.run(cmd, text=True, capture_output=capture, timeout=timeout)
    if capture:
        if p.stdout:
            print(p.stdout.strip(), flush=True)
        if p.stderr:
            print(p.stderr.strip(), file=sys.stderr, flush=True)
    if check and p.returncode != 0:
        raise RuntimeError(f"command failed ({p.returncode}): {' '.join(cmd)}")
    return p


def kaggle(*args, check=True, timeout=None, capture=True):
    return run([KAGGLE, *args], check=check, timeout=timeout, capture=capture)


def get_username():
    p = kaggle("config", "view", check=False)
    for line in (p.stdout or "").splitlines():
        m = re.match(r"- username:\s*(\S+)", line.strip())
        if m:
            return m.group(1)
    return BASE_META["id"].split("/")[0]


def package_dataset(force=False):
    pkg_script = HERE / "build_package.py"
    if force or not (PKG / "dataset-metadata.json").exists():
        run([sys.executable, str(pkg_script), "--out", str(PKG), "--work", str(WORK)], timeout=600)
    return PKG


def wait_dataset_ready(slug, timeout=1800):
    deadline = time.time() + timeout
    last = ""
    while time.time() < deadline:
        p = kaggle("datasets", "status", slug, "--format", "json", check=False)
        out = (p.stdout or "").strip()
        try:
            data = json.loads(out)
            status = str(data.get("status", "")).lower()
        except Exception:
            status = out.lower()
        if status != last:
            print("dataset status", slug, status or out, flush=True)
            last = status
        if "ready" in status or "complete" in status:
            return
        if "error" in status or "failed" in status:
            raise RuntimeError(f"dataset {slug} status {status}")
        time.sleep(20)


def upsert_dataset(pkg, message="update"):
    p = kaggle("datasets", "create", "-p", str(pkg), "--dir-mode", "zip", check=False, timeout=3600)
    if p.returncode != 0:
        text = ((p.stdout or "") + (p.stderr or "")).lower()
        if "exists" in text or "already" in text or "409" in text:
            kaggle("datasets", "version", "-p", str(pkg), "-m", message, "--dir-mode", "zip", timeout=3600)
        else:
            raise RuntimeError("dataset create failed")
    meta_file = pkg / "dataset-metadata.json"
    meta = json.loads(meta_file.read_text())
    wait_dataset_ready(meta["id"])


class AccountTooNew(Exception):
    pass


def make_notebook(src_path, out_path):
    src = Path(src_path).read_text()
    nb = {
        "cells": [{
            "cell_type": "code",
            "execution_count": None,
            "id": "lupa-train",
            "metadata": {},
            "outputs": [],
            "source": src.splitlines(True),
        }],
        "metadata": {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python", "version": "3"},
        },
        "nbformat": 4,
        "nbformat_minor": 5,
    }
    Path(out_path).write_text(json.dumps(nb))


def write_kernel_stage(dataset_sources):
    if KERNEL_STAGE.exists():
        shutil.rmtree(KERNEL_STAGE)
    KERNEL_STAGE.mkdir(parents=True)
    make_notebook(HERE / "train_deim_r2_kaggle.py", KERNEL_STAGE / BASE_META["code_file"])
    meta = dict(BASE_META)
    meta["dataset_sources"] = dataset_sources
    meta["kernel_sources"] = BASE_META.get("kernel_sources", [])
    (KERNEL_STAGE / "kernel-metadata.json").write_text(json.dumps(meta, indent=2))
    return KERNEL_STAGE


def push_kernel(dataset_sources, accelerator="NvidiaTeslaT4"):
    stage = write_kernel_stage(dataset_sources)
    p = kaggle("kernels", "push", "-p", str(stage), "--accelerator", accelerator, check=False, timeout=600)
    text = ((p.stdout or "") + (p.stderr or "")).lower()
    if p.returncode != 0 or "kernel push error" in text:
        if "too new" in text:
            print("Kaggle refused to start the run: account too new.", flush=True)
            raise AccountTooNew()
        raise RuntimeError("kernel push failed")
    return KERNEL_SLUG


def kernel_status(slug):
    p = kaggle("kernels", "status", slug, check=False)
    text = (p.stdout or "").strip()
    if p.stderr:
        text += " " + p.stderr.strip()
    return text


def status_is(text, word):
    return word in text.lower()


def download_output(slug, dest):
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    kaggle("kernels", "output", slug, "-p", str(dest), "-o", check=False, timeout=3600)
    return dest


def find_checkpoint(root, names):
    found = {}
    for p in root.rglob("*"):
        if p.is_file() and p.name in names and p.stat().st_size > 5_000_000:
            found[p.name] = p
    return found


def stage_resume_dataset(session_dir, session_num):
    leftovers = find_checkpoint(session_dir, {"deim_n_ui_r2_last.pth", "resume_last.pth", "last.pth"})
    bests = find_checkpoint(session_dir, {"deim_n_ui_r2.pth", "resume_best_stg1.pth", "best_stg1.pth"})
    if not leftovers:
        return None
    if RESUME_PKG.exists():
        shutil.rmtree(RESUME_PKG)
    (RESUME_PKG / "checkpoint").mkdir(parents=True)
    last_src = next(iter(leftovers.values()))
    shutil.copy2(last_src, RESUME_PKG / "checkpoint/last.pth")
    if bests:
        best_src = next(iter(bests.values()))
        shutil.copy2(best_src, RESUME_PKG / "checkpoint/best_stg1.pth")
    meta = {
        "title": "Lupa Detector R2 Resume",
        "id": RESUME_SLUG,
        "licenses": [{"name": "Apache-2.0"}],
        "description": f"Resume checkpoint from Lupa detector round 2, session {session_num}.",
    }
    (RESUME_PKG / "dataset-metadata.json").write_text(json.dumps(meta, indent=2))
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
    except AccountTooNew:
        print("account too new; waiting for next retry tick", flush=True)
        return "account_too_new"
    text = kernel_status(KERNEL_SLUG)
    print("kernel", KERNEL_SLUG, "status:", text, flush=True)
    return text


def chain(poll_seconds=300, max_sessions=5):
    username = get_username()
    for session in range(1, max_sessions + 1):
        print(f"=== session {session} ===", flush=True)
        while True:
            text = kernel_status(KERNEL_SLUG)
            print(time.strftime("%H:%M:%S"), text, flush=True)
            if status_is(text, "complete") or status_is(text, "error") or status_is(text, "cancel"):
                break
            time.sleep(poll_seconds)
        dest = MODELS_R2 / f"session_{session}"
        download_output(KERNEL_SLUG, dest)
        metrics = {}
        mp = next(iter(dest.rglob("metrics.json")), None)
        if mp:
            metrics = json.loads(mp.read_text())
        if metrics.get("complete"):
            copy_final(dest)
            print("training complete, artifacts in", MODELS_R2, flush=True)
            return 0
        if metrics.get("error"):
            print("session error:", metrics["error"], flush=True)
        resume = stage_resume_dataset(dest, session)
        if resume is None:
            print("no checkpoint found in session output; stopping", flush=True)
            return 1
        sources = [DATASET_SLUG, resume]
        push_kernel(sources)
    return 1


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
        chain(poll_seconds=args.poll, max_sessions=args.max_sessions)
    return 0


if __name__ == "__main__":
    main()

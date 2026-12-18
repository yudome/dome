#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path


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


def kaggle_cmd(kaggle_bin, *args, check=True, timeout=None, capture=True):
    return run([kaggle_bin, *args], check=check, timeout=timeout, capture=capture)


def get_username(kaggle_bin, fallback_id):
    p = kaggle_cmd(kaggle_bin, "config", "view", check=False)
    for line in (p.stdout or "").splitlines():
        m = re.match(r"- username:\s*(\S+)", line.strip())
        if m:
            return m.group(1)
    return fallback_id.split("/")[0]


def wait_dataset_ready(kaggle_bin, slug, timeout=1800):
    deadline = time.time() + timeout
    last = ""
    while time.time() < deadline:
        p = kaggle_cmd(kaggle_bin, "datasets", "status", slug, "--format", "json", check=False)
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


def upsert_dataset(kaggle_bin, pkg, message="update"):
    p = kaggle_cmd(kaggle_bin, "datasets", "create", "-p", str(pkg), "--dir-mode", "zip", check=False, timeout=3600)
    if p.returncode != 0:
        text = ((p.stdout or "") + (p.stderr or "")).lower()
        if "exists" in text or "already" in text or "409" in text:
            kaggle_cmd(kaggle_bin, "datasets", "version", "-p", str(pkg), "-m", message, "--dir-mode", "zip", timeout=3600)
        else:
            raise RuntimeError("dataset create failed")
    meta = json.loads((Path(pkg) / "dataset-metadata.json").read_text())
    wait_dataset_ready(kaggle_bin, meta["id"])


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


def write_kernel_stage(stage_dir, src_path, meta):
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    stage_dir.mkdir(parents=True)
    make_notebook(src_path, stage_dir / meta["code_file"])
    staged = dict(meta)
    staged["kernel_sources"] = meta.get("kernel_sources", [])
    (stage_dir / "kernel-metadata.json").write_text(json.dumps(staged, indent=2))
    return stage_dir


def push_kernel(kaggle_bin, stage_dir, slug, accelerator="NvidiaTeslaT4"):
    p = kaggle_cmd(kaggle_bin, "kernels", "push", "-p", str(stage_dir), "--accelerator", accelerator, check=False, timeout=600)
    text = ((p.stdout or "") + (p.stderr or "")).lower()
    if p.returncode != 0 or "kernel push error" in text:
        if "too new" in text:
            print("Kaggle refused to start the run: account too new.", flush=True)
            raise AccountTooNew()
        raise RuntimeError("kernel push failed")
    return slug


def kernel_status(kaggle_bin, slug):
    p = kaggle_cmd(kaggle_bin, "kernels", "status", slug, check=False)
    text = (p.stdout or "").strip()
    if p.stderr:
        text += " " + p.stderr.strip()
    return text


def status_is(text, word):
    return word in text.lower()


def wait_kernel_done(kaggle_bin, slug, poll_seconds=300):
    while True:
        text = kernel_status(kaggle_bin, slug)
        print(time.strftime("%H:%M:%S"), text, flush=True)
        if status_is(text, "complete") or status_is(text, "error") or status_is(text, "cancel"):
            return text
        time.sleep(poll_seconds)


def download_output(kaggle_bin, slug, dest):
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    kaggle_cmd(kaggle_bin, "kernels", "output", slug, "-p", str(dest), "-o", check=False, timeout=3600)
    return dest


def find_checkpoint(root, names, min_size=5_000_000):
    found = {}
    for p in Path(root).rglob("*"):
        if p.is_file() and p.name in names and p.stat().st_size > min_size:
            found[p.name] = p
    return found


def link_or_copy(src, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() or dest.is_symlink():
        dest.unlink()
    try:
        os.link(src, dest)
    except OSError:
        shutil.copy2(src, dest)


def copy_tree(src, dest, ignore_dirs=(), ignore_files=()):
    for p in Path(src).rglob("*"):
        rel = p.relative_to(src)
        if any(part in ignore_dirs for part in rel.parts):
            continue
        if p.is_dir():
            continue
        if p.name in ignore_files or p.suffix == ".pyc":
            continue
        target = Path(dest) / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        link_or_copy(p, target)


def build_resume_pkg(pkg_dir, meta, files):
    if pkg_dir.exists():
        shutil.rmtree(pkg_dir)
    (pkg_dir / "checkpoint").mkdir(parents=True)
    for src, rel in files:
        dst = pkg_dir / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
    (pkg_dir / "dataset-metadata.json").write_text(json.dumps(meta, indent=2))


def chain_sessions(kaggle_bin, slug, poll_seconds, max_sessions, session_dir, complete, resume, push):
    for session in range(1, max_sessions + 1):
        print(f"=== session {session} ===", flush=True)
        wait_kernel_done(kaggle_bin, slug, poll_seconds)
        dest = session_dir(session)
        download_output(kaggle_bin, slug, dest)
        if complete(dest, session):
            return 0
        if not resume(dest, session):
            print("no checkpoint found in session output; stopping", flush=True)
            return 1
        push()
    return 1


def package_dataset(pkg_dir, meta, entries, notice=""):
    if pkg_dir.exists():
        shutil.rmtree(pkg_dir)
    pkg_dir.mkdir(parents=True)
    (pkg_dir / "dataset-metadata.json").write_text(json.dumps(meta, indent=2))
    count = 0
    total = 0
    for src, rel in entries:
        src = Path(src)
        if src.is_dir():
            copy_tree(src, pkg_dir / rel)
            for p in (pkg_dir / rel).rglob("*"):
                if p.is_file():
                    count += 1
                    total += p.stat().st_size
        else:
            link_or_copy(src, pkg_dir / rel)
            count += 1
            total += src.stat().st_size
    if notice:
        (pkg_dir / "NOTICE.txt").write_text(notice)
    print(f"packaged {count} files -> {pkg_dir} ({total / 1e6:.1f} MB)", flush=True)
    return pkg_dir

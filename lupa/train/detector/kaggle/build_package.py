#!/usr/bin/env python3
import argparse
import json
import os
import shutil
from pathlib import Path

HERE = Path(__file__).resolve().parent
DETECTOR = HERE.parent
WORK_DEFAULT = Path.home() / ".local/share/lupa/train/detector"


def link_or_copy(src, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() or dest.is_symlink():
        dest.unlink()
    try:
        os.link(src, dest)
    except OSError:
        shutil.copy2(src, dest)


def copy_tree(src, dest, ignore_dirs=(), ignore_files=()):
    for p in src.rglob("*"):
        rel = p.relative_to(src)
        if any(part in ignore_dirs for part in rel.parts):
            continue
        if p.is_dir():
            continue
        if p.name in ignore_files or p.suffix == ".pyc":
            continue
        target = dest / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        link_or_copy(p, target)


def build(pkg_dir, work):
    if pkg_dir.exists():
        shutil.rmtree(pkg_dir)
    pkg_dir.mkdir(parents=True)
    meta = json.loads((HERE / "dataset-metadata.json").read_text())
    (pkg_dir / "dataset-metadata.json").write_text(json.dumps(meta, indent=2))
    dataset_src = work / "data/dataset_r2"
    ds_dst = pkg_dir / "dataset"
    count = 0
    for p in dataset_src.rglob("*"):
        if p.is_file():
            link_or_copy(p, ds_dst / p.relative_to(dataset_src))
            count += 1
    code_dst = pkg_dir / "code"
    copy_tree(work / "DEIM", code_dst / "DEIM", ignore_dirs={".git", "__pycache__", "output"}, ignore_files={".DS_Store"})
    copy_tree(work / "D-FINE", code_dst / "D-FINE", ignore_dirs={".git", "__pycache__", "output"}, ignore_files={".DS_Store"})
    det_dst = code_dst / "detector"
    det_dst.mkdir(parents=True, exist_ok=True)
    for name in [
        "train_deim.py", "train_dfine.py", "eval_detector.py", "export_onnx.py", "bench_onnx.py",
        "prepare_dataset.py", "fetch_os_atlas.py", "requirements.txt", "deim_n_ui_r2.yml",
        "dfine_n_ui_r2.yml", "dfine_s_ui_r2.yml", "deim_s_ui_r2.yml", "dfine_n_ui.yml",
        "dfine_n_ui_stage2.yml", "train.sh",
    ]:
        src = DETECTOR / name
        if src.exists():
            link_or_copy(src, det_dst / name)
    weights_dst = pkg_dir / "weights"
    weights_dst.mkdir(parents=True)
    for name in ["deim_n_coco.pth", "dfine_n_coco.pth"]:
        link_or_copy(work / name, weights_dst / name)
    prov = Path.home() / ".local/share/lupa/models/detector/PROVENANCE.md"
    if prov.exists():
        shutil.copy2(prov, pkg_dir / "PROVENANCE.md")
    notice = (
        "Lupa Detector R2 Data package\n"
        "Contains only public datasets, public model code/weights, and own synthetic VM AT-SPI screenshots.\n"
        "No personal/user data is included.\n"
        "Licences: YashJain/UI-Elements-Detection-Dataset Apache-2.0; OS-Atlas-data Apache-2.0; "
        "OmniAct MIT; D-FINE Apache-2.0; DEIM Apache-2.0.\n"
        "Private Kaggle dataset; do not publish.\n"
    )
    (pkg_dir / "NOTICE.txt").write_text(notice)
    print(f"packaged {count} dataset files -> {pkg_dir} ({sum(p.stat().st_size for p in pkg_dir.rglob('*') if p.is_file()) / 1e6:.1f} MB)")
    return pkg_dir


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(WORK_DEFAULT / "kaggle_stage/dataset_pkg"))
    ap.add_argument("--work", default=str(WORK_DEFAULT))
    args = ap.parse_args()
    build(Path(args.out), Path(args.work))


if __name__ == "__main__":
    main()

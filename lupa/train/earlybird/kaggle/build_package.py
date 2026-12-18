#!/usr/bin/env python3
import argparse
import json
import os
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CODE = HERE.parent
sys.path.insert(0, str(HERE.parents[1] / "kaggle"))
sys.path.insert(0, str(HERE.parents[1]))
import paths
from common import link_or_copy, package_dataset

DATA_ROOT = paths.data()
WORK = DATA_ROOT / "train/earlybird"
STAGE = WORK / "kaggle_stage"
PKG = STAGE / "dataset_pkg"
DATA = WORK / "data"

SYNTH = [
    "kokoro_train", "kokoro_train_aug", "piper_train", "piper_train_aug",
    "targeted_kokoro_train", "targeted_kokoro_aug", "targeted_piper_train", "targeted_piper_aug",
    "targeted2_kokoro_train", "targeted2_kokoro_aug", "targeted2_piper_train", "targeted2_piper_aug",
    "targeted3_kokoro_train", "targeted3_kokoro_aug", "targeted3_piper_train", "targeted3_piper_aug",
]
GEN = ["gen_kokoro_train", "gen_kokoro_aug"]
R5 = ["targeted4_kokoro_train", "targeted4_kokoro_aug"]
HELDOUT = ["lupa_cmd_test", "lupa_cmd_test_noisy", "lupa_cmd_test_piper", "libri_test_clean", "libri_test_other"]
LIBRI = [
    "libri_train_clean_a", "libri_train_clean_b", "libri_train_clean_c", "libri_train_clean_d", "libri_train_clean_e",
    "libri_train_other_a", "libri_train_other_b", "libri_train_other_c", "libri_train_other_d",
    "libri_train_other_e", "libri_train_other_f", "libri_train_other_g",
]


def stage_libri_manifests():
    out = STAGE / "libri"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    total = 0
    for name in LIBRI:
        src = DATA / name / "manifest.jsonl"
        dst = out / f"{name}.jsonl"
        with open(src) as f, open(dst, "w") as g:
            for line in f:
                if not line.strip():
                    continue
                r = json.loads(line)
                slim = {k: r[k] for k in ("id", "text", "voice", "dur", "words") if k in r}
                g.write(json.dumps(slim) + "\n")
                total += 1
    print(f"staged {total} libri manifest rows -> {out}", flush=True)
    return out


def build(pkg_dir=PKG):
    meta = json.loads((HERE / "dataset-metadata.json").read_text())
    libri_dir = stage_libri_manifests()
    entries = []
    for name in SYNTH:
        entries.append((DATA / name, f"data/{name}"))
    for name in GEN:
        entries.append((WORK / "data_r3" / name, f"data/{name}"))
    for name in R5:
        entries.append((WORK / "data_r5" / name, f"data/{name}"))
    entries.append((DATA / "internal_dev", "data/internal_dev"))
    entries.append((DATA / "split.json", "data/split.json"))
    for name in HELDOUT:
        entries.append((DATA / name, f"heldout/{name}"))
    entries.append((libri_dir, "libri"))
    entries.append((WORK / "runs/fw_stage8/step500", "init"))
    entries.append((WORK / "foreword_pt", "stock"))
    entries.append((CODE / "train.py", "code/train.py"))
    entries.append((CODE / "lib.py", "code/lib.py"))
    entries.append((CODE / "requirements.txt", "code/requirements.txt"))
    notice = (
        "Lupa Foreword retraining data package\n"
        "Synthetic command audio: Kokoro-0.9.4 (Apache-2.0), Piper (MIT).\n"
        "LibriSpeech alignment manifests: derived from public LibriSpeech (CC BY 4.0); audio is attached\n"
        "from public Kaggle LibriSpeech datasets instead of being uploaded.\n"
        "Held-out evaluation lists/sets: synthetic command audio and public LibriSpeech.\n"
        "Weights: stock Foreword (MIT) and own fine-tuned stage8 checkpoint.\n"
        "No personal or user data is included.\n"
        "Private Kaggle dataset; do not publish.\n"
    )
    return package_dataset(pkg_dir, meta, entries, notice=notice)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(PKG))
    args = ap.parse_args()
    build(Path(args.out))


if __name__ == "__main__":
    main()

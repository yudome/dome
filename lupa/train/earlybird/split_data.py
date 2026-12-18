#!/usr/bin/env python3
import argparse
import collections
import json
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))
import paths
from lib import norm

WORK = paths.train() / "earlybird"
DATA = WORK / "data"
PAIRS = [
    (DATA / "kokoro_train", DATA / "kokoro_train_aug"),
    (DATA / "piper_train", DATA / "piper_train_aug"),
    (DATA / "targeted_kokoro_train", DATA / "targeted_kokoro_aug"),
    (DATA / "targeted_piper_train", DATA / "targeted_piper_aug"),
    (DATA / "targeted2_kokoro_train", DATA / "targeted2_kokoro_aug"),
    (DATA / "targeted2_piper_train", DATA / "targeted2_piper_aug"),
    (DATA / "targeted3_kokoro_train", DATA / "targeted3_kokoro_aug"),
    (DATA / "targeted3_piper_train", DATA / "targeted3_piper_aug"),
    (WORK / "data_r3/gen_kokoro_train", WORK / "data_r3/gen_kokoro_aug"),
]
QUOTAS = {"kokoro": 500, "piper": 400, "gen": 600}


def family(voice):
    if voice.startswith("mix:"):
        return "gen"
    if ":" in voice:
        return "piper"
    return "kokoro"


def load_rows(d):
    return [json.loads(l) for l in open(d / "manifest.jsonl") if l.strip()]


def build():
    groups = {}
    for clean, _ in PAIRS:
        for r in load_rows(clean):
            key = (clean.name, r["id"])
            groups[key] = {"dir": clean.name, "id": r["id"], "text": norm(r["text"]), "voice": r["voice"]}
    by_voice = collections.defaultdict(list)
    by_text = collections.defaultdict(set)
    for key, g in groups.items():
        by_voice[g["voice"]].append(key)
        by_text[g["text"]].add(g["voice"])
    selected = set()
    dev_texts = set()
    for fam, quota in QUOTAS.items():
        dev = 0
        while dev < quota:
            best = None
            best_score = None
            for v in sorted(by_voice):
                if v in selected or family(v) != fam:
                    continue
                texts = {groups[k]["text"] for k in by_voice[v]}
                new = texts - dev_texts
                inc = sum(sum(1 for u in by_text[t] if u not in selected and u != v) for t in new)
                score = ((inc + 1) / len(by_voice[v]), v)
                if best_score is None or score < best_score:
                    best_score = score
                    best = v
            if best is None:
                break
            texts = {groups[k]["text"] for k in by_voice[best]}
            selected.add(best)
            dev_texts |= texts
            dev += len(by_voice[best])
    dev_ids = {d.name: set() for d, _ in PAIRS}
    train_ids = {d.name: set() for d, _ in PAIRS}
    drop_ids = {d.name: set() for d, _ in PAIRS}
    for key, g in groups.items():
        if g["voice"] in selected:
            dev_ids[g["dir"]].add(g["id"])
        elif g["text"] in dev_texts:
            drop_ids[g["dir"]].add(g["id"])
        else:
            train_ids[g["dir"]].add(g["id"])
    return selected, dev_texts, dev_ids, train_ids, drop_ids


def verify():
    dev_rows = load_rows(DATA / "internal_dev")
    train_rows = []
    train_bases = set()
    for clean, aug in PAIRS:
        for r in load_rows(clean):
            train_rows.append(r)
            train_bases.add((clean.name, r["id"]))
        if (aug / "manifest.jsonl").exists():
            for r in load_rows(aug):
                train_rows.append(r)
                train_bases.add((clean.name, r["clean_id"]))
    dev_bases = {(r["source_dir"], r["id"].split("__", 1)[1]) for r in dev_rows}
    dev_voices = {r["voice"] for r in dev_rows}
    train_voices = {r["voice"] for r in train_rows}
    dev_texts = {norm(r["text"]) for r in dev_rows}
    train_texts = {norm(r["text"]) for r in train_rows}
    voice_overlap = len(dev_voices & train_voices)
    text_overlap = len(dev_texts & train_texts)
    base_overlap = len(dev_bases & train_bases)
    print(
        json.dumps(
            {
                "dev_rows": len(dev_rows),
                "train_rows": len(train_rows),
                "dev_voices": len(dev_voices),
                "train_voices": len(train_voices),
                "dev_texts": len(dev_texts),
                "voice_overlap": voice_overlap,
                "text_overlap": text_overlap,
                "group_overlap": base_overlap,
            },
            indent=1,
        )
    )
    assert voice_overlap == 0
    assert text_overlap == 0
    assert base_overlap == 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--verify", action="store_true")
    a = ap.parse_args()
    if a.verify:
        verify()
        return
    selected, dev_texts, dev_ids, train_ids, drop_ids = build()
    dev_dir = DATA / "internal_dev"
    if dev_dir.exists():
        shutil.rmtree(dev_dir)
    (dev_dir / "audio").mkdir(parents=True)
    dev_manifest = []
    split = {"quota": QUOTAS, "dev_voices": sorted(selected), "dirs": {}}
    for clean, _ in PAIRS:
        rows = load_rows(clean)
        by_id = {r["id"]: r for r in rows}
        for i, rid in enumerate(sorted(dev_ids[clean.name])):
            r = dict(by_id[rid])
            uid = f"{clean.name}__{rid}"
            r["id"] = uid
            r["audio"] = f"audio/{uid}.wav"
            r["source_dir"] = clean.name
            dev_manifest.append(r)
            shutil.copy2(clean / by_id[rid]["audio"], dev_dir / r["audio"])
        train_rows = [r for r in rows if r["id"] in train_ids[clean.name]]
        with open(clean / "manifest.jsonl", "w") as f:
            for r in train_rows:
                f.write(json.dumps(r) + "\n")
        split["dirs"][clean.name] = {
            "dev": sorted(dev_ids[clean.name]),
            "drop": sorted(drop_ids[clean.name]),
            "dev_n": len(dev_ids[clean.name]),
            "train_n": len(train_ids[clean.name]),
            "drop_n": len(drop_ids[clean.name]),
        }
    with open(dev_dir / "manifest.jsonl", "w") as f:
        for r in dev_manifest:
            f.write(json.dumps(r) + "\n")
    (DATA / "split.json").write_text(json.dumps(split, indent=1) + "\n")
    print(f"dev {len(dev_manifest)}")
    for name, s in split["dirs"].items():
        print(name, "dev", s["dev_n"], "train", s["train_n"], "drop", s["drop_n"])


if __name__ == "__main__":
    main()

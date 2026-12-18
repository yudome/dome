#!/usr/bin/env python3
import json
import sys
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DETECTOR_ROOT = Path(__file__).resolve().parent
GEMMA_ROOT = DETECTOR_ROOT.parent / "gemma"
sys.path.insert(0, str(GEMMA_ROOT))
from curate_round3 import fingerprint, rows


def hash_one(path):
    try:
        return str(path), fingerprint(path)
    except Exception as exc:
        return str(path), None


def hamming_matrix(a, b):
    a = a.astype(np.uint64)
    b = b.astype(np.uint64)
    out = np.empty((len(a), len(b)), dtype=np.uint8)
    step = 256
    for i in range(0, len(a), step):
        x = a[i:i + step, None]
        y = b[None, :]
        z = x ^ y
        out[i:i + step] = sum(((z >> np.uint64(k)) & np.uint64(1)).astype(np.uint8) for k in range(64))
    return out


def main():
    data_root = paths.data() / "train/detector/data/dataset_r2"
    eval_hashes = paths.data() / "train/gemma/data/grounding_round3/hashes.jsonl"
    refs = []
    for r in rows(eval_hashes):
        if r[0].startswith("eval/"):
            refs.append(r)
    print(f"eval reference images: {len(refs)}")
    ref_d = np.array([r[2] for r in refs], dtype=np.uint64)
    ref_p = np.array([r[3] for r in refs], dtype=np.uint64)
    ref_paths = [r[0] for r in refs]
    report = {}
    for split in ["train", "val", "test"]:
        img_dir = data_root / split / "images"
        files = sorted(img_dir.glob("*.png"))
        with ProcessPoolExecutor(4) as pool:
            results = list(pool.map(hash_one, files, chunksize=16))
        hashed = [(p, h) for p, h in results if h is not None]
        print(split, "hashed", len(hashed), "of", len(files))
        det_d = np.array([h[1] for _, h in hashed], dtype=np.uint64)
        det_p = np.array([h[2] for _, h in hashed], dtype=np.uint64)
        md = hamming_matrix(det_d, ref_d)
        mp = hamming_matrix(det_p, ref_p)
        ref_sha = {r[1]: i for i, r in enumerate(refs)}
        matches = []
        for i, (p, h) in enumerate(hashed):
            js = np.where((md[i] <= 6) | (mp[i] <= 6))[0]
            if len(js):
                for j in js:
                    matches.append({
                        "detector": p,
                        "detector_source": Path(p).name.split("_")[0],
                        "eval": ref_paths[j],
                        "eval_suite": ref_paths[j].split("/")[1],
                        "dhash": int(md[i, j]),
                        "phash": int(mp[i, j]),
                        "both": bool(md[i, j] <= 6 and mp[i, j] <= 6),
                        "exact": bool(h[0] == refs[j][1]),
                    })
        unique = {}
        for m in matches:
            key = Path(m["detector"]).name
            base = key
            if "_aug" in base:
                base = base[:base.rindex("_aug")] + ".png"
            m["base"] = base
            unique.setdefault((base, m["eval"]), m)
        matched_bases = {m["base"] for m in unique.values()}
        matched_by_source = Counter(m["detector_source"] for m in unique.values())
        by_split = Counter(m["eval_suite"] for m in unique.values())
        by_source = Counter(m["detector_source"] for m in unique.values())
        both_pairs = sum(1 for m in unique.values() if m["both"])
        exact_pairs = sum(1 for m in unique.values() if m["exact"])
        base_sources = Counter(Path(b).name.split("_")[0] for b in matched_bases)
        print(split, "images", len(files), "matched_bases", len(matched_bases), "matches", len(matches), "unique_pairs", len(unique), "both_pairs", both_pairs, "exact_pairs", exact_pairs, "suites", dict(by_split), "base_sources", dict(base_sources))
        for m in list(unique.values())[:3]:
            print(" ", m)
        report[split] = {
            "images": len(files),
            "hashed": len(hashed),
            "matched_bases": len(matched_bases),
            "matched_bases_by_source": dict(base_sources),
            "matches_raw": len(matches),
            "unique_pairs": len(unique),
            "both_hash_unique_pairs": both_pairs,
            "exact_unique_pairs": exact_pairs,
            "by_suite": dict(by_split),
            "by_source": dict(by_source),
            "examples": list(unique.values())[:10],
        }
    out = paths.data() / "models/detector/r2/eval_overlap.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2))
    print("wrote", out)


if __name__ == "__main__":
    main()

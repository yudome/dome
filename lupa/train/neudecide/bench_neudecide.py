import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

ROOT = paths.train() / "neudecide"
sys.path.insert(0, str(ROOT / "code"))
from neudecide import NeuDecide

CONFIGS = {
    "cpu1": (["CPUExecutionProvider"], 1),
    "cpu4": (["CPUExecutionProvider"], 4),
    "cuda": (["CUDAExecutionProvider", "CPUExecutionProvider"], None),
}


def save(path, obj):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(obj))
    tmp.replace(path)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("config", choices=sorted(CONFIGS))
    ap.add_argument("--fresh", action="store_true")
    ap.add_argument("--conditions", default="clean,snr20,snr10")
    ap.add_argument("--cmd-stride", type=int, default=1)
    args = ap.parse_args()
    providers, threads = CONFIGS[args.config]
    manifest = json.loads((ROOT / "manifest.json").read_text())
    conditions = args.conditions.split(",")
    selected = []
    cmd_i = 0
    for it in manifest["items"]:
        if it["kind"] == "command":
            if cmd_i % args.cmd_stride == 0:
                selected.append(it)
            cmd_i += 1
        else:
            selected.append(it)
    tools = json.loads((Path(__file__).parent / "tools.json").read_text())
    out_path = ROOT / "out" / f"neudecide_{args.config}.json"
    progress_path = ROOT / "out" / f"neudecide_{args.config}.progress.json"
    done = {}
    meta = None
    if progress_path.exists() and not args.fresh:
        prev = json.loads(progress_path.read_text())
        meta = prev.get("meta")
        for r in prev.get("results", []):
            done[(r["id"], r["condition"])] = r
    if meta is None:
        t0 = time.perf_counter()
        model = NeuDecide(str(ROOT / "model"), threads=threads, providers=providers)
        load_s = time.perf_counter() - t0
        actual_providers = model.audio_encoder.get_providers()
        wav0, sr0 = sf.read(ROOT / "audio/cmd000_clean.wav", dtype="float32")
        assert sr0 == 16000 and wav0.ndim == 1
        warmup_ms = []
        for _ in range(3):
            t = time.perf_counter()
            model.generate(wav0, tools)
            warmup_ms.append(round((time.perf_counter() - t) * 1000.0, 3))
        meta = {
            "config": args.config,
            "providers_requested": providers,
            "providers_actual": actual_providers,
            "threads": threads,
            "load_s": round(load_s, 3),
            "warmup_ms": warmup_ms,
            "conditions": conditions,
            "cmd_stride": args.cmd_stride,
            "n_selected_items": len(selected),
        }
    else:
        model = NeuDecide(str(ROOT / "model"), threads=threads, providers=providers)
    results = list(done.values())
    total = len(selected) * len(conditions)
    print(args.config, "resume", len(results), "/", total, flush=True)
    count = len(results)
    for it in selected:
        for cond in conditions:
            key = (it["id"], cond)
            if key in done:
                continue
            path = ROOT / it["files"][cond]
            wav, sr = sf.read(path, dtype="float32")
            if wav.ndim == 2:
                wav = wav.mean(axis=1)
            wav = np.ascontiguousarray(wav, dtype=np.float32)
            pred = None
            err = None
            t = time.perf_counter()
            try:
                pred = model.generate(wav, tools)
            except Exception as e:
                err = f"{type(e).__name__}: {e}"
            dt_ms = (time.perf_counter() - t) * 1000.0
            row = {
                "id": it["id"],
                "kind": it["kind"],
                "condition": cond,
                "text": it["text"],
                "expected": it["expected"],
                "pred": pred,
                "latency_ms": round(dt_ms, 3),
                "error": err,
                "duration_s": round(len(wav) / sr, 3),
            }
            results.append(row)
            done[key] = row
            count += 1
            if count % 10 == 0:
                save(progress_path, {"meta": meta, "results": results})
                print(args.config, count, "/", total, "last_ms", row["latency_ms"], flush=True)
    out = dict(meta)
    out["results"] = results
    save(out_path, out)
    print("wrote", out_path, "n", len(results), flush=True)


if __name__ == "__main__":
    main()

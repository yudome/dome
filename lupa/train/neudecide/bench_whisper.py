import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf
from faster_whisper import WhisperModel

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

ROOT = paths.train() / "neudecide"
sys.path.insert(0, str(Path(__file__).parent))
import lupa_matcher


def save(path, obj):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(obj))
    tmp.replace(path)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--fresh", action="store_true")
    ap.add_argument("--conditions", default="clean,snr20,snr10")
    ap.add_argument("--cmd-stride", type=int, default=1)
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--shard", default="0/1")
    args = ap.parse_args()
    sidx, snum = [int(x) for x in args.shard.split("/")]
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
    total_selected = len(selected)
    selected = [it for i, it in enumerate(selected) if i % snum == sidx]
    suffix = "" if snum == 1 else f"_shard{sidx}"
    out_path = ROOT / "out" / f"whisper{suffix}.json"
    progress_path = ROOT / "out" / f"whisper{suffix}.progress.json"
    done = {}
    meta = None
    if progress_path.exists() and not args.fresh:
        prev = json.loads(progress_path.read_text())
        meta = prev.get("meta")
        for r in prev.get("results", []):
            done[(r["id"], r["condition"])] = r
    t0 = time.perf_counter()
    model = WhisperModel("base.en", device="cpu", compute_type="int8", cpu_threads=args.threads, download_root=str(ROOT / "cache"))
    load_s = time.perf_counter() - t0
    if meta is None:
        meta = {
            "model": f"faster-whisper base.en int8 cpu_threads={args.threads} beam_size=1",
            "load_s": round(load_s, 3),
            "conditions": conditions,
            "cmd_stride": args.cmd_stride,
            "n_selected_items": total_selected,
            "shard": args.shard,
        }
    results = list(done.values())
    total = len(selected) * len(conditions)
    print("whisper resume", len(results), "/", total, flush=True)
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
            err = None
            transcript = ""
            t = time.perf_counter()
            try:
                segments, info = model.transcribe(wav, language="en", beam_size=1, vad_filter=False, without_timestamps=True)
                transcript = "".join(s.text for s in segments).strip()
                pred = lupa_matcher.match(transcript)
            except Exception as e:
                err = f"{type(e).__name__}: {e}"
                pred = None
            dt_ms = (time.perf_counter() - t) * 1000.0
            row = {
                "id": it["id"],
                "kind": it["kind"],
                "condition": cond,
                "text": it["text"],
                "expected": it["expected"],
                "transcript": transcript,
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
                print("whisper", count, "/", total, "last_ms", row["latency_ms"], flush=True)
    out = dict(meta)
    out["results"] = results
    save(out_path, out)
    print("wrote", out_path, "n", len(results), flush=True)


if __name__ == "__main__":
    main()

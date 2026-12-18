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
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("config", choices=sorted(CONFIGS))
    args = ap.parse_args()
    providers, threads = CONFIGS[args.config]
    manifest = json.loads((ROOT / "manifest.json").read_text())
    tools = json.loads((Path(__file__).parent / "tools.json").read_text())
    cmds = [it for it in manifest["items"] if it["kind"] == "command"][::10]
    model = NeuDecide(str(ROOT / "model"), threads=threads, providers=providers)
    wav0, sr0 = sf.read(ROOT / cmds[0]["files"]["clean"], dtype="float32")
    model.generate(wav0, tools)
    rows = []
    for it in cmds:
        wav, sr = sf.read(ROOT / it["files"]["clean"], dtype="float32")
        wav = np.ascontiguousarray(wav, dtype=np.float32)
        t = time.perf_counter()
        pred = model.generate(wav, tools)
        dt_ms = (time.perf_counter() - t) * 1000.0
        rows.append({
            "id": it["id"],
            "kind": "command",
            "condition": "clean",
            "text": it["text"],
            "expected": it["expected"],
            "pred": pred,
            "latency_ms": round(dt_ms, 3),
            "error": None,
        })
    out = {"config": args.config, "providers_actual": model.audio_encoder.get_providers(), "threads": threads, "results": rows}
    (ROOT / "out" / f"neudecide_{args.config}_latency.json").write_text(json.dumps(out))
    lat = sorted(r["latency_ms"] for r in rows)
    print(args.config, "seq latency n", len(lat), "p50", round(np.percentile(lat, 50), 1), "p99", round(np.percentile(lat, 99), 1), flush=True)
    exact = sum(1 for r in rows if r["pred"] == [r["expected"]])
    tool = sum(1 for r in rows if len(r["pred"] or []) == 1 and r["pred"][0].get("name") == r["expected"]["name"])
    print("accuracy n", len(rows), "tool", tool, "exact", exact, flush=True)


if __name__ == "__main__":
    main()

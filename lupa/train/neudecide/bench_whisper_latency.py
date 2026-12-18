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


def main():
    manifest = json.loads((ROOT / "manifest.json").read_text())
    cmds = [it for it in manifest["items"] if it["kind"] == "command"][::10]
    model = WhisperModel("base.en", device="cpu", compute_type="int8", cpu_threads=4, download_root=str(ROOT / "cache"))
    wav0, sr0 = sf.read(ROOT / cmds[0]["files"]["clean"], dtype="float32")
    list(model.transcribe(wav0, language="en", beam_size=1, vad_filter=False, without_timestamps=True)[0])
    rows = []
    for it in cmds:
        wav, sr = sf.read(ROOT / it["files"]["clean"], dtype="float32")
        wav = np.ascontiguousarray(wav, dtype=np.float32)
        t = time.perf_counter()
        segments, info = model.transcribe(wav, language="en", beam_size=1, vad_filter=False, without_timestamps=True)
        transcript = "".join(s.text for s in segments).strip()
        pred = lupa_matcher.match(transcript)
        dt_ms = (time.perf_counter() - t) * 1000.0
        rows.append({
            "id": it["id"],
            "kind": "command",
            "condition": "clean",
            "text": it["text"],
            "expected": it["expected"],
            "transcript": transcript,
            "pred": pred,
            "latency_ms": round(dt_ms, 3),
        })
    out = {"model": "faster-whisper base.en int8 cpu_threads=4 beam_size=1 without_timestamps", "results": rows}
    (ROOT / "out" / "whisper_latency.json").write_text(json.dumps(out))
    lat = sorted(r["latency_ms"] for r in rows)
    print("whisper seq latency n", len(lat), "p50", round(np.percentile(lat, 50), 1), "p99", round(np.percentile(lat, 99), 1), flush=True)


if __name__ == "__main__":
    main()

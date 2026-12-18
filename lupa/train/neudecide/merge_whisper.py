import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

ROOT = paths.train() / "neudecide"
OUT = ROOT / "out"


def main():
    rows = []
    meta = None
    for i in range(4):
        d = json.loads((OUT / f"whisper_shard{i}.json").read_text())
        if meta is None:
            meta = d
        rows.extend(d["results"])
    out = {
        "model": "faster-whisper base.en int8 cpu_threads=2 beam_size=1 without_timestamps (4 parallel shards for accuracy; latency from whisper_latency.json)",
        "load_s": meta.get("load_s"),
        "conditions": meta.get("conditions"),
        "cmd_stride": meta.get("cmd_stride"),
        "n_selected_items": meta.get("n_selected_items"),
        "results": rows,
    }
    (OUT / "whisper.json").write_text(json.dumps(out))
    print("merged", len(rows), "rows")


if __name__ == "__main__":
    main()

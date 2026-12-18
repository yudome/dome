import json
import os
import sys
from pathlib import Path

out = Path(sys.argv[1])
LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
bench = LUPA_DATA / "bench" / "gemma"
summary = {}


def load(path):
    p = out / path
    if not p.exists():
        return None
    return json.loads(p.read_text())


def ground_row(name, data):
    if not data:
        return None
    return {"n": data.get("n"), "correct": data.get("correct"), "accuracy": data.get("accuracy"), "by_platform": data.get("by_platform")}


actions_bench = load("actions_bench.json")
actions_heldout = load("actions_heldout.json")
ground_bench = load("grounding_bench100.json")
ground_heldout = load("grounding_heldout.json")
for p in ("desktop", "mobile", "web"):
    g = load(f"grounding_heldout_{p}.json")
    if g:
        ground_heldout = ground_heldout or {}
        summary[f"grounding_heldout_{p}"] = ground_row(p, g)
uivenus = None
for cand in [bench / "results" / "ground_uivenus_100.json"]:
    if cand.exists():
        d = json.loads(cand.read_text())
        uivenus = {"n": d.get("n"), "correct": d.get("correct"), "accuracy": d.get("accuracy"), "by_platform": d.get("by_platform")}
summary["actions_bench"] = {"correct": actions_bench.get("correct"), "n_tasks": actions_bench.get("n_tasks"), "accuracy": actions_bench.get("accuracy"), "per_action": actions_bench.get("per_action")} if actions_bench else None
summary["actions_heldout"] = {"correct": actions_heldout.get("correct"), "n_tasks": actions_heldout.get("n_tasks"), "accuracy": actions_heldout.get("accuracy"), "per_action": actions_heldout.get("per_action")} if actions_heldout else None
summary["grounding_bench100"] = ground_row("bench100", ground_bench)
summary["grounding_heldout"] = ground_row("heldout", ground_heldout)
summary["uivenus_bench100"] = uivenus
(out / "summary.json").write_text(json.dumps(summary, indent=2))
print(json.dumps({k: v for k, v in summary.items() if not k.startswith("grounding_heldout_")}, indent=2))
if ground_bench and uivenus and uivenus.get("accuracy") is not None:
    print(f"grounding bench100: finetuned={ground_bench.get('accuracy'):.3f} vs UI-Venus-1.5-2B={uivenus.get('accuracy'):.3f}")

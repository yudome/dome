import json
import re
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

ROOT = paths.train() / "neudecide"
OUT = ROOT / "out"


def calls(pred):
    if pred is None:
        return []
    if isinstance(pred, dict):
        return [pred]
    if isinstance(pred, list):
        return pred
    return []


def pcts(vals):
    if not vals:
        return None
    a = np.asarray(vals, dtype=float)
    return {
        "n": len(a),
        "p50": round(float(np.percentile(a, 50)), 1),
        "p90": round(float(np.percentile(a, 90)), 1),
        "p99": round(float(np.percentile(a, 99)), 1),
        "mean": round(float(a.mean()), 1),
        "max": round(float(a.max()), 1),
    }


def wer(ref, hyp):
    def norm(s):
        return re.sub(r"[^a-z0-9 ]+", "", s.lower()).split()
    r, h = norm(ref), norm(hyp)
    dp = list(range(len(h) + 1))
    for i, x in enumerate(r, 1):
        nd = [i] + [0] * len(h)
        for j, y in enumerate(h, 1):
            nd[j] = min(dp[j] + 1, nd[j - 1] + 1, dp[j - 1] + (x != y))
        dp = nd
    return dp[-1], len(r)


def summarize_run(label, data):
    res = data["results"]
    conds = sorted(set(r["condition"] for r in res), key=lambda c: ["clean", "snr20", "snr10"].index(c))
    summary = {"label": label, "conditions": {}, "by_tool": {}, "latency_subset_all_cmds": None}
    for cond in conds:
        rows = [r for r in res if r["condition"] == cond]
        cmds = [r for r in rows if r["kind"] == "command"]
        ns = [r for r in rows if r["kind"] == "neg_speech"]
        nn = [r for r in rows if r["kind"] == "neg_noise"]
        tool_ok = exact = errors = 0
        lat = []
        wer_err = wer_tot = 0
        for r in cmds:
            cs = calls(r["pred"])
            if r.get("error"):
                errors += 1
            if len(cs) == 1 and cs[0].get("name") == r["expected"]["name"]:
                tool_ok += 1
            if len(cs) == 1 and cs[0].get("name") == r["expected"]["name"] and cs[0].get("arguments") == r["expected"]["arguments"]:
                exact += 1
            lat.append(r["latency_ms"])
            if "transcript" in r:
                a, b = wer(r["text"], r["transcript"])
                wer_err += a
                wer_tot += b
        ns_fire = sum(1 for r in ns if len(calls(r["pred"])) > 0)
        nn_fire = sum(1 for r in nn if len(calls(r["pred"])) > 0)
        c = {
            "n_cmd": len(cmds),
            "tool_acc": round(tool_ok / len(cmds), 4),
            "exact": round(exact / len(cmds), 4),
            "errors": errors,
            "latency_cmd": pcts(lat),
            "neg_speech_fp": ns_fire,
            "neg_speech_n": len(ns),
            "neg_noise_fp": nn_fire,
            "neg_noise_n": len(nn),
            "neg_fp_rate": round((ns_fire + nn_fire) / (len(ns) + len(nn)), 4),
        }
        if wer_tot:
            c["wer"] = round(wer_err / wer_tot, 4)
        summary["conditions"][cond] = c
    all_cmd = [r for r in res if r["kind"] == "command"]
    summary["latency_subset_all_cmds"] = pcts([r["latency_ms"] for r in all_cmd])
    by_tool = {}
    for r in res:
        if r["kind"] != "command":
            continue
        name = r["expected"]["name"]
        cs = calls(r["pred"])
        ok = len(cs) == 1 and cs[0].get("name") == name and cs[0].get("arguments") == r["expected"]["arguments"]
        d = by_tool.setdefault(name, {"n": 0, "exact": 0, "tool": 0})
        d["n"] += 1
        d["exact"] += int(ok)
        d["tool"] += int(len(cs) == 1 and cs[0].get("name") == name)
    for k, v in by_tool.items():
        v["exact_rate"] = round(v["exact"] / v["n"], 4)
        v["tool_rate"] = round(v["tool"] / v["n"], 4)
    summary["by_tool"] = dict(sorted(by_tool.items()))
    summary["config"] = data.get("config") or label
    summary["providers_actual"] = data.get("providers_actual")
    summary["threads"] = data.get("threads")
    summary["load_s"] = data.get("load_s")
    summary["warmup_ms"] = data.get("warmup_ms")
    summary["cmd_stride"] = data.get("cmd_stride", 1)
    summary["n_selected_items"] = data.get("n_selected_items")
    summary["model"] = data.get("model")
    lat_file = OUT / (f"neudecide_{label}_latency.json" if label != "whisper" else "whisper_latency.json")
    if lat_file.exists():
        ld = json.loads(lat_file.read_text())
        summary["latency_seq_clean"] = pcts([r["latency_ms"] for r in ld["results"]])
        exact = sum(1 for r in ld["results"] if calls(r["pred"]) == [r["expected"]])
        tool = sum(1 for r in ld["results"] if len(calls(r["pred"])) == 1 and calls(r["pred"])[0].get("name") == r["expected"]["name"])
        summary["seq_clean_accuracy"] = {"n": len(ld["results"]), "tool_acc": round(tool / len(ld["results"]), 4), "exact": round(exact / len(ld["results"]), 4)}
    return summary


def main():
    runs = {}
    for name in ["cpu1", "cpu4", "cuda", "whisper"]:
        p = OUT / (f"neudecide_{name}.json" if name != "whisper" else "whisper.json")
        if p.exists():
            runs[name] = summarize_run(name, json.loads(p.read_text()))
    (OUT / "summary.json").write_text(json.dumps(runs, indent=2))
    print("ACCURACY AND FALSE FIRES")
    print("| system | cond | n cmd | tool acc | exact | neg speech FP | neg noise FP | neg FP |")
    print("|---|---|---|---|---|---|---|---|")
    for name, s in runs.items():
        for cond, c in s["conditions"].items():
            print(f"| {name} | {cond} | {c['n_cmd']} | {c['tool_acc']:.3f} | {c['exact']:.3f} | {c['neg_speech_fp']}/{c['neg_speech_n']} | {c['neg_noise_fp']}/{c['neg_noise_n']} | {c['neg_fp_rate']:.3f} |")
    print()
    print("LATENCY")
    for name, s in runs.items():
        print(name, "subset_all_cmds", s["latency_subset_all_cmds"])
        if "latency_seq_clean" in s:
            print(name, "seq_clean_n30", s["latency_seq_clean"], "acc", s.get("seq_clean_accuracy"))
    print()
    if "whisper" in runs:
        print("whisper WER by cond", {c: runs["whisper"]["conditions"][c].get("wer") for c in runs["whisper"]["conditions"]})
    print("by tool exact/tool rate")
    for name, s in runs.items():
        print(name, {k: (v["exact_rate"], v["tool_rate"]) for k, v in s["by_tool"].items()})


if __name__ == "__main__":
    main()

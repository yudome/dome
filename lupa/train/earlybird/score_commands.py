import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = str(Path(__file__).resolve().parent)
sys.path.insert(0, HERE)
from lib import norm, matched

CORE = [
    ("click", "target", ["click"]),
    ("open", "target", ["open"]),
    ("close", "target", ["close"]),
    ("type", "target", ["type"]),
    ("search", "target", ["search"]),
    ("select", "target", ["select"]),
    ("scroll", "target", ["scroll"]),
    ("delete", "target", ["delete"]),
    ("press", "number", ["press"]),
    ("undo", "none", ["undo"]),
    ("stop", "none", ["stop"]),
    ("cancel", "none", ["cancel"]),
    ("send", "none", ["send"]),
    ("confirm", "none", ["go"]),
    ("drag", "target", ["drag"]),
]


def extended():
    cmds = []
    seen = set()
    for key, arg, phrases in CORE:
        if key == "open":
            phrases = phrases + ["launch", "bring up", "show me", "go to"]
        elif key == "type":
            phrases = phrases + ["write"]
        elif key == "confirm":
            phrases = phrases + ["confirm"]
        cmds.append((key, arg, phrases))
        seen.add(key)
    cmds.append(("switch", "target", ["switch to", "switch"]))
    cmds.append(("back", "target", ["go back to"]))
    cmds.append(("go_back", "none", ["go back"]))
    return cmds


def vocab_entries():
    sys.path.insert(0, HERE)
    import make_commands as mc
    vals = []
    seen = set()
    pools = mc.APPS + mc.TARGETS + mc.TYPE_TEXTS + ["down", "up", "page", "lines", "top", "bottom"]
    for x in pools:
        t = norm(x)
        if t and t not in seen:
            seen.add(t)
            vals.append(t)
    return vals


def build_specs(spec_dir, registry_name):
    os.makedirs(spec_dir, exist_ok=True)
    cmds = CORE if registry_name == "core" else extended()
    cmd_path = os.path.join(spec_dir, f"cmd_{registry_name}.tsv")
    with open(cmd_path, "w") as f:
        for i, (key, arg, phrases) in enumerate(cmds, 1):
            for ph in phrases:
                f.write(f"{i}\t{key}\t{arg}\t{ph}\n")
    vocab_path = os.path.join(spec_dir, "vocab.tsv")
    with open(vocab_path, "w") as f:
        for v in vocab_entries():
            f.write(v + "\n")
    return cmd_path, vocab_path


def run_matcher(bin_path, cmd_path, vocab_path, lines):
    data = "".join(f"{key}\t{text}\n" for key, text in lines)
    proc = subprocess.run([bin_path, cmd_path, vocab_path], input=data.encode(), stdout=subprocess.PIPE, check=True)
    out = []
    for line in proc.stdout.decode().splitlines():
        parts = line.split("\t")
        key = parts[0]
        if len(parts) < 2 or parts[1] == "none":
            out.append((key, None))
            continue
        out.append((key, dict(
            status=parts[1], command_id=int(parts[2]), command=parts[3],
            target=parts[4], number=parts[5], confidence=float(parts[6]),
            unambiguous=parts[7] == "1",
        )))
    return out


def strip_wake(text):
    t = norm(text)
    for prefix in ("hey lupa ", "hey lupa", "lupa "):
        if t == prefix.strip() or t.startswith(prefix):
            return t[len(prefix):].strip()
    return t


def canonical_target(target):
    return "ok" if target == "okay" else target


def same_match(a, b):
    if not a or not b:
        return False
    return (
        a["unambiguous"] and b["unambiguous"] and a["command"] == b["command"]
        and canonical_target(a["target"]) == canonical_target(b["target"]) and a["number"] == b["number"]
    )


def find_subseq(words, sub):
    if not sub:
        return None
    n = len(sub)
    for i in range(len(words) - n + 1):
        if words[i:i + n] == sub:
            return list(range(i, i + n))
    return None


NUM_WORDS = {
    "zero": 0, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6,
    "seven": 7, "eight": 8, "nine": 9, "ten": 10, "eleven": 11, "twelve": 12,
    "thirteen": 13, "fourteen": 14, "fifteen": 15, "sixteen": 16, "seventeen": 17,
    "eighteen": 18, "nineteen": 19, "twenty": 20, "thirty": 30, "forty": 40,
    "fifty": 50, "sixty": 60, "seventy": 70, "eighty": 80, "ninety": 90, "hundred": 100,
}


def target_span_heuristic(row):
    import make_commands as mc
    words = [w["w"] for w in row["words"]]
    text_words = norm(row["text"]).split()
    kind = row.get("kind", "")
    if kind == "target":
        pools = mc.TARGETS
    elif kind == "app":
        pools = mc.APPS
    elif kind == "type":
        pools = mc.TYPE_TEXTS
    elif kind == "number":
        return find_number_span(words, text_words)
    elif kind == "scroll":
        pools = ["down", "up", "a page", "the page", "lines", "top", "bottom"]
    elif kind == "none":
        for ph in ["go back", "undo that", "stop listening", "cancel that", "confirm that", "send it", "undo", "stop", "cancel", "send", "confirm", "go", "back", "continue", "finish", "next", "previous", "no", "yes", "okay"]:
            sp = find_subseq(words, ph.split())
            if sp:
                return sp
        return [0] if words else None
    else:
        cands = []
        for pool in (mc.TARGETS, mc.APPS, mc.TYPE_TEXTS):
            for x in pool:
                sp = find_subseq(words, norm(x).split())
                if sp:
                    cands.append((len(sp), sp))
        if cands:
            cands.sort(reverse=True)
            return cands[0][1]
        return find_number_span(words, text_words)
    best = None
    for x in pools:
        sp = find_subseq(words, norm(x).split())
        if sp and (best is None or len(sp) > len(best)):
            best = sp
    if best is None and kind == "scroll":
        return find_number_span(words, text_words)
    return best


def find_number_span(words, text_words):
    for i, w in enumerate(words):
        if w in NUM_WORDS:
            nxt = words[i + 1] if i + 1 < len(words) else ""
            if nxt and nxt in NUM_WORDS and w in ("twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"):
                continue
            return [i]
    return None


def span_latency(partials, ref_words, span):
    first = None
    stable = None
    for t, text in partials:
        hyp = norm(text).split()
        ok = set(matched(hyp, ref_words))
        good = all(i in ok for i in span)
        if good:
            if first is None:
                first = t
            if stable is None:
                stable = t
        else:
            stable = None
    return first, stable


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", required=True)
    ap.add_argument("--partials", required=True)
    ap.add_argument("--matcher-bin", required=True)
    ap.add_argument("--registry", choices=["core", "extended"], default="core")
    ap.add_argument("--wake-strip", action="store_true")
    ap.add_argument("--out", default="")
    a = ap.parse_args()
    mpath = os.path.join(a.manifest, "manifest.jsonl") if os.path.isdir(a.manifest) else a.manifest
    rows = [json.loads(l) for l in open(mpath) if l.strip()]
    logs = {}
    for line in open(a.partials):
        d = json.loads(line)
        logs[d["id"]] = d
    spec_dir = os.path.join(os.path.dirname(os.path.abspath(a.matcher_bin)), "specs")
    cmd_path, vocab_path = build_specs(spec_dir, a.registry)
    strip = strip_wake if a.wake_strip else (lambda s: norm(s))
    ref_lines = [(r["id"], strip(r["text"])) for r in rows]
    ref_res = dict(run_matcher(a.matcher_bin, cmd_path, vocab_path, ref_lines))
    final_lines = []
    partial_lines = []
    for r in rows:
        log = logs[r["id"]]
        final_lines.append((r["id"], strip(log["final"])))
        for _, text in log["partials"]:
            partial_lines.append((r["id"], strip(text)))
    final_res = dict(run_matcher(a.matcher_bin, cmd_path, vocab_path, final_lines))
    stream_list = run_matcher(a.matcher_bin, cmd_path, vocab_path, partial_lines)
    stream_by_id = {}
    for key, res in stream_list:
        stream_by_id.setdefault(key, []).append(res)
    def same_fields(a, b):
        return bool(a and b and a["command"] == b["command"] and a["target"] == b["target"] and a["number"] == b["number"])
    eligible = [r for r in rows if ref_res[r["id"]] and ref_res[r["id"]]["unambiguous"]]
    eligible_all = [r for r in rows if ref_res[r["id"]]]
    final_ok = 0
    stream_final_ok = 0
    stream_ever_ok = 0
    final_all_ok = 0
    for r in eligible:
        exp = ref_res[r["id"]]
        if same_match(final_res[r["id"]], exp):
            final_ok += 1
        seq = stream_by_id.get(r["id"], [])
        if seq and same_match(seq[-1], exp):
            stream_final_ok += 1
        if any(same_match(x, exp) for x in seq):
            stream_ever_ok += 1
    for r in eligible_all:
        exp = ref_res[r["id"]]
        if same_fields(final_res[r["id"]], exp):
            final_all_ok += 1
    all_word_lat = []
    target_lat = []
    target_lat_elig = []
    target_stable = []
    found_target = 0
    found_elig = 0
    for r in rows:
        log = logs[r["id"]]
        ref_words = [w["w"] for w in r["words"]]
        ends = [w.get("end") for w in r["words"]]
        span = target_span_heuristic(r)
        if span:
            f, s = span_latency(log["partials"], ref_words, span)
            if f is not None:
                target_lat.append((f - ends[span[-1]]) * 1000)
                found_target += 1
                if s is not None:
                    target_stable.append((s - ends[span[-1]]) * 1000)
        if ref_res[r["id"]] and ref_res[r["id"]]["unambiguous"]:
            exp = ref_res[r["id"]]
            if exp["target"]:
                tspan = find_subseq(ref_words, norm(exp["target"]).split())
            elif exp["number"]:
                tspan = find_number_span(ref_words, norm(r["text"]).split())
            else:
                tspan = [0] if ref_words else None
            if tspan:
                f, s = span_latency(log["partials"], ref_words, tspan)
                if f is not None:
                    target_lat_elig.append((f - ends[tspan[-1]]) * 1000)
                    found_elig += 1
    import numpy as np
    from jiwer import wer
    refs = [norm(r["text"]) or "x" for r in rows]
    hyps = [norm(logs[r["id"]]["final"]) or "" for r in rows]
    exact = sum(1 for r in rows if (norm(r["text"]) or "") == (norm(logs[r["id"]]["final"]) or ""))
    def med(v):
        return round(float(np.median(v)), 1) if v else None
    res = dict(
        set=os.path.basename(a.manifest.rstrip("/")),
        registry=a.registry,
        wake_strip=a.wake_strip,
        utts=len(rows),
        wer=round(wer(refs, hyps) * 100, 3),
        exact_match=round(exact / max(1, len(rows)) * 100, 2),
        eligible=len(eligible),
        eligible_pct=round(len(eligible) / max(1, len(rows)) * 100, 2),
        matcher_final_acc=round(final_ok / max(1, len(eligible)) * 100, 2),
        matcher_all_ref_count=len(eligible_all),
        matcher_all_ref_acc=round(final_all_ok / max(1, len(eligible_all)) * 100, 2),
        matcher_all_ref_full_pct=round(final_all_ok / max(1, len(rows)) * 100, 2),
        matcher_stream_final_acc=round(stream_final_ok / max(1, len(eligible)) * 100, 2),
        matcher_stream_ever_acc=round(stream_ever_ok / max(1, len(eligible)) * 100, 2),
        matcher_full_set_acc=round(final_ok / max(1, len(rows)) * 100, 2),
        matcher_full_set_ever_acc=round(stream_ever_ok / max(1, len(rows)) * 100, 2),
        final_unambiguous_pct=round(sum(1 for r in rows if final_res[r["id"]] and final_res[r["id"]]["unambiguous"]) / max(1, len(rows)) * 100, 2),
        eligible_arg_target=sum(1 for r in eligible if ref_res[r["id"]]["target"]),
        eligible_arg_number=sum(1 for r in eligible if ref_res[r["id"]]["number"]),
        eligible_arg_none=sum(1 for r in eligible if not ref_res[r["id"]]["target"] and not ref_res[r["id"]]["number"]),
        target_word_found_pct=round(found_target / max(1, len(rows)) * 100, 2),
        target_first_med_ms=med(target_lat),
        target_first_p90_ms=round(float(np.percentile(target_lat, 90)), 1) if target_lat else None,
        target_first_p95_ms=round(float(np.percentile(target_lat, 95)), 1) if target_lat else None,
        target_first_p99_ms=round(float(np.percentile(target_lat, 99)), 1) if target_lat else None,
        target_stable_p90_ms=round(float(np.percentile(target_stable, 90)), 1) if target_stable else None,
        target_stable_p99_ms=round(float(np.percentile(target_stable, 99)), 1) if target_stable else None,
        target_stable_med_ms=med(target_stable),
        target_ahead_pct=round(sum(1 for v in target_lat if v < 0) / max(1, len(target_lat)) * 100, 2),
        eligible_target_found=found_elig,
        eligible_target_first_med_ms=med(target_lat_elig),
        eligible_target_ahead_pct=round(sum(1 for v in target_lat_elig if v < 0) / max(1, len(target_lat_elig)) * 100, 2) if target_lat_elig else None,
    )
    print(json.dumps(res, indent=1))
    if a.out:
        json.dump(res, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()

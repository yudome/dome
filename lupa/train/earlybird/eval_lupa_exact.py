import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))
import paths
from export import OnnxStream

DATA = str(paths.train() / "earlybird" / "data")
MATCHER = os.environ.get("LUPA_MATCHER", str(paths.data() / "tmp" / "matcher_cli" / "target" / "release" / "matcher_cli"))
CORE_VOCAB = str(HERE.parents[1] / "eval" / "data" / "core_vocab.txt")
CORE_COMMANDS = [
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
SETS = {
    "clean": (os.path.join(DATA, "lupa_cmd_test"), "commands"),
    "noisy": (os.path.join(DATA, "lupa_cmd_test_noisy"), "commands"),
    "libri_clean": (os.path.join(DATA, "libri_test_clean"), "wer"),
    "libri_other": (os.path.join(DATA, "libri_test_other"), "wer"),
}

_G = {}


def _init(model_dir, fast=False, device="cpu"):
    providers = ["CUDAExecutionProvider", "CPUExecutionProvider"] if device == "cuda" else ["CPUExecutionProvider"]
    _G["onx"] = OnnxStream(model_dir, tok_dir=model_dir, threads=1, guess=0, providers=providers)
    _G["fast"] = fast


def _task(item):
    setname, audio, uid = item
    import soundfile as sf
    x, sr = sf.read(audio, dtype="float32")
    assert sr == 16000
    onx = _G["onx"]
    if _G.get("fast"):
        onx.reset()
        saved = {}
        real = onx._decode
        def fake(cross, max_new):
            saved["cross"] = cross
            saved["max_new"] = max_new
        onx._decode = fake
        onx.feed(x)
        onx.finish()
        onx._decode = real
        if saved:
            onx._decode(saved["cross"], saved["max_new"])
        return setname, uid, onx.text(onx.hyp)
    onx.reset()
    ups = onx.feed(x)
    latest = ""
    for u in ups:
        if u[1]:
            latest = u[1]
    fu = onx.finish()
    text = fu[1] if fu[1] else latest
    return setname, uid, text


def lupa_norm_words(text):
    lowered = text.lower()
    words = []
    buf = []
    for c in lowered:
        if c.isalnum():
            buf.append(c)
        else:
            if buf:
                words.append("".join(buf))
                buf = []
    if buf:
        words.append("".join(buf))
    return words


def lupa_norm_text(s):
    s = s.lower().replace("\u2019", "'").replace("-", " ")
    out = []
    in_other = False
    for c in s:
        if c.isascii() and (c.islower() or c.isdigit() or c == "'" or c == " "):
            out.append(c)
            in_other = False
        elif not in_other:
            out.append(" ")
            in_other = True
    s = "".join(out)
    chars = list(s)
    out = []
    for i, c in enumerate(chars):
        if c == "'":
            prev = i > 0 and chars[i - 1].isalnum()
            nxt = i + 1 < len(chars) and chars[i + 1].isalnum()
            out.append("'" if prev and nxt else " ")
        else:
            out.append(c)
    return " ".join("".join(out).split())


def levenshtein(a, b):
    if not a:
        return len(b)
    if not b:
        return len(a)
    prev = list(range(len(b) + 1))
    cur = [0] * (len(b) + 1)
    for i, x in enumerate(a, 1):
        cur[0] = i
        for j, y in enumerate(b, 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x != y))
        prev, cur = cur, prev
    return prev[-1]


def corpus_wer(refs, hyps):
    errors = 0
    words = 0
    for r, h in zip(refs, hyps):
        rw = lupa_norm_words(r)
        hw = lupa_norm_words(h)
        words += len(rw)
        errors += levenshtein(rw, hw)
    return errors / max(1, words) * 100.0


def build_specs(spec_dir):
    os.makedirs(spec_dir, exist_ok=True)
    cmd_path = os.path.join(spec_dir, "core.tsv")
    with open(cmd_path, "w") as f:
        for i, (key, arg, phrases) in enumerate(CORE_COMMANDS, 1):
            for ph in phrases:
                f.write(f"{i}\t{key}\t{arg}\t{ph}\n")
    vocab_path = os.path.join(spec_dir, "vocab.tsv")
    with open(vocab_path, "w") as f:
        for line in open(CORE_VOCAB):
            t = line.strip()
            if t:
                f.write(t + "\n")
    return cmd_path, vocab_path


def run_matcher(cmd_path, vocab_path, lines):
    data = "".join(f"{k}\t{t}\n" for k, t in lines)
    p = subprocess.run([MATCHER, cmd_path, vocab_path], input=data.encode(), stdout=subprocess.PIPE, check=True)
    out = {}
    for line in p.stdout.decode().splitlines():
        parts = line.split("\t")
        key = parts[0]
        if len(parts) < 2 or parts[1] == "none":
            out[key] = None
        else:
            out[key] = dict(
                command=parts[3], target=parts[4], number=parts[5],
                confidence=float(parts[6]), unambiguous=parts[7] == "1",
            )
    return out


def canonical_target(target):
    return "ok" if target == "okay" else target


def same_match(a, b):
    return bool(
        a and b and a["unambiguous"] and b["unambiguous"]
        and a["command"] == b["command"] and canonical_target(a["target"]) == canonical_target(b["target"])
        and a["number"] == b["number"]
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model-dir", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--sets", default="clean,noisy,libri_clean,libri_other")
    ap.add_argument("--workers", type=int, default=4)
    ap.add_argument("--skip-existing", action="store_true")
    ap.add_argument("--fast", action="store_true")
    ap.add_argument("--device", choices=["cpu", "cuda"], default="cpu")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    sets = a.sets.split(",")
    rows_by_set = {}
    tasks = []
    for setname in sets:
        d, kind = SETS[setname]
        rows = [json.loads(l) for l in open(os.path.join(d, "manifest.jsonl")) if l.strip()]
        rows_by_set[setname] = (rows, d, kind)
        for r in rows:
            audio = os.path.join(d, r["audio"])
            tasks.append((setname, audio, r["id"]))
    from multiprocessing import Pool
    t0 = time.time()
    results = {s: {} for s in sets}
    with Pool(a.workers, initializer=_init, initargs=(a.model_dir, a.fast, a.device)) as pool:
        done = 0
        for setname, uid, text in pool.imap_unordered(_task, tasks, chunksize=4):
            results[setname][uid] = text
            done += 1
            if done % 100 == 0:
                print(f"{done}/{len(tasks)} {time.time()-t0:.0f}s", flush=True)
    summary = {"model_dir": a.model_dir, "seconds": round(time.time() - t0, 1)}
    for setname in sets:
        rows, d, kind = rows_by_set[setname]
        with open(os.path.join(a.out, f"{setname}.transcripts.jsonl"), "w") as f:
            for r in rows:
                f.write(json.dumps(dict(id=r["id"], audio=r["audio"], text=r["text"], hyp=results[setname][r["id"]])) + "\n")
    cmd_path, vocab_path = build_specs(os.path.join(a.out, "specs"))
    for setname in sets:
        rows, d, kind = rows_by_set[setname]
        hyps = [results[setname][r["id"]] for r in rows]
        if kind == "wer":
            wer = corpus_wer([r["text"] for r in rows], hyps)
            summary[setname] = {"wer": round(wer, 4), "utts": len(rows)}
            print(setname, summary[setname], flush=True)
        else:
            ref_norm = [(r["id"], lupa_norm_text(r["text"])) for r in rows]
            hyp_norm = [(r["id"], lupa_norm_text(results[setname][r["id"]])) for r in rows]
            ref_m = run_matcher(cmd_path, vocab_path, ref_norm)
            hyp_m = run_matcher(cmd_path, vocab_path, hyp_norm)
            eligible = 0
            correct = 0
            for r in rows:
                ref = ref_m[r["id"]]
                if not ref or not ref["unambiguous"]:
                    continue
                eligible += 1
                if same_match(hyp_m[r["id"]], ref):
                    correct += 1
            acc = correct / max(1, eligible) * 100.0
            summary[setname] = {
                "eligible": eligible, "correct": correct, "total": len(rows),
                "accuracy": round(acc, 2),
            }
            print(setname, summary[setname], flush=True)
    json.dump(summary, open(os.path.join(a.out, "summary.json"), "w"), indent=1)
    print(json.dumps(summary), flush=True)


if __name__ == "__main__":
    main()

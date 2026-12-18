import argparse
import json
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lib import norm

WAKE = ["hey lupa", "hey lupa", "hey lupa", "lupa", "lupa", "", ""]
VERBS = ["click", "open", "close", "select", "delete", "search", "drag"]
PAGE_TARGETS = [
    "page", "pay", "last page", "next page", "previous page", "top of page",
    "bottom of page", "page number", "last pay", "next pay", "pay number",
    "payment", "checkout page",
]
TRUNC_TARGETS = [
    "redo", "volume", "ok", "okay", "no", "yes", "undo", "stop", "cancel",
    "send", "go", "back", "rename", "replace", "updates", "update", "monitor",
    "network", "touchpad", "desktop", "sidebar", "night mode", "right panel",
    "sign in", "ghostty", "thunderbird", "deny", "allow", "delete", "search",
]
SUB_TARGETS = [
    "right panel", "write panel", "updates", "update", "network", "monitor",
    "desktop", "death top", "touchpad", "rack pad", "rename", "remain",
    "replace", "your", "sign in", "sign it", "thunderbird", "sunday bird",
    "ghostty", "goasty", "night mode", "nightmare", "sidebar", "side bar",
    "ok", "okay", "fourteen", "for a few", "eighty", "80", "page", "pay",
    "redo", "redo it", "volume", "open", "closing",
]
T_TARGET = [
    "{v} {t}", "please {v} {t}", "can you {v} {t}", "could you {v} {t}",
    "{v} the {t} button", "{v} the {t} item", "i want to {v} {t}",
    "go ahead and {v} {t}", "{v} {t} for me", "{v} {t} please", "{v} {t} now",
    "{v} the {t} now", "please {v} the {t}",
    "i would like to {v} {t}", "go on and {v} {t}",
    "{v} {t} for us", "let me {v} {t}", "{v} {t} alright",
]
T_NONE = [
    "{t}", "please {t}", "just {t}", "i want to {t}",
    "go ahead and {t}", "{t} now", "{t} please", "can you {t}",
]
T_SINGLE = [
    "search {t}", "select {t}", "delete {t}", "close {t}", "click {t}",
    "type {t}", "open {t}", "scroll {t}", "press {t}", "find {t}",
]


def build(n, seed, excluded):
    rng = random.Random(seed)
    out = []
    seen = set()
    attempts = 0
    while len(out) < n and attempts < n * 50:
        attempts += 1
        bucket = rng.choices(["page", "trunc", "sub"], weights=[42, 28, 30])[0]
        wake = rng.choice(WAKE)
        if bucket == "page":
            t = rng.choice(PAGE_TARGETS)
            v = rng.choice(VERBS)
            body = rng.choice(T_TARGET).format(v=v, t=t)
            kind, command = "target", v
        elif bucket == "trunc":
            t = rng.choice(TRUNC_TARGETS)
            if t in ("redo", "ok", "okay", "stop", "cancel", "undo", "no", "yes", "go", "back", "send", "allow", "deny"):
                body = rng.choice(T_NONE).format(t=t)
                kind, command = "none", t.split()[0]
            else:
                v = rng.choice(VERBS)
                body = rng.choice(T_TARGET).format(v=v, t=t)
                kind, command = "target", v
        else:
            t = rng.choice(SUB_TARGETS)
            v = rng.choice(VERBS)
            body = rng.choice(T_TARGET + T_SINGLE).format(v=v, t=t)
            kind, command = "target", v
        text = " ".join(f"{wake} {body}".split())
        key = norm(text)
        if not key or key in seen or key in excluded:
            continue
        seen.add(key)
        out.append(dict(text=text, kind=kind, command=command, bucket=bucket))
    for i, r in enumerate(out):
        r["id"] = f"targeted4_{seed}_{i:06d}"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--n", type=int, default=4500)
    ap.add_argument("--seed", type=int, default=401)
    ap.add_argument("--exclude-manifest", action="append", default=[])
    a = ap.parse_args()
    excluded = set()
    for path in a.exclude_manifest:
        for line in open(path):
            if not line.strip():
                continue
            r = json.loads(line)
            text = r.get("text")
            if text:
                excluded.add(norm(text))
    rows = build(a.n, a.seed, excluded)
    with open(a.out, "w") as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")
    counts = {}
    for r in rows:
        counts[r["bucket"]] = counts.get(r["bucket"], 0) + 1
    print(f"{len(rows)} targeted4 texts -> {a.out} {counts}")


if __name__ == "__main__":
    main()

import argparse
import json
import random

WORDS = [
    "seventeen", "cpu", "gpu", "librewolf", "checkout", "page", "last page",
    "next page", "previous page", "top of page", "bottom of page", "page number",
    "pay", "payment", "shutdown", "thunderbird", "firefox", "rename", "tooltip",
    "tab", "new tab", "next tab", "previous tab", "okay", "ok", "maybe later",
    "redo", "undo", "allow", "deny", "right panel", "left panel", "upload",
    "download", "touchpad", "inbox", "username", "user name", "pdf", "p d f",
    "pdf viewer", "lupa", "main menu", "dark mode", "address bar", "search bar",
]
TYPES = [
    "maybe later", "checkout", "shutdown", "inbox", "username", "user name",
    "pdf", "p d f", "page", "pay", "cpu", "okay", "ok", "rename", "tooltip",
    "upload", "download", "seventeen", "last page", "next page",
]
WAKE = ["hey lupa", "hey lupa", "hey lupa", "lupa", "lupa", "", ""]
T_OUT = [
    "{v} {w}", "please {v} {w}", "can you {v} {w}", "could you {v} {w}",
    "{v} the {w} button", "{v} the {w} item", "i want to {v} {w}",
    "go ahead and {v} {w}", "{v} {w} for me", "{v} {w} please", "{v} {w} now",
    "hey lupa {v} {w}", "lupa {v} {w}",
]
VERBS = ["click", "open", "close", "select", "delete", "search", "drag"]


def build(n, seed):
    rng = random.Random(seed)
    out = []
    seen = set()
    while len(out) < n:
        kind = rng.choices(["target", "app", "type", "number", "none", "multi"],
                           weights=[58, 10, 16, 4, 6, 6])[0]
        wake = rng.choice(WAKE)
        if kind == "target":
            body = rng.choice(T_OUT).format(v=rng.choice(VERBS), w=rng.choice(WORDS))
            cmd = body.split()[0] if body.split()[0] in VERBS else "click"
        elif kind == "app":
            app = rng.choice(["librewolf", "thunderbird", "firefox", "pdf viewer", "browser", "terminal", "chrome", "settings"])
            body = rng.choice(["open {a}", "close {a}", "switch to {a}", "launch {a}", "go back to {a}", "open {a} now"]).format(a=app)
            cmd = "close" if body.startswith("close ") else ("switch" if body.startswith("switch to ") else "open")
        elif kind == "type":
            body = rng.choice(["type {x}", "type {x} now", "please type {x}", "write {x}", "type out {x}", "type the text {x}"]).format(x=rng.choice(TYPES))
            cmd = "type"
        elif kind == "number":
            body = rng.choice(["press {n}", "press the {n} key", "press {n} now", "select number {n}", "go to page {n}"]).format(n=rng.choice(["sixteen", "seventeen", "eighteen", "nineteen", "twenty", "five", "ten"]))
            cmd = "press"
        elif kind == "none":
            body = rng.choice(["undo that", "redo", "okay", "ok", "stop", "cancel that", "send it", "confirm that", "go back", "go", "next page", "previous page"])
            cmd = body.split()[0]
        else:
            a = rng.choice(WORDS)
            b = rng.choice(WORDS)
            body = rng.choice(["open {a} and click {b}", "click {a} then click {b}", "click {a} and type maybe later", "select {a} and delete it", "open {a} and search last page"]).format(a=a, b=b)
            cmd = "multi"
        text = " ".join(f"{wake} {body}".split())
        if text in seen:
            continue
        seen.add(text)
        out.append(dict(text=text, kind=kind, command=cmd))
    for i, r in enumerate(out):
        r["id"] = f"targeted3_{seed}_{i:06d}"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--n", type=int, default=1200)
    ap.add_argument("--seed", type=int, default=301)
    a = ap.parse_args()
    rows = build(a.n, a.seed)
    with open(a.out, "w") as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")
    print(f"{len(rows)} targeted3 texts -> {a.out}")


if __name__ == "__main__":
    main()

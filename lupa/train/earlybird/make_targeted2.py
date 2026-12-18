import argparse
import json
import random

TARGETS2 = [
    "checkout", "shutdown", "inbox", "firefox", "thunderbird", "rename",
    "tooltip", "upload", "download", "username", "user name", "pdf",
    "pdf viewer", "p d f", "page", "next page", "previous page", "last page",
    "top of page", "bottom of page", "page number", "pay", "payment",
    "cpu", "gpu", "wifi", "tab", "new tab", "next tab", "previous tab",
    "dark mode", "touchpad", "main menu", "address bar", "password",
    "profile", "browser", "terminal", "settings", "search", "bookmarks",
    "history", "downloads", "notifications", "checkout button", "shutdown item",
]
TYPE2 = [
    "maybe later", "maybe", "checkout", "shutdown", "inbox", "username",
    "user name", "pdf", "p d f", "page", "pay", "cpu", "okay", "ok",
    "rename", "tooltip", "upload", "download", "next page", "last page",
]
APPS2 = [
    "firefox", "thunderbird", "librewolf", "chromium", "chrome", "brave",
    "terminal", "files", "settings", "visual studio code", "libreoffice",
    "pdf viewer", "browser", "editor", "notes", "mail", "calculator",
]
NUMS2 = ["one", "two", "three", "four", "five", "six", "seven", "eight",
         "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen",
         "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty",
         "forty", "fifty"]
WAKE = ["hey lupa", "hey lupa", "lupa", "lupa", "", ""]
T_OUT = [
    "{v} {t}", "please {v} {t}", "can you {v} {t}", "could you {v} {t}",
    "{v} the {t} button", "{v} the {t} item", "i want to {v} {t}",
    "go ahead and {v} {t}", "{v} {t} for me", "{v} {t} please", "{v} {t} now",
]
T_APP = [
    "open {a}", "close {a}", "switch to {a}", "launch {a}", "bring up {a}",
    "show me {a}", "go back to {a}", "open {a} now", "switch to the {a} window",
]
T_TYPE = ["type {x}", "type {x} now", "please type {x}", "write {x}", "type out {x}", "type the text {x}"]
T_NONE = ["undo", "undo that", "stop", "stop listening", "cancel", "cancel that",
          "send", "send it", "confirm", "confirm that", "go", "go back", "okay"]
VERBS = ["click", "open", "close", "select", "delete", "search", "drag"]


def build(n, seed):
    rng = random.Random(seed)
    out = []
    seen = set()
    while len(out) < n:
        kind = rng.choices(["target", "app", "type", "number", "none", "scroll", "multi"],
                           weights=[52, 16, 14, 5, 6, 3, 4])[0]
        wake = rng.choice(WAKE)
        if kind == "target":
            body = rng.choice(T_OUT).format(v=rng.choice(VERBS), t=rng.choice(TARGETS2))
            cmd = body.split()[0] if body.split()[0] in VERBS else "click"
        elif kind == "app":
            body = rng.choice(T_APP).format(a=rng.choice(APPS2))
            cmd = "close" if body.startswith("close ") else ("switch" if body.startswith("switch to ") else "open")
        elif kind == "type":
            body = rng.choice(T_TYPE).format(x=rng.choice(TYPE2))
            cmd = "type"
        elif kind == "number":
            body = rng.choice(["press {n}", "press the {n} key", "press {n} now",
                               "select number {n}", "click number {n}", "go to page {n}"]).format(n=rng.choice(NUMS2))
            cmd = "press"
        elif kind == "none":
            body = rng.choice(T_NONE)
            cmd = body.split()[0]
        elif kind == "scroll":
            body = rng.choice(["scroll down", "scroll up", "scroll the pdf",
                               "scroll down {n} lines", "scroll to the top",
                               "scroll to the bottom"]).format(n=rng.choice(NUMS2[:20]))
            cmd = "scroll"
        else:
            a = rng.choice(TARGETS2)
            b = rng.choice(TARGETS2)
            app = rng.choice(APPS2)
            body = rng.choice([
                "open {app} and click {a}", "click {a} then click {b}",
                "open {app} and search for {a}", "click {a} and type username",
                "scroll down and click {a}", "select {a} and delete it",
                "close {app} and open {b}", "search next page and click {a}",
            ]).format(app=app, a=a, b=b)
            cmd = "multi"
        text = " ".join(f"{wake} {body}".split())
        if text in seen:
            continue
        seen.add(text)
        out.append(dict(text=text, kind=kind, command=cmd))
    for i, r in enumerate(out):
        r["id"] = f"targeted2_{seed}_{i:06d}"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--n", type=int, default=1500)
    ap.add_argument("--seed", type=int, default=201)
    a = ap.parse_args()
    rows = build(a.n, a.seed)
    with open(a.out, "w") as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")
    print(f"{len(rows)} targeted2 texts -> {a.out}")


if __name__ == "__main__":
    main()

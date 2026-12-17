import argparse
import json
import random

DOMAIN_TARGETS = [
    "username", "user name", "pdf", "pdf viewer", "p d f", "page", "next page",
    "previous page", "top of page", "bottom of page", "page number", "pay",
    "payment", "password", "profile", "downloads", "documents", "browser",
    "terminal", "settings", "search", "save", "cancel", "send", "inbox",
    "calendar", "volume", "file", "open file", "new document", "recent files",
    "file manager", "battery level", "dark mode", "wifi", "bluetooth", "cpu",
]
EXTRA_TARGETS = [
    "username field", "user name field", "pdf file", "the pdf", "pdf document",
    "next page button", "previous page button", "page five", "pay now",
    "payment details", "user profile", "password field", "address bar",
    "bookmarks", "history", "downloads folder", "documents folder",
]
APPS2 = [
    "firefox", "chrome", "chromium", "brave", "librewolf", "edge", "terminal",
    "ghostty", "alacritty", "files", "file manager", "settings", "spotify",
    "discord", "slack", "telegram", "signal", "obsidian", "visual studio code",
    "calculator", "calendar", "mail", "thunderbird", "browser", "editor",
    "pdf viewer", "image viewer", "video player", "libreoffice", "gimp",
    "blender", "notes", "chat", "email", "messenger",
]
TYPES = [
    "hello", "hello world", "thank you", "test message", "my username",
    "user name", "username", "pdf", "p d f", "page", "next page", "pay",
    "payment", "password", "meeting notes", "save the document",
    "search for pdf", "open next page", "check the settings", "done",
]
NUMS = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight",
        "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen",
        "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty",
        "forty", "fifty", "sixty", "seventy", "eighty", "ninety", "hundred"]
WAKE = ["hey lupa", "hey lupa", "hey lupa", "lupa", "lupa", "", "", ""]
VERBS = ["click", "open", "close", "select", "delete", "search", "drag"]
NONE_PHRASES = ["undo", "undo that", "stop", "stop listening", "cancel",
                "cancel that", "send", "send it", "confirm", "confirm that",
                "go", "go back", "go back now", "back", "next", "previous",
                "continue", "finish"]


def build(n, seed):
    rng = random.Random(seed)
    out = []
    seen = set()
    starters = [
        "{v} {t}", "{v} the {t}", "{v} {t} now", "please {v} {t}",
        "can you {v} {t}", "could you {v} {t}", "{v} {t} for me",
        "i want to {v} {t}", "go ahead and {v} {t}", "{v} the {t} button",
        "{v} the {t} item", "{v} {t} please",
    ]
    app_tmpls = [
        "switch to {a}", "open {a}", "close {a}", "go back to {a}",
        "switch to the {a} window", "open {a} now", "launch {a}",
        "bring up {a}", "show me {a}", "switch to {a} please",
    ]
    while len(out) < n:
        kind = rng.choices(
            ["domain", "app", "type", "number", "none", "scroll", "multi"],
            weights=[44, 16, 12, 6, 10, 4, 8],
        )[0]
        wake = rng.choice(WAKE)
        if kind == "domain":
            tgt = rng.choice(DOMAIN_TARGETS + EXTRA_TARGETS if rng.random() < 0.6 else EXTRA_TARGETS)
            verb = rng.choice(VERBS)
            body = rng.choice(starters).format(v=verb, t=tgt)
            cmd = verb
        elif kind == "app":
            app = rng.choice(APPS2)
            body = rng.choice(app_tmpls).format(a=app)
            cmd = "switch" if body.startswith("switch") else ("close" if body.startswith("close") else "open")
        elif kind == "type":
            body = rng.choice(["type {x}", "type {x} now", "please type {x}", "write {x}", "type out {x}", "type the text {x}"]).format(x=rng.choice(TYPES))
            cmd = "type"
        elif kind == "number":
            body = rng.choice(["press {n}", "press the {n} key", "press {n} now", "select number {n}", "click number {n}", "go to page {n}"]).format(n=rng.choice(NUMS))
            cmd = "press"
        elif kind == "none":
            body = rng.choice(NONE_PHRASES)
            cmd = body.split()[0]
        elif kind == "scroll":
            body = rng.choice(["scroll down", "scroll up", "scroll down a page", "scroll up a page", "scroll the pdf", "scroll down {n} lines"]).format(n=rng.choice(NUMS[:21]))
            cmd = "scroll"
        else:
            a = rng.choice(DOMAIN_TARGETS)
            b = rng.choice(DOMAIN_TARGETS)
            app = rng.choice(APPS2)
            body = rng.choice([
                "open {a} and click {b}", "click {a} then click {b}",
                "open {a} and search for {b}", "scroll down and click {a}",
                "click {a} and type username", "open {a} then close {a}",
                "select {a} and delete it", "click next page and search pdf",
            ]).format(a=app, b=a)
            cmd = "multi"
        text = f"{wake} {body}".strip()
        text = " ".join(text.split())
        if text in seen:
            continue
        seen.add(text)
        out.append(dict(text=text, kind=kind, command=cmd))
    for i, r in enumerate(out):
        r["id"] = f"targeted_{seed}_{i:06d}"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--n", type=int, default=1500)
    ap.add_argument("--seed", type=int, default=77)
    a = ap.parse_args()
    rows = build(a.n, a.seed)
    with open(a.out, "w") as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")
    print(f"{len(rows)} targeted texts -> {a.out}")


if __name__ == "__main__":
    main()

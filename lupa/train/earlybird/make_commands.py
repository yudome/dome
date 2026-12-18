import argparse
import json
import random

APPS = [
    "firefox", "chrome", "chromium", "brave", "librewolf", "edge", "terminal", "ghostty",
    "alacritty", "kitty", "files", "file manager", "settings", "spotify", "discord", "slack",
    "telegram", "signal", "obsidian", "visual studio code", "code", "calculator", "calendar",
    "mail", "thunderbird", "browser", "editor", "text editor", "system monitor", "music",
    "steam", "zoom", "libreoffice", "gimp", "blender", "task manager", "package manager",
    "chat", "notes", "clock", "weather", "maps", "photos", "videos", "camera", "archive manager",
    "pdf viewer", "image viewer", "video player", "media player", "password manager", "email",
    "messenger", "terminal emulator", "web browser",
]

TARGETS = [
    "save", "send", "search", "settings", "close", "cancel", "file", "edit", "view", "help",
    "inbox", "calendar", "terminal", "browser", "volume", "play", "pause", "next", "previous",
    "profile", "delete", "undo", "redo", "zoom", "back", "forward", "download", "upload",
    "open file", "type here", "confirm", "close window", "discard", "apply", "reset",
    "new document", "recent files", "project folder", "file manager", "show hidden files",
    "copy to clipboard", "paste", "select all", "find and replace", "compress archive",
    "extract here", "properties", "rename", "move to trash", "open in new tab", "reload page",
    "bookmarks", "history", "downloads", "zoom in", "zoom out", "full screen",
    "notifications", "connected", "offline", "battery", "wifi", "bluetooth", "night mode",
    "lock screen", "sign out", "sign in", "create account", "password", "username",
    "remember me", "forgot password", "send message", "drafts", "trash", "archive", "reply",
    "attach file", "subject", "recipients", "meeting notes", "add event", "this week",
    "tomorrow", "yesterday", "total", "tax included", "checkout", "continue", "finish",
    "install update", "restart now", "later", "allow", "deny", "saved successfully",
    "loading", "new tab", "menu", "sidebar", "toolbar", "tab", "window", "panel", "button",
    "checkbox", "slider", "dropdown", "dialog", "tooltip", "minimize", "maximize", "restore",
    "quit", "exit", "refresh", "home", "page", "document", "folder", "directory", "desktop",
    "trash can", "battery level", "dark mode", "light mode", "sound", "microphone", "camera",
    "brightness", "network", "keyboard", "mouse", "touchpad", "display", "monitor", "power",
    "sleep", "shutdown", "restart", "update", "updates", "about", "privacy", "appearance",
    "accounts", "language", "region", "date", "time", "storage", "memory", "cpu", "gpu",
    "find", "replace", "select", "open", "close", "save as", "print", "share", "export",
    "import", "duplicate", "new folder", "new file", "new window", "new tab", "reopen tab",
    "previous tab", "next tab", "address bar", "bookmark bar", "status bar", "search bar",
    "main menu", "context menu", "toolbar", "navigation bar", "title bar", "scroll bar",
    "confirm", "okay", "ok", "yes", "no", "back button", "close button", "save button",
    "send button", "reply button", "delete button", "next page", "previous page", "first page",
    "last page", "top of page", "bottom of page", "left panel", "right panel", "side panel",
]

TYPE_TEXTS = [
    "hello", "hello world", "thank you", "test message", "good morning", "see you soon",
    "yes", "no", "okay", "done", "cancel", "maybe later", "on my way", "open the file",
    "save the document", "check the settings", "search for weather", "click the save button",
    "meeting at noon", "call me back", "look at this", "send the report",
]

NUMS = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen",
    "eighteen", "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy",
    "eighty", "ninety", "hundred",
]

WAKE = ["", "", "", "hey lupa", "hey lupa", "lupa"]


def w(wake, body):
    return f"{wake} {body}".strip()


def build(n, seed, voices_heldout=False):
    rng = random.Random(seed)
    out = []
    seen = set()
    while len(out) < n:
        kind = rng.choices(
            ["target", "app", "type", "number", "none", "scroll", "multi"],
            weights=[38, 18, 10, 6, 14, 6, 8],
        )[0]
        wake = rng.choice(WAKE)
        if kind == "target":
            verb = rng.choice(["click", "open", "close", "select", "delete", "search", "drag", "go to"])
            tgt = rng.choice(TARGETS)
            templ = rng.choice([
                "{v} {t}", "{v} the {t} button", "{v} {t} now", "please {v} {t}",
                "can you {v} {t}", "could you {v} {t}", "{v} {t} for me", "i want to {v} {t}",
                "go ahead and {v} {t}", "{v} the {t} item", "{v} {t} please",
            ])
            body = templ.format(v=verb, t=tgt)
            command = verb
        elif kind == "app":
            app = rng.choice(APPS)
            templ = rng.choice([
                "switch to {a}", "open {a}", "close {a}", "go back to {a}",
                "switch to the {a} window", "open {a} now", "launch {a}",
                "bring up {a}", "show me {a}", "switch to {a} please",
            ])
            body = templ.format(a=app)
            if templ.startswith("switch"):
                command = "switch"
            elif templ.startswith("close"):
                command = "close"
            else:
                command = "open"
        elif kind == "type":
            text = rng.choice(TYPE_TEXTS)
            templ = rng.choice([
                "type {x}", "type {x} now", "please type {x}", "type the text {x}",
                "type {x} for me", "type out {x}", "write {x}",
            ])
            body = templ.format(x=text)
            command = "type"
        elif kind == "number":
            num = rng.choice(NUMS)
            templ = rng.choice([
                "press {n}", "press the {n} key", "press {n} now", "select number {n}",
                "click number {n}", "press {n} please", "go to {n}",
            ])
            body = templ.format(n=num)
            command = "press"
        elif kind == "none":
            phrase = rng.choice([
                "undo", "undo that", "stop", "stop listening", "cancel", "cancel that",
                "send", "send it", "confirm", "confirm that", "go", "go back", "go back now",
                "back", "no", "yes", "okay", "continue", "finish", "next", "previous",
            ])
            body = phrase
            command = phrase.split()[0]
        elif kind == "scroll":
            phrase = rng.choice([
                "scroll down", "scroll up", "scroll down a page", "scroll up a page",
                "scroll down the page", "scroll up the page", "scroll down {n} lines",
                "scroll up {n} lines", "scroll to the top", "scroll to the bottom",
            ])
            body = phrase.format(n=rng.choice(NUMS[:21]))
            command = "scroll"
        else:
            a = rng.choice(TARGETS)
            b = rng.choice(TARGETS)
            app = rng.choice(APPS)
            body = rng.choice([
                "open {app} and click {a}",
                "click {a} then click {b}",
                "open {app} and search for {a}",
                "scroll down and click {a}",
                "click {a} and type hello",
                "open {app} then close {app}",
                "press enter and click {a}",
                "select {a} and delete it",
            ]).format(app=app, a=a, b=b)
            command = "multi"
        text = w(wake, body)
        text = " ".join(text.split())
        if not text or text in seen:
            continue
        seen.add(text)
        out.append(dict(text=text, kind=kind, command=command, variant="clean"))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--train", type=int, default=6000)
    ap.add_argument("--test", type=int, default=400)
    ap.add_argument("--seed", type=int, default=0)
    a = ap.parse_args()
    import os
    os.makedirs(a.out, exist_ok=True)
    train = build(a.train, a.seed)
    train_texts = {r["text"] for r in train}
    test = []
    seed = a.seed + 1000
    while len(test) < a.test:
        cand = build(a.test * 2, seed)
        seed += 1000
        for r in cand:
            if r["text"] not in train_texts and r["text"] not in {x["text"] for x in test}:
                test.append(r)
                if len(test) >= a.test:
                    break
    for split, rows in [("train", train), ("test", test)]:
        with open(f"{a.out}/{split}.jsonl", "w") as f:
            for i, r in enumerate(rows):
                r["id"] = f"{split}_{i:06d}"
                f.write(json.dumps(r) + "\n")
        print(f"{split}: {len(rows)} texts -> {a.out}/{split}.jsonl")


if __name__ == "__main__":
    main()

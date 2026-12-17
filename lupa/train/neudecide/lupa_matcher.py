import difflib
import re

LABELS = ["Save", "Cancel", "Close", "Settings", "Open", "File", "Edit", "View", "Send", "Back", "Next", "Help"]
APPS = ["browser", "terminal", "files", "editor", "chat", "music", "settings", "mail"]
CHORDS = ["ctrl+c", "ctrl+v", "ctrl+s", "ctrl+z", "ctrl+a", "alt+tab", "super", "enter", "escape", "ctrl+w"]


def norm(s):
    s = s.lower().replace("'", "")
    s = re.sub(r"[^a-z0-9+ ]+", " ", s)
    return re.sub(r"\s+", " ", s).strip()


def fuzzy(cand, choices, cutoff=0.72):
    best = None
    best_score = 0.0
    for c in choices:
        score = difflib.SequenceMatcher(None, cand, c.lower()).ratio()
        if score > best_score:
            best_score = score
            best = c
    return best if best_score >= cutoff else None


def match_key(n):
    s = re.sub(r"^(please )?(press|hit|push) (the )?", "", n)
    s = re.sub(r" (key|keys)$", "", s)
    s = re.sub(r" to (copy|paste|save|undo|redo|select all|cut|close)$", "", s)
    if s in ("enter",):
        return "enter"
    if s in ("escape", "esc"):
        return "escape"
    if s in ("super", "super key", "windows", "windows key", "meta"):
        return "super"
    if s in ("alt tab", "alt+tab", "alt tab keys"):
        return "alt+tab"
    m = re.match(r"^(control|ctrl) ([a-z])$", s)
    if m:
        chord = f"ctrl+{m.group(2)}"
        return chord if chord in CHORDS else None
    return None


def match(transcript):
    n = norm(transcript)
    if not n:
        return None
    key = match_key(n)
    if key:
        return {"name": "press_key", "arguments": {"chord": key}}
    m = re.match(r"^scroll all the way (up|down)$", n)
    if m:
        return {"name": "scroll", "arguments": {"direction": m.group(1), "amount": "large"}}
    m = re.match(r"^scroll (?:the )?(?:page |view |screen )?(up|down)(?: (.*))?$", n)
    if m:
        rest = m.group(2) or ""
        if re.search(r"\b(small|slightly|little|bit)\b", rest):
            amount = "small"
        elif re.search(r"\b(lot|large|way|far|all)\b", rest):
            amount = "large"
        elif not rest:
            amount = "small"
        else:
            return None
        return {"name": "scroll", "arguments": {"direction": m.group(1), "amount": amount}}
    if re.match(r"^((go to|take me to|return to|navigate to|back to) (the )?(previous|last) (page|view))$", n):
        return {"name": "go_back", "arguments": {}}
    if re.match(r"^(go back|back|return|previous page|previous view|navigate back|go backwards|step back|move back|take me back)(\b|$)", n):
        return {"name": "go_back", "arguments": {}}
    if n in ("back", "back please", "go back", "go back please", "go back now", "return", "return now", "return to the last page", "previous page", "previous view", "go backwards"):
        return {"name": "go_back", "arguments": {}}
    m = re.match(r"^(click|press|tap|hit|select) (on )?(the )?(.+?)( button| label)?$", n)
    if m:
        cand = m.group(4).strip()
        label = fuzzy(cand, LABELS)
        if label:
            return {"name": "click", "arguments": {"target": label}}
    m = re.match(r"^(switch|change|go|focus|jump|bring up|move) (to )?(the )?(.+?)( window)?$", n)
    if m:
        cand = re.sub(r" (app|application)$", "", m.group(4).strip())
        app = fuzzy(cand, APPS)
        if app:
            return {"name": "switch_window", "arguments": {"name": app}}
    m = re.match(r"^(open|launch|start|run) (the )?(.+?)( app| application| window)?$", n)
    if m:
        cand = m.group(3).strip()
        app = fuzzy(cand, APPS)
        if app:
            return {"name": "open_app", "arguments": {"name": app}}
    m = re.match(r"^(type|write|enter) (out )?(the text )?(.+)$", n)
    if m:
        text = m.group(4).strip()
        return {"name": "type_text", "arguments": {"text": text}}
    if re.match(r"^(please )?(stop|halt|abort|cease|quit)\b", n) or n in ("cancel the task", "abort the action", "abort everything", "stop the operation"):
        return {"name": "stop", "arguments": {}}
    yes = {"yes", "yeah", "yep", "yes please", "yes go ahead", "confirm", "confirmed", "yes do it", "affirmative", "sure", "go ahead", "okay", "ok", "do it", "yes proceed"}
    no = {"no", "nope", "no thanks", "no thank you", "do not do it", "dont do it", "negative", "no i do not", "do not proceed", "no way", "deny", "decline", "no i dont"}
    if n in yes:
        return {"name": "confirm", "arguments": {"answer": "yes"}}
    if n in no:
        return {"name": "confirm", "arguments": {"answer": "no"}}
    return None

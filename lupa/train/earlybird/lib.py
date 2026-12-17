import re

SR = 16000
SR_IN = 24000
CHUNK = 1280
MIN_HEARD = 0.10
END_PAUSE = 0.16
TRAIL = ",;:.?!\""


def norm(s):
    s = s.lower().replace("\u2019", "'").replace("-", " ")
    s = re.sub(r"[^a-z0-9' ]+", " ", s)
    s = re.sub(r"(?<![a-z0-9])'|'(?![a-z0-9])", " ", s)
    return " ".join(s.split())


def speech_end(audio, start, end, thr, win=0.010, min_trim=0.04, sr_in=SR_IN):
    a, b = int(start * sr_in), int(end * sr_in)
    w = int(win * sr_in)
    seg = audio[a:b]
    if len(seg) < 2 * w:
        return end
    n = len(seg) // w
    rms = (seg[: n * w].reshape(n, w) ** 2).mean(1) ** 0.5
    loud = (rms > thr).nonzero()[0]
    if len(loud) == 0:
        return end
    t = start + (loud[-1] + 1) * win
    return t if end - t >= min_trim else end


def kokoro_word_times(tokens, audio):
    import numpy as np
    peak = float((audio ** 2).mean() ** 0.5) or 1.0
    thr = peak * 10 ** (-30 / 20)
    words, cur = [], None
    for tk in tokens:
        w = norm(tk.text)
        if w and tk.start_ts is not None and tk.end_ts is not None:
            if cur is None:
                cur = dict(w=w, start=tk.start_ts, end_raw=tk.end_ts)
            else:
                cur["w"] += w
                cur["end_raw"] = tk.end_ts
        elif w:
            return None
        if tk.whitespace and cur is not None:
            words.append(cur)
            cur = None
    if cur is not None:
        words.append(cur)
    for x in words:
        x["end"] = round(float(speech_end(audio, x["start"], x["end_raw"], thr)), 4)
        x["start"], x["end_raw"] = round(float(x["start"]), 4), round(float(x["end_raw"]), 4)
    return words


def emit_times(words, lead, min_heard=None):
    mh = MIN_HEARD if min_heard is None else min_heard
    return [max(w["start"] + min(0.5 * (w["end"] - w["start"]), mh), w["end"] - lead) for w in words]


def n_due(emit, t):
    k = 0
    while k < len(emit) and emit[k] <= t + 1e-6:
        k += 1
    return k


def pieces(row):
    ps = row["text"].split()
    if len(ps) != len(row["words"]) or any(norm(p) != w["w"] for p, w in zip(ps, row["words"])):
        return None
    return ps


class Utt:
    def __init__(self, row, tok, lead, cache=None, min_heard=None):
        self.ps = pieces(row)
        self.ok = self.ps is not None
        if not self.ok:
            return
        cache = {} if cache is None else cache

        def enc(s):
            if s not in cache:
                cache[s] = tok(s, add_special_tokens=False).input_ids
            return cache[s]

        self.full = [enc(p) for p in self.ps]
        self.bare = [enc(p.rstrip(TRAIL)) for p in self.ps]
        self.emit = emit_times(row["words"], lead, min_heard)
        self.end = row["words"][-1]["end"]

    def target(self, t, ghost=0):
        n = len(self.ps)
        k = n_due(self.emit, t)
        if k == 0:
            heard = []
        elif k == n and t >= self.end + END_PAUSE - 1e-6:
            heard = [i for p in self.full for i in p]
        else:
            heard = [i for p in self.full[: k - 1] for i in p] + self.bare[k - 1]
        g = []
        if ghost:
            nxt = self.bare[k: k + ghost]
            g = [i for p in nxt for i in p]
        return heard, g, k


def matched(hyp, ref):
    import numpy as np
    m, n = len(hyp), len(ref)
    if not m or not n:
        return []
    vocab = {w: i for i, w in enumerate(dict.fromkeys(hyp + ref))}
    h = np.array([vocab[w] for w in hyp])
    r = np.array([vocab[w] for w in ref])
    ar = np.arange(n + 1)
    D = np.empty((m + 1, n + 1), dtype=np.int32)
    D[0] = ar
    for i in range(1, m + 1):
        y = np.empty(n + 1, dtype=np.int32)
        y[0] = i
        y[1:] = np.minimum(D[i - 1, :-1] + (r != h[i - 1]), D[i - 1, 1:] + 1)
        D[i] = np.minimum.accumulate(y - ar) + ar
    i, j, out = m, int(np.argmin(D[m])), []
    while i > 0 and j > 0:
        if D[i, j] == D[i - 1, j - 1] + (h[i - 1] != r[j - 1]):
            if h[i - 1] == r[j - 1]:
                out.append(j - 1)
            i -= 1
            j -= 1
        elif D[i, j] == D[i - 1, j] + 1:
            i -= 1
        else:
            j -= 1
    return out


def score_utt(partials, ref_words):
    ref = [w["w"] for w in ref_words]
    n = len(ref)
    first = [None] * n
    stable = [None] * n
    prev, erased = [], 0
    for t, text in partials:
        hyp = norm(text).split()
        lcp = 0
        while lcp < min(len(prev), len(hyp)) and prev[lcp] == hyp[lcp]:
            lcp += 1
        erased += len(prev) - lcp
        prev = hyp
        ok = set(matched(hyp, ref))
        for i in range(n):
            if i in ok:
                if first[i] is None:
                    first[i] = t
                if stable[i] is None:
                    stable[i] = t
            else:
                stable[i] = None
    ends = [w.get("end") for w in ref_words]
    return (
        [None if f is None or e is None else f - e for f, e in zip(first, ends)],
        [None if s is None or e is None else s - e for s, e in zip(stable, ends)],
        erased,
    )

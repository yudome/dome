import argparse
import json
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from lib import SR, norm, speech_end

VOICES = [
    ("en_GB-vctk-medium", 109, "VCTK (CC BY 4.0)"),
    ("en_US-libritts_r-medium", 904, "LibriTTS-R (CC BY 4.0)"),
]
TEST_SPEAKERS = {
    "en_GB-vctk-medium": list(range(100, 109)),
    "en_US-libritts_r-medium": list(range(850, 904)),
}


def word_times(al,
               text, sr):
    words_expected = norm(text).split()
    cum = []
    s = 0
    for x in al:
        n = int(x.num_samples)
        cum.append((x.phoneme, s, s + n))
        s += n
    groups = [[]]
    for ph, st, en in cum:
        if ph == " ":
            groups.append([])
        elif ph not in ("^", "$"):
            groups[-1].append((st, en))
    if len(groups) != len(words_expected) or any(not g for g in groups):
        return None, None, None
    spans = [(g[0][0] / sr, g[-1][1] / sr) for g in groups]
    return words_expected, spans, s


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--texts", required=True)
    ap.add_argument("--split", choices=["train", "test"], required=True)
    ap.add_argument("--voices-dir", default=os.path.join(HERE, "piper_voices"))
    ap.add_argument("--n", type=int, default=0)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--flac", action="store_true")
    a = ap.parse_args()
    import numpy as np
    import soundfile as sf
    import soxr
    from piper_tts import PiperVoice
    from piper_tts.config import SynthesisConfig

    texts = [json.loads(l) for l in open(a.texts) if l.strip()]
    if a.n:
        texts = texts[: a.n]
    rng = random.Random(a.seed)
    voices = {}
    for name, nspk, src in VOICES:
        p = os.path.join(a.voices_dir, name + ".onnx")
        if os.path.exists(p):
            voices[name] = (PiperVoice.load(p), nspk, src)
    if not voices:
        raise SystemExit("no piper voices in " + a.voices_dir)
    names = list(voices)
    os.makedirs(f"{a.out}/audio", exist_ok=True)
    mpath = f"{a.out}/manifest.jsonl"
    done = {json.loads(l)["id"] for l in open(mpath)} if os.path.exists(mpath) else set()
    ext = "flac" if a.flac else "wav"
    kept = len(done)
    secs = 0.0
    t0 = time.time()
    speed_choices = [0.85, 0.95, 1.0, 1.05, 1.15] if a.split == "train" else [0.9, 1.0, 1.1]
    with open(mpath, "a") as mf:
        for i, row in enumerate(texts):
            uid = f"piper_{a.split}_{i:06d}"
            if uid in done:
                continue
            name = names[i % len(names)]
            v, nspk, src = voices[name]
            sid = rng.randrange(nspk)
            if a.split == "test":
                held = TEST_SPEAKERS.get(name)
                if held:
                    sid = held[i % len(held)]
            speed = rng.choice(speed_choices)
            sc = SynthesisConfig(speaker_id=sid, length_scale=1.0 / speed, noise_scale=0.667, noise_w_scale=0.8)
            chunks = list(v.synthesize(row["text"], syn_config=sc, include_alignments=True))
            if len(chunks) != 1 or chunks[0].phoneme_alignments is None:
                continue
            ch = chunks[0]
            sr = ch.sample_rate
            expected, spans, total = word_times(ch.phoneme_alignments, row["text"], sr)
            if spans is None:
                continue
            audio = ch.audio_float_array.astype(np.float32)
            peak = float((audio ** 2).mean() ** 0.5) or 1.0
            thr = peak * 10 ** (-30 / 20)
            words = []
            for w, (st, en) in zip(expected, spans):
                end_trim = speech_end(audio, st, en, thr, sr_in=sr)
                words.append(dict(w=w, start=round(st, 4), end_raw=round(en, 4), end=round(float(end_trim), 4)))
            x = soxr.resample(audio, sr, SR).astype(np.float32)
            rel = f"audio/{uid}.{ext}"
            sf.write(f"{a.out}/{rel}", np.clip(x, -1, 1), SR, subtype="PCM_16")
            dur = len(x) / SR
            secs += dur
            kept += 1
            mf.write(json.dumps(dict(
                id=uid, audio=rel, text=row["text"], kind=row.get("kind", ""),
                command=row.get("command", ""), voice=f"{name}:{sid}", speaker_id=sid, speed=speed,
                dur=round(dur, 3), words=words,
                tts_engine="piper-tts-1.9.2", tts_license="voice model MIT; voice data " + src,
                voice_source=f"rhasspy/piper-voices/{name}/{src}",
            )) + "\n")
            mf.flush()
            if kept % 200 == 0:
                el = time.time() - t0
                print(f"{kept} utts {secs/3600:.2f} h {el:.0f}s {secs/el:.1f}x RT", flush=True)
    print(f"done: {kept} utts, {secs/3600:.2f} h", flush=True)


if __name__ == "__main__":
    main()

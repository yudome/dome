import argparse
import json
import os
import random
import sys
import time
import warnings

warnings.filterwarnings("ignore")

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

TRAIN_VOICES = [
    "af_alloy", "af_aoede", "af_bella", "af_heart", "af_jessica", "af_kore", "af_nicole",
    "af_nova", "af_river", "af_sarah", "af_sky", "am_adam", "am_echo", "am_eric",
    "am_fenrir", "am_liam", "am_onyx", "am_puck", "am_santa", "bf_alice", "bf_isabella",
    "bf_lily", "bm_daniel", "bm_fable", "bm_george", "bm_lewis",
]
TEST_VOICES = ["am_michael", "bf_emma"]
TRAIN_SPEEDS = [0.85, 0.95, 1.0, 1.05, 1.15, 1.25]
TEST_SPEEDS = [0.9, 1.0, 1.1]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--texts", required=True)
    ap.add_argument("--split", choices=["train", "test"], required=True)
    ap.add_argument("--n", type=int, default=0)
    ap.add_argument("--voices")
    ap.add_argument("--speeds")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--device", default="cuda")
    ap.add_argument("--flac", action="store_true")
    ap.add_argument("--shard", default="0/1")
    a = ap.parse_args()
    import numpy as np
    import soxr
    import soundfile as sf
    import torch
    from kokoro import KPipeline
    from lib import SR, SR_IN, kokoro_word_times, norm

    voices = a.voices.split(",") if a.voices else (TRAIN_VOICES if a.split == "train" else TEST_VOICES)
    speeds = [float(s) for s in a.speeds.split(",")] if a.speeds else (TRAIN_SPEEDS if a.split == "train" else TEST_SPEEDS)
    texts = [json.loads(l) for l in open(a.texts) if l.strip()]
    if a.n:
        texts = texts[: a.n]
    rng = random.Random(a.seed)
    os.makedirs(f"{a.out}/audio", exist_ok=True)
    mpath = f"{a.out}/manifest.jsonl"
    done = {json.loads(l)["id"] for l in open(mpath)} if os.path.exists(mpath) else set()
    pipes = {}
    base = None
    t0 = time.time()
    secs = 0.0
    kept = len(done)
    ext = "flac" if a.flac else "wav"
    shard_i, shard_n = [int(x) for x in a.shard.split("/")]
    with open(mpath, "a") as mf:
        for i, row in enumerate(texts):
            if i % shard_n != shard_i:
                continue
            uid = row["id"]
            if uid in done:
                continue
            voice = voices[i % len(voices)]
            speed = speeds[rng.randrange(len(speeds))]
            lc = voice[0]
            if lc not in pipes:
                pipes[lc] = KPipeline(
                    lang_code=lc, device=a.device, repo_id="hexgrad/Kokoro-82M",
                    model=base.model if base else True,
                )
                base = base or pipes[lc]
            res = list(pipes[lc](row["text"], voice=voice, speed=speed))
            if len(res) != 1 or res[0].audio is None or not res[0].tokens:
                continue
            audio = res[0].audio.cpu().float().numpy()
            words = kokoro_word_times(res[0].tokens, audio)
            if not words or [x["w"] for x in words] != norm(row["text"]).split():
                continue
            x = soxr.resample(audio, SR_IN, SR).astype(np.float32)
            rel = f"audio/{uid}.{ext}"
            sf.write(f"{a.out}/{rel}", np.clip(x, -1, 1), SR, subtype="PCM_16")
            dur = len(x) / SR
            secs += dur
            kept += 1
            mf.write(json.dumps(dict(
                id=uid, audio=rel, text=row["text"], kind=row.get("kind", ""),
                command=row.get("command", ""), voice=voice, speed=speed,
                dur=round(dur, 3), words=words,
                tts_engine="kokoro-0.9.4/Kokoro-82M", tts_license="Apache-2.0",
                voice_source=f"hexgrad/Kokoro-82M voices/{voice}",
            )) + "\n")
            mf.flush()
            if kept % 200 == 0:
                el = time.time() - t0
                print(f"{kept} utts {secs/3600:.2f} h {el:.0f}s {secs/el:.1f}x RT", flush=True)
    print(f"done: {kept} utts, {secs/3600:.2f} h", flush=True)


if __name__ == "__main__":
    main()

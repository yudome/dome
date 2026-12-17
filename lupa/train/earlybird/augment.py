import argparse
import json
import os
import sys
from pathlib import Path

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data")))
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from lib import SR


def load_rirs(path):
    import numpy as np
    if path and os.path.exists(path):
        r = np.load(path, mmap_mode="r")
        return np.asarray(r, dtype=np.float32)
    rng = np.random.default_rng(0)
    out = []
    t = np.arange(SR) / SR
    for _ in range(64):
        decay = rng.uniform(0.15, 0.6)
        h = rng.normal(size=SR).astype(np.float32) * np.exp(-t / decay)
        h[0] = 3.0
        out.append(h)
    return np.stack(out)


def load_noise(path):
    import numpy as np
    if path and os.path.exists(path):
        return np.load(path, mmap_mode="r")
    return None


def get_noise(pool, n, rng):
    import numpy as np
    if pool is not None and len(pool) > n:
        off = int(rng.integers(0, len(pool) - n))
        x = np.asarray(pool[off: off + n], dtype=np.float32)
        if np.isfinite(x).all():
            return x
    return rng.normal(size=n).astype(np.float32)


def eq(x, rng):
    import numpy as np
    from scipy.signal import butter, sosfilt
    lo = float(rng.uniform(60, 140))
    hi = float(rng.uniform(5200, 7800))
    sos = butter(2, [lo, hi], btype="bandpass", fs=SR, output="sos")
    return sosfilt(sos, x).astype(np.float32)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("clean_dir")
    ap.add_argument("out")
    ap.add_argument("--variants", type=int, default=2)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--noise-pool", default=str(LUPA_DATA / "train" / "cache" / "livekit-wakeword" / "pools" / "noise.npy"))
    ap.add_argument("--rir-pool", default=str(LUPA_DATA / "train" / "cache" / "livekit-wakeword" / "pools" / "rirs.npy"))
    ap.add_argument("--flac", action="store_true")
    a = ap.parse_args()
    import numpy as np
    import soundfile as sf
    import soxr
    from scipy.signal import fftconvolve

    rng = np.random.default_rng(a.seed)
    rows = [json.loads(l) for l in open(f"{a.clean_dir}/manifest.jsonl") if l.strip()]
    noise = load_noise(a.noise_pool)
    rirs = load_rirs(a.rir_pool)
    os.makedirs(f"{a.out}/audio", exist_ok=True)
    mpath = f"{a.out}/manifest.jsonl"
    done = {json.loads(l)["id"] for l in open(mpath)} if os.path.exists(mpath) else set()
    ext = "flac" if a.flac else "wav"
    kept = 0
    secs = 0.0
    with open(mpath, "a") as mf:
        for r in rows:
            uid0 = r["id"]
            if all(f"{uid0}_aug{k}" in done for k in range(a.variants)):
                continue
            x0, sr = sf.read(f"{a.clean_dir}/{r['audio']}", dtype="float32")
            assert sr == SR
            for k in range(a.variants):
                uid = f"{uid0}_aug{k}"
                if uid in done:
                    continue
                x = x0.copy()
                words = [dict(w) for w in r["words"]]
                tags = []
                speed = 1.0
                if rng.random() < 0.35:
                    speed = float(rng.choice([0.9, 0.95, 1.05, 1.1]))
                    y = soxr.resample(x, SR, SR / speed).astype(np.float32)
                    ratio = len(y) / len(x)
                    x = y
                    for wd in words:
                        for key in ("start", "end", "end_raw"):
                            if key in wd:
                                wd[key] = round(wd[key] * ratio, 4)
                    tags.append(f"speed{speed}")
                if rng.random() < 0.5:
                    idx = int(rng.integers(0, len(rirs)))
                    rir = rirs[idx].astype(np.float32)
                    rir = rir / (np.sqrt((rir ** 2).sum()) + 1e-6)
                    wet = fftconvolve(x, rir, mode="full")[: len(x) + int(0.08 * SR)]
                    x = wet.astype(np.float32)
                    tags.append("rir")
                if rng.random() < 0.7:
                    n = len(x)
                    nz = get_noise(noise, n, rng)
                    p = float((x ** 2).mean()) + 1e-9
                    snr = float(rng.uniform(8, 35))
                    x = x + nz * ((p / (10 ** (snr / 10))) ** 0.5)
                    tags.append(f"noise{int(snr)}")
                if rng.random() < 0.7:
                    x = eq(x, rng)
                    tags.append("eq")
                gain = 10 ** (rng.uniform(-12, 3) / 20)
                x = x * gain
                peak = float(np.abs(x).max())
                if peak > 0.99:
                    x = x * (0.99 / peak)
                dur = len(x) / SR
                rel = f"audio/{uid}.{ext}"
                sf.write(f"{a.out}/{rel}", np.clip(x, -1, 1), SR, subtype="PCM_16")
                row = dict(r)
                row.update(id=uid, audio=rel, clean_id=uid0, dur=round(dur, 3), words=words,
                           variant="+".join(tags) or "gain")
                mf.write(json.dumps(row) + "\n")
                mf.flush()
                kept += 1
                secs += dur
            if kept and kept % 500 < a.variants:
                print(f"aug {kept} utts {secs/3600:.2f} h", flush=True)
    print(f"done: {kept} utts, {secs/3600:.2f} h", flush=True)


if __name__ == "__main__":
    main()

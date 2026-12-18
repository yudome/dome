import argparse
import json
import math
import os
import sys
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, str(Path(HERE).parent))
sys.path.insert(0, HERE)
import paths
from lib import SR

WORK = paths.train() / "earlybird"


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


def rms(x):
    import numpy as np
    x = np.asarray(x, dtype=np.float64)
    return float(np.sqrt((x * x).mean()))


def get_noise(pool, n, rng, stats):
    import numpy as np
    if pool is not None and len(pool) > n:
        for _ in range(32):
            off = int(rng.integers(0, len(pool) - n))
            x = np.asarray(pool[off: off + n], dtype=np.float32)
            if not np.isfinite(x).all():
                continue
            r = rms(x)
            if r < 1e-3:
                stats["silent"] += 1
                continue
            return x / r
    stats["fallback"] += 1
    return rng.normal(size=n).astype(np.float32)


def eq(x, rng):
    import numpy as np
    from scipy.signal import butter, sosfilt
    lo = float(rng.uniform(60, 140))
    hi = float(rng.uniform(5200, 7800))
    sos = butter(2, [lo, hi], btype="bandpass", fs=SR, output="sos")
    return sosfilt(sos, x).astype(np.float32)


def mic(x, rng):
    from scipy.signal import butter, sosfilt
    kind = int(rng.integers(0, 4))
    if kind == 0:
        sos = butter(2, [250.0, 3400.0], btype="bandpass", fs=SR, output="sos")
    elif kind == 1:
        sos = butter(2, float(rng.uniform(2800, 6500)), btype="lowpass", fs=SR, output="sos")
    elif kind == 2:
        sos = butter(2, float(rng.uniform(100, 400)), btype="highpass", fs=SR, output="sos")
    else:
        sos = butter(1, float(rng.uniform(200, 500)), btype="highpass", fs=SR, output="sos")
    return sosfilt(sos, x).astype("float32")


def add_competing_speech(x, rows, uid0, clean_dir, rng, tags):
    import numpy as np
    import soundfile as sf
    if len(rows) < 2 or rng.random() >= 0.18:
        return x
    j = int(rng.integers(0, len(rows) - 1))
    if rows[j]["id"] == uid0:
        j += 1
    other = rows[j]
    try:
        y, sr = sf.read(f"{clean_dir}/{other['audio']}", dtype="float32")
    except Exception:
        return x
    if sr != SR or len(y) < SR // 10:
        return x
    if len(y) < len(x):
        y = np.tile(y, int(np.ceil(len(x) / len(y))))
    off = int(rng.integers(0, len(y) - len(x) + 1))
    y = y[off: off + len(x)]
    px = float((x * x).mean()) + 1e-9
    py = float((y * y).mean()) + 1e-9
    cs_snr = float(rng.uniform(5, 18))
    x = x + y * ((px / (10 ** (cs_snr / 10))) / py) ** 0.5
    tags.append(f"cspeech{int(cs_snr)}")
    return x.astype(np.float32)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("clean_dir")
    ap.add_argument("out")
    ap.add_argument("--variants", type=int, default=2)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--noise-pool", default=str(paths.train() / "cache" / "livekit-wakeword" / "pools" / "noise.npy"))
    ap.add_argument("--rir-pool", default=str(paths.train() / "cache" / "livekit-wakeword" / "pools" / "rirs.npy"))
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
    stats = {"silent": 0, "fallback": 0, "snr_checked": 0, "snr_max_err": 0.0}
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
                snr_db = None
                snr_target_db = None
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
                    x = eq(x, rng)
                    tags.append("eq")
                if rng.random() < 0.35:
                    x = mic(x, rng)
                    tags.append("mic")
                x = add_competing_speech(x, rows, uid0, a.clean_dir, rng, tags)
                if rng.random() < 0.85:
                    n = len(x)
                    nz = get_noise(noise, n, rng, stats)
                    if rng.random() < 0.35:
                        nz2 = get_noise(noise, n, rng, stats)
                        nz = nz + float(rng.uniform(0.5, 1.0)) * nz2
                        nz = nz / (rms(nz) + 1e-12)
                    p = float((x ** 2).mean()) + 1e-9
                    snr = float(rng.uniform(8, 35))
                    scaled = nz * ((p / (10 ** (snr / 10))) ** 0.5)
                    x = x + scaled
                    achieved = 10 * math.log10(p / (float((scaled ** 2).mean()) + 1e-12))
                    assert abs(achieved - snr) <= 1.0, (achieved, snr)
                    stats["snr_checked"] += 1
                    stats["snr_max_err"] = max(stats["snr_max_err"], abs(achieved - snr))
                    snr_db = round(achieved, 3)
                    snr_target_db = round(snr, 3)
                    tags.append(f"noise{int(snr)}")
                gain = 10 ** (rng.uniform(-12, 3) / 20)
                x = x * gain
                if rng.random() < 0.15:
                    drive = 10 ** (rng.uniform(4, 14) / 20)
                    ceil = float(rng.uniform(0.3, 0.8))
                    x = np.clip(x * drive, -ceil, ceil).astype(np.float32)
                    tags.append("clip")
                peak = float(np.abs(x).max())
                if peak > 0.99:
                    x = x * (0.99 / peak)
                dur = len(x) / SR
                rel = f"audio/{uid}.{ext}"
                sf.write(f"{a.out}/{rel}", np.clip(x, -1, 1), SR, subtype="PCM_16")
                row = dict(r)
                row.update(id=uid, audio=rel, clean_id=uid0, dur=round(dur, 3), words=words,
                           variant="+".join(tags) or "gain")
                if snr_db is not None:
                    row["snr_target_db"] = snr_target_db
                    row["snr_db"] = snr_db
                mf.write(json.dumps(row) + "\n")
                mf.flush()
                kept += 1
                secs += dur
            if kept and kept % 500 < a.variants:
                print(f"aug {kept} utts {secs/3600:.2f} h", flush=True)
    print(f"done: {kept} utts, {secs/3600:.2f} h, snr_checked {stats['snr_checked']} max_err {stats['snr_max_err']:.4f} silent_rejected {stats['silent']} fallback {stats['fallback']}", flush=True)


if __name__ == "__main__":
    main()

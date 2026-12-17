import argparse
import io
import json
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from lib import norm


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("parquet")
    ap.add_argument("out")
    ap.add_argument("--n", type=int, default=500)
    ap.add_argument("--skip", type=int, default=0)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--max-dur", type=float, default=25.0)
    ap.add_argument("--flac", action="store_true")
    a = ap.parse_args()
    import pyarrow.parquet as pq
    import soundfile as sf

    rows = pq.read_table(a.parquet, columns=["id", "sex", "transcript", "words"]).to_pylist()
    audio = pq.read_table(a.parquet, columns=["audio"]).column("audio")
    order = list(range(len(rows)))
    random.Random(a.seed).shuffle(order)
    os.makedirs(f"{a.out}/audio", exist_ok=True)
    mpath = f"{a.out}/manifest.jsonl"
    done = {json.loads(l)["id"] for l in open(mpath)} if os.path.exists(mpath) else set()
    if a.n and len(done) >= a.n:
        print(f"already have {len(done)} utts in {a.out}")
        return
    ext = "flac" if a.flac else "wav"
    kept = 0
    secs = 0.0
    skipped = 0
    with open(mpath, "a") as mf:
        for idx in order:
            if a.n and len(done) + kept >= a.n:
                break
            if idx < a.skip:
                continue
            r = rows[idx]
            uid = r["id"]
            if uid in done:
                continue
            words = [dict(w=norm(w["word"]), start=w["start"], end=w["end"]) for w in r["words"] if norm(w["word"])]
            if [w["w"] for w in words] != norm(r["transcript"]).split():
                skipped += 1
                continue
            x, sr = sf.read(io.BytesIO(audio[idx]["bytes"].as_py()), dtype="int16")
            if sr != 16000 or x.ndim != 1 or len(x) / sr > a.max_dur:
                skipped += 1
                continue
            rel = f"audio/{uid}.{ext}"
            sf.write(f"{a.out}/{rel}", x, sr, subtype="PCM_16")
            mf.write(json.dumps(dict(id=uid, audio=rel, text=r["transcript"], voice=r["sex"],
                                     dur=round(len(x) / sr, 3), words=words)) + "\n")
            kept += 1
            secs += len(x) / sr
            if kept % 500 == 0:
                print(f"{kept} utts {secs/3600:.2f} h", flush=True)
    print(f"done: {kept} utts, {secs/3600:.2f} h, skipped {skipped}", flush=True)


if __name__ == "__main__":
    main()

import argparse
import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from lib import norm, score_utt


def metrics(rows):
    import numpy as np
    from jiwer import wer
    first, stable, erased, nref, ntimed = [], [], 0, 0, 0
    refs, hyps = [], []
    exact = 0
    audio_s = 0.0
    for row, partials, final, dur in rows:
        f, s, e = score_utt(partials, row["words"])
        first += f
        stable += s
        erased += e
        nref += len(row["words"])
        ntimed += sum("end" in w for w in row["words"])
        refs.append(norm(row["text"]) or "x")
        hyps.append(norm(final) or "")
        exact += int(refs[-1] == hyps[-1])
        audio_s += dur
    got = np.array([x for x in first if x is not None]) * 1e3
    stab = np.array([x for x in stable if x is not None]) * 1e3
    found = len(got) / ntimed * 100 if ntimed else float("nan")
    if not len(got):
        got = stab = np.array([float("nan")])
    return dict(
        utts=len(rows),
        words=nref,
        wer=round(wer(refs, hyps) * 100, 3),
        exact_match=round(exact / max(1, len(rows)) * 100, 2),
        found_pct=round(found, 2),
        first_med_ms=round(float(np.median(got)), 1),
        first_p95_ms=round(float(np.percentile(got, 95)), 1),
        ahead_pct=round(float((got < 0).mean() * 100), 2),
        stable_med_ms=round(float(np.median(stab)), 1),
        stable_p95_ms=round(float(np.percentile(stab, 95)), 1),
        revisions_per_word=round(erased / max(1, nref), 3),
        audio_s=round(audio_s, 2),
    )


def worker(model_dir, data, rows, out_path, threads, device, guess, onnx_dir=""):
    import soundfile as sf
    t0 = time.time()
    if onnx_dir:
        from export import OnnxStream
        onx = OnnxStream(onnx_dir, tok_dir=model_dir, threads=threads or 1, guess=guess)
        with open(out_path, "w") as f:
            for i, r in enumerate(rows):
                x, sr = sf.read(f"{data}/{r['audio']}", dtype="float32")
                assert sr == 16000
                ups = onx.updates(x)
                partials = [[u[0], u[1]] for u in ups]
                final = ups[-1][1] if ups else ""
                row = dict(id=r["id"], partials=partials, final=final, dur=len(x) / 16000)
                f.write(json.dumps(row) + "\n")
                if (i + 1) % 25 == 0:
                    print(f"{os.path.basename(out_path)} {i+1}/{len(rows)} {time.time()-t0:.0f}s", flush=True)
        return
    import torch
    if threads:
        torch.set_num_threads(threads)
    from transformers import AutoTokenizer, MoonshineStreamingForConditionalGeneration
    from earlybird import Earlybird
    torch.set_grad_enabled(False)
    m = MoonshineStreamingForConditionalGeneration.from_pretrained(model_dir).to(device).eval()
    tok = AutoTokenizer.from_pretrained(model_dir)
    eb = Earlybird(m, tok)
    with open(out_path, "w") as f:
        for i, r in enumerate(rows):
            x, sr = sf.read(f"{data}/{r['audio']}", dtype="float32")
            assert sr == 16000
            ups = eb.updates(x, guess=guess)
            partials = [[u.time, u.text] for u in ups]
            final = ups[-1].text if ups else ""
            row = dict(id=r["id"], partials=partials, final=final, dur=len(x) / 16000)
            f.write(json.dumps(row) + "\n")
            if (i + 1) % 25 == 0:
                print(f"{os.path.basename(out_path)} {i+1}/{len(rows)} {time.time()-t0:.0f}s", flush=True)


def batch_eval(model_dir, data, rows, out_path, device, streaming, batch_size, tok_per_s, tail):
    import numpy as np
    import soundfile as sf
    import torch
    from transformers import AutoProcessor, MoonshineStreamingForConditionalGeneration
    torch.set_grad_enabled(False)
    model = MoonshineStreamingForConditionalGeneration.from_pretrained(model_dir).to(device).eval()
    proc = AutoProcessor.from_pretrained(model_dir)
    SR = 16000
    t0 = time.time()
    out = {}
    if streaming:
        for n, r in enumerate(rows):
            x, sr = sf.read(f"{data}/{r['audio']}", dtype="float32")
            assert sr == SR
            step = 1280
            ends = [e for e in range(step, len(x), step) if e >= 240 * SR // 1000] + [len(x)]
            texts = []
            for b in range(0, len(ends), batch_size):
                es = ends[b: b + batch_size]
                inp = proc([x[:e] for e in es], sampling_rate=SR, return_tensors="pt", padding=True)
                inp = {k: v.to(device) for k, v in inp.items()}
                ids = model.generate(**inp, max_new_tokens=int(es[-1] / SR * tok_per_s) + 4, do_sample=False)
                for e, row in zip(es, ids.cpu()):
                    row = row[: int(e / SR * tok_per_s) + 5]
                    texts.append(proc.decode(row, skip_special_tokens=True).strip())
            partials = [[0.0, ""]]
            for e, t in zip(ends, texts):
                if t != partials[-1][1]:
                    partials.append([round(e / SR, 3), t])
            out[r["id"]] = dict(id=r["id"], partials=partials, final=texts[-1], dur=len(x) / SR)
            if (n + 1) % 10 == 0:
                print(f"{os.path.basename(out_path)} {n+1}/{len(rows)} {time.time()-t0:.0f}s", flush=True)
    else:
        xs = []
        for r in rows:
            x, sr = sf.read(f"{data}/{r['audio']}", dtype="float32")
            assert sr == SR
            xs.append(x)
        order = sorted(range(len(rows)), key=lambda i: len(xs[i]))
        for b in range(0, len(order), batch_size):
            idx = order[b: b + batch_size]
            arrs = [xs[i] for i in idx]
            inp = proc(arrs, sampling_rate=SR, return_tensors="pt", padding=True)
            inp = {k: v.to(device) for k, v in inp.items()}
            maxdur = max(len(a) for a in arrs) / SR
            ids = model.generate(**inp, max_new_tokens=int(maxdur * tok_per_s) + 8, do_sample=False)
            for i, row in zip(idx, ids.cpu()):
                dur = len(xs[i]) / SR
                row = row[: int(dur * tok_per_s) + 5]
                text = proc.decode(row, skip_special_tokens=True).strip()
                out[rows[i]["id"]] = dict(id=rows[i]["id"], partials=[[round(dur, 3), text]], final=text, dur=dur)
            print(f"{os.path.basename(out_path)} {min(b + batch_size, len(order))}/{len(rows)} {time.time()-t0:.0f}s", flush=True)
    with open(out_path, "w") as f:
        for r in rows:
            f.write(json.dumps(out[r["id"]]) + "\n")


def evaluate(model_dir, data, workers, threads, device, guess, out_json, limit, onnx_dir="", mode="torch", batch_size=32):
    data = data.rstrip("/")
    rows = [json.loads(l) for l in open(f"{data}/manifest.jsonl") if l.strip()]
    if limit:
        rows = rows[:limit]
    name = os.path.basename(data)
    os.makedirs(os.path.dirname(out_json) or ".", exist_ok=True)
    if mode in ("batch", "wer"):
        part = out_json + ".raw"
        batch_eval(model_dir, data, rows, part, device, mode == "batch", batch_size, 6.5, 0.0)
        parts = [part]
    elif workers <= 1:
        part = out_json + ".part0"
        worker(model_dir, data, rows, part, threads, device, guess, onnx_dir)
        parts = [part]
    else:
        from multiprocessing import Process
        parts = [out_json + f".part{w}" for w in range(workers)]
        ps = [Process(target=worker, args=(model_dir, data, rows[w::workers], parts[w], threads, device, guess, onnx_dir)) for w in range(workers)]
        [p.start() for p in ps]
        [p.join() for p in ps]
        if any(p.exitcode for p in ps):
            raise SystemExit("worker failed")
    scored = []
    keep_path = out_json[:-5] + ".partials.jsonl" if out_json.endswith(".json") else out_json + ".partials.jsonl"
    with open(keep_path, "w") as kf:
        for part in parts:
            for line in open(part):
                kf.write(line)
                log = json.loads(line)
                scored.append(log)
            os.remove(part)
    ref_rows = {r["id"]: r for r in rows}
    metrics_rows = [(ref_rows[log["id"]], log["partials"], log["final"], log["dur"]) for log in scored]
    m = metrics(metrics_rows)
    m["set"] = name
    m["model"] = model_dir
    with open(out_json, "w") as f:
        json.dump(m, f, indent=1)
    print(json.dumps(m), flush=True)
    return m


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--data", action="append", default=[])
    ap.add_argument("--out", default="")
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--threads", type=int, default=1)
    ap.add_argument("--device", default="cuda")
    ap.add_argument("--guess", type=int, default=2)
    ap.add_argument("--onnx-dir", default="")
    ap.add_argument("--mode", choices=["torch", "onnx", "batch", "wer"], default="torch")
    ap.add_argument("--batch-size", type=int, default=32)
    a = ap.parse_args()
    if not a.data:
        ap.error("--data required")
    out_dir = a.out or os.path.join(os.getcwd(), "results")
    results = []
    for data in a.data:
        base = os.path.basename(data.rstrip("/"))
        out_json = os.path.join(out_dir, f"{base}.json")
        results.append(evaluate(a.model, data, a.workers, a.threads, a.device, a.guess, out_json, a.limit, a.onnx_dir, a.mode, a.batch_size))
    summary = os.path.join(out_dir, "summary.json")
    with open(summary, "w") as f:
        json.dump(results, f, indent=1)
    print(f"wrote {summary}", flush=True)


if __name__ == "__main__":
    main()

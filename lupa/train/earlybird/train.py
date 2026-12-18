import argparse
import json
import math
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from lib import CHUNK, SR, Utt

import numpy as np
import soundfile as sf
import torch
import torch.nn.functional as F

PAD = True


def raw_model(model):
    return model.module if hasattr(model, "module") else model


def amp_config(a, device):
    if not str(device).startswith("cuda") or a.amp == "none":
        return False, None
    if a.amp == "fp16":
        return True, torch.float16
    if a.amp == "bf16":
        return True, torch.bfloat16
    return True, torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16


def n_frames(n_samples, frame=80):
    n = n_samples // frame
    n = (n - 1) // 2 + 1
    return (n - 1) // 2 + 1


def encode(model, wav, n_samples):
    enc = raw_model(model).model.encoder
    if PAD:
        wav = F.pad(wav, (0, 16 * enc.embedder.frame_len))
        smask = torch.arange(wav.shape[1], device=wav.device)[None, :] < n_samples[:, None]
        h, valid = enc.embedder(wav, padding_mask=smask)
        valid = valid.bool()
    else:
        h, _ = enc.embedder(wav)
        valid = torch.arange(h.shape[1], device=wav.device)[None, :] < n_frames(n_samples)[:, None]
    T = h.shape[1]
    idx = torch.arange(T, device=wav.device)
    dist = idx[:, None] - idx[None, :]
    neg = torch.finfo(h.dtype).min
    for layer, (back, ahead) in zip(enc.layers, enc.config.sliding_windows):
        win = ((dist >= 0) & (dist < back)) | ((dist < 0) & (-dist < ahead))
        ok = (win[None] & valid[:, None, :]) | (dist == 0)[None]
        mask = torch.zeros(ok.shape, dtype=h.dtype, device=h.device).masked_fill(~ok, neg)[:, None]
        h = layer(h, attention_mask=mask)
    return enc.final_norm(h), valid


def forward(model, wav, n_samples, dec_in, with_enc=False):
    m = raw_model(model)
    h, valid = encode(m, wav, n_samples)
    out = m.model.decoder(input_ids=dec_in, encoder_hidden_states=h.clone(), encoder_attention_mask=valid.long())
    logits = m.proj_out(out.last_hidden_state)
    return (logits, h, valid) if with_enc else logits


class Data:
    def __init__(self, specs, tok, lead, max_dur, dev_n=100, command_lead=None, command_min_heard=None, dev_data=None):
        self.sets = []
        self.dev = []
        cache = {}
        if dev_data:
            rows = [json.loads(l) for l in open(f"{dev_data}/manifest.jsonl") if l.endswith("\n")]
            for r in rows:
                if r["dur"] > max_dur:
                    continue
                u = Utt(r, tok, lead, cache, None)
                if u.ok:
                    u.path = r["audio"] if os.path.isabs(r["audio"]) else f"{dev_data}/{r['audio']}"
                    u.dur = r["dur"]
                    self.dev.append(u)
            print(f"{dev_data}: dev {len(self.dev)} utts, {sum(u.dur for u in self.dev)/3600:.2f} h", flush=True)
        for spec in specs:
            d, _, w = spec.partition(":")
            is_command = not os.path.basename(d).startswith("libri")
            use_lead = command_lead if is_command and command_lead is not None else lead
            use_mh = command_min_heard if is_command and command_min_heard is not None else None
            rows = [json.loads(l) for l in open(f"{d}/manifest.jsonl") if l.endswith("\n")]
            utts = []
            for r in rows:
                if r["dur"] > max_dur:
                    continue
                u = Utt(r, tok, use_lead, cache, use_mh)
                if u.ok:
                    u.path = r["audio"] if os.path.isabs(r["audio"]) else f"{d}/{r['audio']}"
                    u.dur = r["dur"]
                    utts.append(u)
            if dev_data:
                if utts:
                    self.sets.append((utts, float(w or 1)))
                print(f"{d}: {len(utts)} of {len(rows)} usable, {sum(u.dur for u in utts)/3600:.2f} h", flush=True)
                continue
            random.Random(0).shuffle(utts)
            k = min(dev_n, len(utts) // 10)
            self.dev += utts[:k]
            if utts[k:]:
                self.sets.append((utts[k:], float(w or 1)))
            print(f"{d}: {len(utts)} of {len(rows)} usable, {sum(u.dur for u in utts)/3600:.2f} h", flush=True)

    def sample(self, rng):
        utts = rng.choices([s[0] for s in self.sets], weights=[s[1] for s in self.sets])[0]
        return rng.choice(utts)


def make_example(u, rng, a, bos, eos, augment=True):
    x, sr = sf.read(u.path, dtype="float32")
    assert sr == SR
    shift = 0.0
    if augment:
        if rng.random() < 0.5:
            shift = rng.uniform(0, 0.5)
            x = np.concatenate([np.zeros(int(shift * SR), dtype=np.float32), x])
        x = x * 10 ** (rng.uniform(-12, 3) / 20)
        if rng.random() < a.noise_p:
            snr = rng.uniform(10, 40)
            p = float((x ** 2).mean()) + 1e-9
            x = x + np.random.randn(len(x)).astype(np.float32) * math.sqrt(p / 10 ** (snr / 10))
    total = len(x) + int(0.8 * SR)
    if rng.random() >= a.end_p:
        n = rng.randrange(3, total // CHUNK + 1)
    else:
        n = total // CHUNK
    cut = n * CHUNK
    x = np.concatenate([x, np.zeros(max(0, cut - len(x)), dtype=np.float32)])[:cut]
    heard, ghost, k = u.target(cut / SR - shift, a.ghost)
    ids = [bos] + heard + [eos] + ghost
    ends = a.ghost and (not ghost or (a.ghost_end and k + a.ghost >= len(u.ps)))
    labels = heard + [eos] + ghost + ([eos] if ends else [-100])
    w = [1.0] * (len(heard) + 1) + [a.ghost_weight] * (len(labels) - len(heard) - 1)
    return x, ids, labels, w


def collate(exs, device):
    B = len(exs)
    L = max(len(e[0]) for e in exs)
    S = max(len(e[1]) for e in exs)
    wav = torch.zeros(B, L)
    ns = torch.zeros(B, dtype=torch.long)
    ids = torch.zeros(B, S, dtype=torch.long)
    lab = torch.full((B, S), -100)
    wt = torch.zeros(B, S)
    for i, (x, d, l, w) in enumerate(exs):
        wav[i, : len(x)] = torch.from_numpy(x)
        ns[i] = len(x)
        ids[i, : len(d)] = torch.tensor(d)
        lab[i, : len(l)] = torch.tensor(l)
        wt[i, : len(w)] = torch.tensor(w)
    wt[lab == -100] = 0
    return [t.to(device, non_blocking=True) for t in (wav, ns, ids, lab, wt)]


class Loader(torch.utils.data.IterableDataset):
    def __init__(self, data, a, bos, eos):
        self.data, self.a, self.bos, self.eos = data, a, bos, eos

    def __iter__(self):
        info = torch.utils.data.get_worker_info()
        rank = int(os.environ.get("RANK", "0"))
        seed = (self.a.seed * 1000 + rank * 17 + (info.id if info else 0)) * 1000003 + self.a.first_step
        rng = random.Random(seed)
        np.random.seed(seed % 2 ** 32)
        while True:
            exs = [make_example(self.data.sample(rng), rng, self.a, self.bos, self.eos)
                   for _ in range(self.a.batch * 4)]
            exs.sort(key=lambda e: len(e[0]))
            if self.a.batch_secs:
                batches, cur = [], []
                for e in exs:
                    if cur and (len(cur) + 1) * len(e[0]) > self.a.batch * self.a.batch_secs * SR:
                        batches.append(cur)
                        cur = []
                    cur.append(e)
                batches.append(cur)
            else:
                batches = [exs[i: i + self.a.batch] for i in range(0, len(exs), self.a.batch)]
            rng.shuffle(batches)
            yield from batches


def loss_fn(logits, lab, wt):
    ce = F.cross_entropy(logits.float().transpose(1, 2), lab, ignore_index=-100, reduction="none")
    return (ce * wt).sum() / wt.sum().clamp(min=1), ce


@torch.no_grad()
def evaluate(model, data, a, bos, eos, device):
    model.eval()
    amp_on, amp_dtype = amp_config(a, device)
    rng = random.Random(1)
    tot = dict(main=0.0, n_main=0, ghost=0.0, n_ghost=0, exact=0, n=0)
    exs = [make_example(u, rng, a, bos, eos, augment=False) for u in data.dev]
    exs.sort(key=lambda e: len(e[0]))
    for i in range(0, len(exs), a.batch):
        wav, ns, ids, lab, wt = collate(exs[i: i + a.batch], device)
        with torch.autocast(device_type=str(device).split(":")[0], dtype=amp_dtype, enabled=amp_on):
            logits = forward(model, wav, ns, ids)
        _, ce = loss_fn(logits, lab, wt)
        main = wt == 1.0
        gh = (wt > 0) & ~main
        pred = logits.argmax(-1)
        tot["main"] += float(ce[main].sum())
        tot["n_main"] += int(main.sum())
        tot["ghost"] += float(ce[gh].sum())
        tot["n_ghost"] += int(gh.sum())
        tot["exact"] += int(((pred == lab) | ~main).all(1).sum())
        tot["n"] += len(wav)
    model.train()
    return dict(
        dev_main=round(tot["main"] / max(1, tot["n_main"]), 4),
        dev_ghost=round(tot["ghost"] / max(1, tot["n_ghost"]), 4),
        dev_exact=round(tot["exact"] / max(1, tot["n"]), 3),
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--init", required=True)
    ap.add_argument("--data", action="append", required=True)
    ap.add_argument("--lead", type=float, default=0.12)
    ap.add_argument("--command-lead", type=float, default=None)
    ap.add_argument("--command-min-heard", type=float, default=None)
    ap.add_argument("--ghost", type=int, default=2)
    ap.add_argument("--ghost-weight", type=float, default=0.3)
    ap.add_argument("--steps", type=int, default=2500)
    ap.add_argument("--batch", type=int, default=48)
    ap.add_argument("--lr", type=float, default=1e-5)
    ap.add_argument("--warmup", type=int, default=200)
    ap.add_argument("--max-dur", type=float, default=20.0)
    ap.add_argument("--noise-p", type=float, default=0.3)
    ap.add_argument("--eval-every", type=int, default=500)
    ap.add_argument("--save-every", type=int, default=500)
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    ap.add_argument("--batch-secs", type=float, default=6.0)
    ap.add_argument("--end-p", type=float, default=0.15)
    ap.add_argument("--ghost-end", action="store_true")
    ap.add_argument("--gpu-frac", type=float, default=0.0)
    ap.add_argument("--threads", type=int, default=0)
    ap.add_argument("--l2sp", type=float, default=0.0)
    ap.add_argument("--l2sp-ref", default="")
    ap.add_argument("--amp", choices=["auto", "fp16", "bf16", "none"], default="auto")
    ap.add_argument("--dev-per-dir", type=int, default=100)
    ap.add_argument("--dev-data", default="")
    ap.add_argument("--max-seconds", type=float, default=0.0)
    a = ap.parse_args()
    world = int(os.environ.get("WORLD_SIZE", "1"))
    rank = int(os.environ.get("RANK", "0"))
    local_rank = int(os.environ.get("LOCAL_RANK", "0"))
    if world > 1:
        if str(a.device).startswith("cuda"):
            torch.distributed.init_process_group("nccl")
            torch.cuda.set_device(local_rank)
            a.device = f"cuda:{local_rank}"
        else:
            torch.distributed.init_process_group("gloo")
            a.device = "cpu"
        print(f"ddp rank {rank}/{world} device {a.device}", flush=True)
    global PAD
    PAD = True
    if a.gpu_frac and str(a.device).startswith("cuda"):
        torch.cuda.set_per_process_memory_fraction(a.gpu_frac)
    if a.threads:
        torch.set_num_threads(a.threads)
    from transformers import AutoTokenizer, MoonshineStreamingForConditionalGeneration
    tok = AutoTokenizer.from_pretrained(a.init)
    os.makedirs(a.out, exist_ok=True)
    state = torch.load(f"{a.out}/state.pt", weights_only=True) if os.path.exists(f"{a.out}/state.pt") else None
    a.first_step = state["step"] if state else 0
    src = f"{a.out}/step{a.first_step}" if state else a.init
    model = MoonshineStreamingForConditionalGeneration.from_pretrained(src).to(a.device).train()
    print(f"model from {src}: {sum(p.numel() for p in model.parameters())/1e6:.1f}M params", flush=True)
    bos, eos = model.config.decoder_start_token_id, model.config.eos_token_id
    ref_params = {}
    if a.l2sp > 0:
        if not a.l2sp_ref:
            raise SystemExit("--l2sp-ref required when --l2sp > 0")
        stock = MoonshineStreamingForConditionalGeneration.from_pretrained(a.l2sp_ref)
        ref_params = {n: p.detach().clone().to(a.device) for n, p in stock.named_parameters()}
        del stock
    if world > 1:
        model = torch.nn.parallel.DistributedDataParallel(model, device_ids=[local_rank] if str(a.device).startswith("cuda") else None)
    import lib
    lib.MIN_HEARD = 0.10
    data = Data(a.data, tok, a.lead, a.max_dur, dev_n=a.dev_per_dir, command_lead=a.command_lead, command_min_heard=a.command_min_heard, dev_data=a.dev_data)
    if rank == 0:
        json.dump(vars(a), open(f"{a.out}/args.json", "w"), indent=1)
    if a.first_step >= a.steps:
        if world > 1:
            torch.distributed.destroy_process_group()
        return
    dl = torch.utils.data.DataLoader(
        Loader(data, a, bos, eos), batch_size=None, num_workers=a.workers,
        collate_fn=lambda b: b, prefetch_factor=2 if a.workers else None,
    )
    opt = torch.optim.AdamW(model.parameters(), lr=a.lr, weight_decay=0.01, betas=(0.9, 0.98))
    sched = torch.optim.lr_scheduler.LambdaLR(
        opt, lambda s: min(1, (s + 1) / a.warmup) * max(0.05, 0.5 * (1 + math.cos(math.pi * min(1, s / a.steps))))
    )
    amp_on, amp_dtype = amp_config(a, a.device)
    use_scaler = amp_on and amp_dtype == torch.float16
    scaler = torch.amp.GradScaler("cuda", enabled=use_scaler)
    if state:
        opt.load_state_dict(state["opt"])
        sched.load_state_dict(state["sched"])
        if use_scaler and "scaler" in state:
            scaler.load_state_dict(state["scaler"])
        print(f"resuming after step {a.first_step}", flush=True)
    log = open(f"{a.out}/log.jsonl", "a") if rank == 0 else None
    t0 = time.time()
    run = state["run"] if state else 0.0
    amp_ctype = str(a.device).split(":")[0]

    def barrier():
        if world > 1:
            torch.distributed.barrier()

    def note(d):
        if rank != 0:
            return
        log.write(json.dumps(d) + "\n")
        log.flush()
        print(d, flush=True)

    def save(step):
        if rank != 0:
            return
        import shutil
        d = f"{a.out}/step{step}"
        raw_model(model).save_pretrained(d)
        tok.save_pretrained(d)
        for fn in ("preprocessor_config.json", "processor_config.json"):
            src = os.path.join(a.init, fn)
            if os.path.exists(src):
                shutil.copy(src, os.path.join(d, fn))
        torch.save(dict(step=step, opt=opt.state_dict(), sched=sched.state_dict(), run=run, scaler=scaler.state_dict()), f"{a.out}/state.tmp")
        os.replace(f"{a.out}/state.tmp", f"{a.out}/state.pt")
        print(f"saved {d}", flush=True)

    if not state and rank == 0:
        note(dict(step=0, **evaluate(raw_model(model), data, a, bos, eos, a.device)))
    barrier()
    for step, exs in enumerate(dl, a.first_step + 1):
        wav, ns, ids, lab, wt = collate(exs, a.device)
        with torch.autocast(device_type=amp_ctype, dtype=amp_dtype, enabled=amp_on):
            logits = forward(model, wav, ns, ids)
            task_loss, _ = loss_fn(logits, lab, wt)
            loss = task_loss
            pen = None
            if a.l2sp > 0:
                total = 0.0
                for n, p in raw_model(model).named_parameters():
                    if n in ref_params:
                        total = total + ((p - ref_params[n]) ** 2).sum()
                pen = float(total.detach())
                loss = task_loss + a.l2sp * total
        opt.zero_grad(set_to_none=True)
        if use_scaler:
            scaler.scale(loss).backward()
            scaler.unscale_(opt)
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            scaler.step(opt)
            scaler.update()
        else:
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step()
        sched.step()
        run = float(task_loss.detach()) if step == 1 else 0.98 * run + 0.02 * float(task_loss.detach())
        if rank == 0 and step % 50 == 0:
            print(f"step {step} loss {run:.4f} lr {sched.get_last_lr()[0]:.2e} {time.time()-t0:.0f}s batch_audio {float(ns.sum())/SR/a.batch:.1f}s l2sp {pen if pen is not None else 0:.4f}", flush=True)
        saved = False
        if step % a.eval_every == 0 or step == a.steps:
            if rank == 0:
                ev = evaluate(raw_model(model), data, a, bos, eos, a.device)
                note(dict(step=step, loss=round(run, 4), l2sp=None if pen is None else round(pen, 4), secs=round(time.time() - t0), **ev))
            barrier()
        if step % a.save_every == 0 or step == a.steps:
            save(step)
            saved = True
            barrier()
        if a.max_seconds and (time.time() - t0) >= a.max_seconds:
            if not saved:
                save(step)
                barrier()
            note(dict(step=step, loss=round(run, 4), stopped_by_time=True, secs=round(time.time() - t0)))
            break
        if step >= a.steps:
            break
    barrier()
    if world > 1:
        torch.distributed.destroy_process_group()


if __name__ == "__main__":
    main()

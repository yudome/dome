import argparse
import json
import math
import os
import shutil
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import torch
import torch.nn.functional as F


def _tv(v, device):
    return torch.tensor(v, dtype=torch.long, device=device) if isinstance(v, int) else v


class EncStep(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.m = model
        self.enc = model.model.encoder
        self.nl = len(self.enc.layers)
        self.d = self.enc.config.hidden_size
        self.wins = [(w[0], max(0, w[1] - 1)) for w in self.enc.config.sliding_windows]
        self.H = self.enc.config.num_attention_heads

    def embed(self, chunk, c0, c1):
        e = self.enc.embedder
        f = chunk.reshape(1, 16, e.frame_len)
        mean = f.mean(dim=-1, keepdim=True)
        c = f - mean
        c = c / torch.sqrt((c * c).mean(dim=-1, keepdim=True) + 1e-6)
        z = torch.exp(e.comp.log_k) * c
        c = torch.sign(z) * torch.log(torch.abs(z) + torch.sqrt(z * z + 1.0))
        h = F.silu(e.linear(c)).transpose(1, 2)
        w1, b1 = e.conv1.weight, e.conv1.bias
        w2, b2 = e.conv2.weight, e.conv2.bias
        y = F.silu(F.conv1d(torch.cat([c0, h], dim=2), w1, b1, stride=e.conv1.stride[0]))
        c0n = h[:, :, -4:]
        z = F.conv1d(torch.cat([c1, y], dim=2), w2, b2, stride=e.conv2.stride[0])
        c1n = y[:, :, -4:]
        yp = F.silu(F.conv1d(torch.cat([c0n, torch.zeros(1, self.d, 3, device=chunk.device)], dim=2), w1, b1, stride=e.conv1.stride[0]))
        zp = F.conv1d(torch.cat([c1n, yp, torch.zeros(1, 2 * self.d, 3, device=chunk.device)], dim=2), w2, b2, stride=e.conv2.stride[0])
        return z.transpose(1, 2), zp.transpose(1, 2), c0n, c1n

    def enc_layer(self, layer, x, q0, back, ahead):
        a = layer.self_attn
        h = layer.input_layernorm(x)
        T = h.shape[1]
        qh = h[:, q0:]
        nq = qh.shape[1]

        def shp(t):
            return t.view(1, -1, self.H, a.head_dim).transpose(1, 2)

        q = shp(a.q_proj(qh))
        k = shp(a.k_proj(h))
        v = shp(a.v_proj(h))
        dist = torch.arange(q0, T, device=x.device)[:, None] - torch.arange(T, device=x.device)[None, :]
        mask = ((dist >= 0) & (dist < back)) | ((dist < 0) & (-dist <= ahead))
        o = F.scaled_dot_product_attention(q, k, v, attn_mask=mask)
        y = x[:, q0:] + a.o_proj(o.transpose(1, 2).reshape(1, nq, -1))
        return y + layer.mlp(layer.post_attention_layernorm(y))

    def forward(self, chunk, c0, c1, fin0, fin1, fin2, fin3, fin4, fin5, fin6):
        new, prov_in, c0, c1 = self.embed(chunk, c0, c1)
        fins = [torch.cat([fin0, new], dim=1), fin1, fin2, fin3, fin4, fin5, fin6]
        prov = prov_in
        new_final = new[:, :0]
        for l, layer in enumerate(self.enc.layers):
            fin_in = fins[l]
            fin_next = fins[l + 1]
            n_fin_in = fin_in.shape[1]
            done = fin_next.shape[1]
            x = torch.cat([fin_in, prov], dim=1)
            back, ahead = self.wins[l]
            lo = torch.clamp(_tv(done - (back - 1), x.device), min=0)
            q0 = _tv(done, x.device) - lo
            xs = x[:, lo:]
            y = self.enc_layer(layer, xs, q0, back, ahead)
            n_new = torch.clamp(_tv(n_fin_in - ahead - done, x.device), min=0)
            y_new = y[:, :n_new]
            fins[l + 1] = torch.cat([fin_next, y_new], dim=1)
            prov = y[:, n_new:]
            if l == len(self.enc.layers) - 1:
                new_final = y_new
        return (c0, c1, fins[0], fins[1], fins[2], fins[3], fins[4], fins[5], fins[6], new_final, prov)


class CrossKV(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.m = model
        self.enc = model.model.encoder
        self.dec = model.model.decoder
        self.H = model.config.num_attention_heads

    def forward(self, frames, positions):
        x = self.enc.final_norm(frames)
        x = self.dec.proj(x + self.dec.pos_emb.weight[positions][None])
        out = []

        def shp(t):
            return t.view(1, -1, self.H, self.m.config.head_dim).transpose(1, 2)

        for layer in self.dec.layers:
            a = layer.encoder_attn
            out.append(shp(a.k_proj(x)))
            out.append(shp(a.v_proj(x)))
        return tuple(out)


class DecStep(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.m = model
        self.dec = model.model.decoder
        self.H = model.config.num_attention_heads
        self.nl = len(self.dec.layers)
        self.inv_freq = self.dec.rotary_emb.inv_freq

    def rope(self, x, pos):
        fr = pos[:, None].float() * self.inv_freq[None, :].to(device=x.device, dtype=torch.float32)
        cos = fr.cos().unsqueeze(-1).expand(fr.shape[0], fr.shape[1], 2).reshape(fr.shape[0], -1).unsqueeze(0).unsqueeze(0)
        sin = fr.sin().unsqueeze(-1).expand(fr.shape[0], fr.shape[1], 2).reshape(fr.shape[0], -1).unsqueeze(0).unsqueeze(0)
        n = cos.shape[-1]
        xr, xp = x[..., :n], x[..., n:]
        rot = torch.stack((-xr[..., 1::2], xr[..., 0::2]), dim=-1).flatten(-2)
        return torch.cat([xr * cos + rot * sin, xp], dim=-1)

    def forward(self, ids, positions, *state):
        ki = state[: self.nl]
        vi = state[self.nl: 2 * self.nl]
        ck = state[2 * self.nl: 3 * self.nl]
        cv = state[3 * self.nl: 4 * self.nl]
        x = self.dec.embed_tokens(ids)
        L = ids.shape[1]

        def shp(t):
            return t.view(1, -1, self.H, self.m.config.head_dim).transpose(1, 2)

        ks_out, vs_out = [], []
        for i, layer in enumerate(self.dec.layers):
            a = layer.self_attn
            h = layer.input_layernorm(x)
            q = self.rope(shp(a.q_proj(h)), positions)
            k = self.rope(shp(a.k_proj(h)), positions)
            v = shp(a.v_proj(h))
            k = torch.cat([ki[i], k], dim=2)
            v = torch.cat([vi[i], v], dim=2)
            ks_out.append(k)
            vs_out.append(v)
            K = ki[i].shape[2]
            qpos = K + torch.arange(L, device=ids.device)
            kpos = torch.arange(K + L, device=ids.device)
            mask = kpos[None, :] <= qpos[:, None]
            o = F.scaled_dot_product_attention(q, k, v, attn_mask=mask)
            x = x + a.o_proj(o.transpose(1, 2).reshape(1, L, -1))
            c = layer.encoder_attn
            q = shp(c.q_proj(layer.post_attention_layernorm(x)))
            o = F.scaled_dot_product_attention(q, ck[i], cv[i])
            x = x + c.o_proj(o.transpose(1, 2).reshape(1, L, -1))
            x = x + layer.mlp(layer.final_layernorm(x))
        logits = self.m.proj_out(self.dec.norm(x))
        return (logits, *ks_out, *vs_out)


def export_graphs(model_dir, out_dir):
    from transformers import AutoTokenizer, MoonshineStreamingForConditionalGeneration
    os.makedirs(out_dir, exist_ok=True)
    model = MoonshineStreamingForConditionalGeneration.from_pretrained(model_dir).eval()
    tok = AutoTokenizer.from_pretrained(model_dir)
    for f in os.listdir(model_dir):
        if f.endswith(".json") or f in ("tokenizer.model", "tokens.txt", "kept_ids.json"):
            shutil.copy(os.path.join(model_dir, f), os.path.join(out_dir, f))
    enc = EncStep(model).eval()
    cross = CrossKV(model).eval()
    dec = DecStep(model).eval()
    d = model.config.encoder_config.hidden_size
    H = model.config.num_attention_heads
    hd = model.config.head_dim
    nl = len(model.model.decoder.layers)
    chunk = torch.randn(1, 1280)
    c0 = torch.zeros(1, d, 4)
    c1 = torch.zeros(1, 2 * d, 4)
    fins = [torch.zeros(1, 16, d) for _ in range(7)]
    example = (chunk, c0, c1, *fins)
    in_names = ["chunk", "c0", "c1"] + [f"fin{i}" for i in range(7)]
    out_names_actual = ["c0_out", "c1_out"] + [f"fin{i}_out" for i in range(7)] + ["new_final", "prov"]
    torch.onnx.export(enc, example, f"{out_dir}/encoder_step.onnx", input_names=in_names, output_names=out_names_actual,
                      dynamic_axes={"chunk": {0: "b"}, **{f"fin{i}": {0: "b", 1: f"f{i}"} for i in range(7)},
                                    **{f"fin{i}_out": {0: "b", 1: f"f{i}"} for i in range(7)},
                                    "new_final": {0: "b", 1: "nf"}, "prov": {0: "b", 1: "np"}},
                      opset_version=17, dynamo=False)
    frames = torch.randn(1, 8, d)
    pos = torch.arange(8)
    cross_in = ["frames", "positions"]
    cross_out = []
    ck, cv = [], []
    for i in range(nl):
        ck.append(torch.zeros(1, H, 8, hd))
        cv.append(torch.zeros(1, H, 8, hd))
        cross_out += [f"k{i}", f"v{i}"]
    cross_dyn = {"frames": {0: "b", 1: "f"}, "positions": {0: "f"}}
    for i in range(nl):
        cross_dyn[f"k{i}"] = {0: "b", 2: "f"}
        cross_dyn[f"v{i}"] = {0: "b", 2: "f"}
    torch.onnx.export(cross, (frames, pos), f"{out_dir}/cross_kv.onnx", input_names=cross_in, output_names=cross_out,
                      dynamic_axes=cross_dyn, opset_version=17, dynamo=False)
    ids = torch.tensor([[1, 5, 9]])
    pos = torch.arange(3)
    state = []
    dec_in = ["ids", "positions"]
    dec_dyn = {"ids": {0: "b", 1: "l"}, "positions": {0: "l"}}
    for i in range(nl):
        state.append(torch.zeros(1, H, 4, hd))
        dec_in.append(f"self_k{i}")
        dec_dyn[f"self_k{i}"] = {0: "b", 2: "k"}
    for i in range(nl):
        state.append(torch.zeros(1, H, 4, hd))
        dec_in.append(f"self_v{i}")
        dec_dyn[f"self_v{i}"] = {0: "b", 2: "k"}
    for i in range(nl):
        state.append(torch.randn(1, H, 8, hd))
        dec_in.append(f"cross_k{i}")
        dec_dyn[f"cross_k{i}"] = {0: "b", 2: "f"}
    for i in range(nl):
        state.append(torch.randn(1, H, 8, hd))
        dec_in.append(f"cross_v{i}")
        dec_dyn[f"cross_v{i}"] = {0: "b", 2: "f"}
    dec_out = ["logits"] + [f"self_k{i}_out" for i in range(nl)] + [f"self_v{i}_out" for i in range(nl)]
    dec_out_dyn = {"logits": {0: "b", 1: "l"}}
    for i in range(nl):
        dec_out_dyn[f"self_k{i}_out"] = {0: "b", 3: "k2"}
        dec_out_dyn[f"self_v{i}_out"] = {0: "b", 3: "k2"}
    torch.onnx.export(dec, (ids, pos, *state), f"{out_dir}/decoder_step.onnx", input_names=dec_in, output_names=dec_out,
                      dynamic_axes={**dec_dyn, **dec_out_dyn}, opset_version=17, dynamo=False)
    meta = dict(
        sample_rate=16000, chunk_samples=1280, step_ms=80, stateful=True,
        encoder_inputs=["chunk", "c0", "c1"] + [f"fin{i}" for i in range(7)],
        encoder_outputs=["c0_out", "c1_out"] + [f"fin{i}_out" for i in range(7)] + ["new_final", "prov"],
        cross_inputs=["frames", "positions"], cross_outputs=[x for i in range(nl) for x in (f"k{i}", f"v{i}")],
        decoder_inputs=["ids", "positions"] + [f"self_k{i}" for i in range(nl)] + [f"self_v{i}" for i in range(nl)] + [f"cross_k{i}" for i in range(nl)] + [f"cross_v{i}" for i in range(nl)],
        decoder_outputs=["logits"] + [f"self_k{i}_out" for i in range(nl)] + [f"self_v{i}_out" for i in range(nl)],
        layers=nl, hidden=d, heads=H, head_dim=hd, vocab=model.config.vocab_size,
        bos=model.config.decoder_start_token_id, eos=model.config.eos_token_id,
    )
    json.dump(meta, open(f"{out_dir}/onnx_io.json", "w"), indent=1)
    return model, tok


def _np(a):
    import numpy as np
    return a.detach().cpu().numpy() if hasattr(a, "detach") else a


def log_softmax_np(x, axis=-1):
    import numpy as np
    m = x.max(axis=axis, keepdims=True)
    e = np.exp(x - m)
    return x - m - np.log(e.sum(axis=axis, keepdims=True))


class OnnxStream:
    def __init__(self, out_dir, providers=None, tok_dir=None, threads=1, guess=2, tok_per_s=6.5, min_s=0.24):
        import numpy as np
        import onnxruntime as ort
        from transformers import AutoTokenizer
        self.np = np
        so = ort.SessionOptions()
        so.intra_op_num_threads = threads
        so.inter_op_num_threads = 1
        self.enc = ort.InferenceSession(f"{out_dir}/encoder_step.onnx", so, providers=providers)
        self.cross = ort.InferenceSession(f"{out_dir}/cross_kv.onnx", so, providers=providers)
        self.dec = ort.InferenceSession(f"{out_dir}/decoder_step.onnx", so, providers=providers)
        self.tok = AutoTokenizer.from_pretrained(tok_dir or out_dir)
        self.nl = len([i.name for i in self.dec.get_inputs() if i.name.startswith("self_k")])
        self.H = 8
        self.hd = 40
        cfg = json.load(open(f"{out_dir}/config.json"))
        self.d = cfg["encoder_config"]["hidden_size"]
        self.H = cfg["num_attention_heads"]
        self.hd = cfg["head_dim"]
        self.bos = cfg["decoder_start_token_id"]
        self.eos = cfg["eos_token_id"]
        self.n_guess = guess
        self.tok_per_s = tok_per_s
        self.min_s = min_s
        self.starts = {}
        self.reset()

    def reset(self):
        np = self.np
        self.n_samples = 0
        self.buf = np.zeros(0, dtype=np.float32)
        self.c0 = np.zeros((1, self.d, 4), dtype=np.float32)
        self.c1 = np.zeros((1, 2 * self.d, 4), dtype=np.float32)
        self.fins = [np.zeros((1, 0, self.d), dtype=np.float32) for _ in range(7)]
        self.cross_cache = [None] * self.nl
        self.hyp, self.probs = [], []
        self.guess_toks, self.guess_probs = [], []

    def _run(self, sess, feeds):
        return sess.run(None, feeds)

    def _enc_step(self, chunk):
        feeds = {"chunk": chunk[None].astype(self.np.float32), "c0": self.c0, "c1": self.c1}
        for i in range(7):
            feeds[f"fin{i}"] = self.fins[i]
        out = self.enc.run(None, feeds)
        self.c0, self.c1 = out[0], out[1]
        fin_count_prev = self.fins[6].shape[1]
        self.fins = list(out[2:9])
        new_final, prov = out[9], out[10]
        return new_final, prov, fin_count_prev

    def _cross_kv(self, frames, start):
        if frames.shape[1] == 0:
            z = self.np.zeros((1, self.H, 0, self.hd), dtype=self.np.float32)
            return [(z, z) for _ in range(self.nl)]
        pos = self.np.arange(start, start + frames.shape[1], dtype=self.np.int64)
        out = self.cross.run(None, {"frames": frames, "positions": pos})
        return [(out[2 * i], out[2 * i + 1]) for i in range(self.nl)]

    def _dec(self, ids, pos0, self_kv, cross, out_kv=True):
        np = self.np
        L = len(ids)
        pos = np.arange(pos0, pos0 + L, dtype=np.int64)
        feeds = {"ids": np.array([ids], dtype=np.int64), "positions": pos}
        for i in range(self.nl):
            feeds[f"self_k{i}"] = self_kv[0][i] if self_kv is not None else np.zeros((1, self.H, 0, self.hd), np.float32)
        self_v = self_kv[1] if self_kv is not None else None
        for i in range(self.nl):
            feeds[f"self_v{i}"] = self_v[i] if self_kv is not None else np.zeros((1, self.H, 0, self.hd), np.float32)
        for i in range(self.nl):
            feeds[f"cross_k{i}"] = cross[i][0]
            feeds[f"cross_v{i}"] = cross[i][1]
        out = self.dec.run(None, feeds)
        logits = out[0][0]
        ks = out[1: 1 + self.nl]
        vs = out[1 + self.nl: 1 + 2 * self.nl]
        return logits, (ks, vs)

    def _is_start(self, t):
        if t not in self.starts:
            self.starts[t] = self.tok.convert_ids_to_tokens(t).startswith("\u2581")
        return self.starts[t]

    def _decode(self, cross, max_new):
        np = self.np
        prev = self.hyp
        logits, self_kv = self._dec([self.bos] + prev, 0, None, cross)
        logp = log_softmax_np(logits.astype(np.float64), axis=-1)
        best = logp.argmax(-1).tolist()
        keep = 0
        while keep < len(prev) and keep < max_new and best[keep] == prev[keep]:
            keep += 1
        toks = prev[:keep]
        probs = [math.exp(logp[i, t]) for i, t in enumerate(toks)]
        ks = [k[:, :, : keep + 1, :] for k in self_kv[0]]
        vs = [v[:, :, : keep + 1, :] for v in self_kv[1]]
        cache = (ks, vs)
        row = logp[keep]
        while len(toks) < max_new:
            t = int(row.argmax())
            if t == self.eos:
                break
            toks.append(t)
            probs.append(math.exp(row[t]))
            if len(toks) >= max_new:
                break
            logits, cache = self._dec([t], len(toks), cache, cross)
            row = log_softmax_np(logits[-1].astype(np.float64), axis=-1)
        self.hyp, self.probs = toks, probs
        self.guess_toks, self.guess_probs = [], []
        if self.n_guess and len(toks) < max_new:
            g, p, words, t, pos = [], [], 0, self.eos, len(toks) + 1
            for _ in range(4 * self.n_guess + 2):
                logits, cache = self._dec([t], pos, cache, cross)
                pos += 1
                row = log_softmax_np(logits[-1].astype(np.float64), axis=-1)
                t = int(row.argmax())
                if t == self.eos:
                    break
                if self._is_start(t):
                    words += 1
                    if words > self.n_guess:
                        break
                g.append(t)
                p.append(math.exp(row[t]))
            self.guess_toks, self.guess_probs = g, p

    def _step(self, chunk):
        new_final, prov, fin_prev = self._enc_step(chunk)
        if new_final.shape[1]:
            kv = self._cross_kv(new_final, fin_prev)
            if self.cross_cache[0] is None:
                self.cross_cache = kv
            else:
                self.cross_cache = [
                    (self.np.concatenate([c[0], k], axis=2), self.np.concatenate([c[1], v], axis=2))
                    for c, (k, v) in zip(self.cross_cache, kv)
                ]
        t = self.n_samples / 16000
        fin_all = self.fins[6]
        if t < self.min_s or fin_all.shape[1] + prov.shape[1] == 0:
            return
        prov_kv = self._cross_kv(prov, fin_all.shape[1])
        if self.cross_cache[0] is None:
            cross = prov_kv
        else:
            cross = [
                (self.np.concatenate([c[0], k], axis=2), self.np.concatenate([c[1], v], axis=2))
                for c, (k, v) in zip(self.cross_cache, prov_kv)
            ]
        self._decode(cross, int(t * self.tok_per_s) + 4)

    def feed(self, audio):
        np = self.np
        self.buf = np.concatenate([self.buf, np.asarray(audio, dtype=np.float32).reshape(-1)])
        out = []
        while len(self.buf) >= 1280:
            chunk, self.buf = self.buf[:1280], self.buf[1280:]
            self.n_samples += len(chunk)
            self._step(chunk)
            out.append(self.update())
        return out

    def finish(self):
        if len(self.buf):
            chunk, self.buf = self.buf.astype(self.np.float32), self.np.zeros(0, dtype=self.np.float32)
            chunk = self.np.pad(chunk, (0, 1280 - len(chunk)))
            self.n_samples += len(chunk)
            self._step(chunk)
        return self.update()

    def update(self):
        return (round(self.n_samples / 16000, 3), self.text(self.hyp),
                self.words(self.hyp, self.probs), self.words(self.guess_toks, self.guess_probs))

    def text(self, toks):
        return self.tok.decode(toks, skip_special_tokens=True).strip()

    def words(self, toks, probs):
        out, s = [], 0
        for i in range(1, len(toks) + 1):
            if i == len(toks) or self._is_start(toks[i]):
                w = self.text(toks[s:i])
                if w:
                    out.append((w, float(self.np.prod(probs[s:i]))))
                s = i
        return out

    def updates(self, audio):
        return self.feed(audio) + [self.finish()]


def parity_check(model_dir, out_dir, audio_path, providers=None):
    import numpy as np
    import soundfile as sf
    from transformers import AutoTokenizer, MoonshineStreamingForConditionalGeneration
    from earlybird import Earlybird
    model = MoonshineStreamingForConditionalGeneration.from_pretrained(model_dir).eval()
    tok = AutoTokenizer.from_pretrained(model_dir)
    eb = Earlybird(model, tok)
    x, sr = sf.read(audio_path, dtype="float32")
    assert sr == 16000
    ref_up = eb.updates(x)
    ref = [(u.time, u.text) for u in ref_up]
    onx = OnnxStream(out_dir, providers=providers, tok_dir=model_dir)
    got_up = onx.updates(x)
    got = [(u[0], u[1]) for u in got_up]
    same_text = [r[1] for r in ref] == [g[1] for g in got]
    final_ref = ref_up[-1].text
    final_got = got_up[-1][1]
    print(json.dumps(dict(parity_final=final_ref == final_got, parity_updates=same_text,
                          final_ref=final_ref, final_got=final_got,
                          steps=len(ref), last_time_ref=ref[-1][0], last_time_got=got[-1][0])))
    return final_ref == final_got


def quantize_models(out_dir):
    from onnxruntime.quantization import QuantType, quantize_dynamic
    for name in ("encoder_step", "cross_kv", "decoder_step"):
        src = f"{out_dir}/{name}.onnx"
        dst = f"{out_dir}/{name}.int8.onnx"
        try:
            quantize_dynamic(src, dst, weight_type=QuantType.QInt8)
            print(f"int8 {name}: {os.path.getsize(src)/1e6:.1f} -> {os.path.getsize(dst)/1e6:.1f} MB")
        except Exception as e:
            print(f"int8 {name} failed: {repr(e)[:200]}")


def bench(out_dir, audio_path, providers=None):
    import numpy as np
    import soundfile as sf
    import onnxruntime as ort
    x, sr = sf.read(audio_path, dtype="float32")
    assert sr == 16000
    provs = providers or ort.get_available_providers()
    res = {}
    for p in provs:
        if p.startswith("Azure"):
            continue
        try:
            onx = OnnxStream(out_dir, providers=[p], tok_dir=out_dir, threads=1)
            ups = onx.updates(x)
            steps = max(1, len(ups) - 1)
            dur = len(x) / 16000
            onx = OnnxStream(out_dir, providers=[p], tok_dir=out_dir, threads=1)
            t0 = time.perf_counter()
            onx.updates(x)
            el = time.perf_counter() - t0
            res[p] = dict(rtf=round(el / dur, 3), step_ms=round(el / steps * 1e3, 2), steps=steps, audio_s=round(dur, 3))
        except Exception as e:
            res[p] = dict(error=repr(e)[:200])
    print(json.dumps({"bench": res}))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model")
    ap.add_argument("out")
    ap.add_argument("--parity-audio", default="")
    ap.add_argument("--bench-audio", default="")
    ap.add_argument("--no-quantize", action="store_true")
    a = ap.parse_args()
    export_graphs(a.model, a.out)
    for n in ("encoder_step.onnx", "cross_kv.onnx", "decoder_step.onnx"):
        print(f"{n} {os.path.getsize(os.path.join(a.out, n))/1e6:.2f} MB")
    if a.parity_audio:
        parity_check(a.model, a.out, a.parity_audio)
    if not a.no_quantize:
        quantize_models(a.out)
    if a.bench_audio:
        bench(a.out, a.bench_audio)


if __name__ == "__main__":
    main()

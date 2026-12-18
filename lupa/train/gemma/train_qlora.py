import argparse
import gc
import json
import math
import os
import random
import time
from pathlib import Path

os.environ["UNSLOTH_RETURN_HIDDEN_STATES"] = "1"

import torch

from grounding_spec import parse_point

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
ROOT = LUPA_DATA / "train" / "gemma"
DEFAULT_MODEL = ROOT / "models" / "gemma-4-E2B-it"
DEFAULT_ACTIONS = ROOT / "data" / "actions" / "train.jsonl"
DEFAULT_GROUNDING = ROOT / "data" / "grounding" / "train.jsonl"
DEFAULT_OUT = ROOT / "runs" / "lora-e2b"
GROUND_IMG_ROOT = ROOT / "data" / "grounding" / "images"

TARGET_MODULES = r".*language_model.*\.(q_proj|k_proj|v_proj|o_proj|gate_proj|up_proj|down_proj)"
EOT = "<turn|>"


def parse_args():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model-dir", default=str(DEFAULT_MODEL))
    ap.add_argument("--actions", default=str(DEFAULT_ACTIONS))
    ap.add_argument("--grounding", default=str(DEFAULT_GROUNDING))
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--epochs", type=int, default=1)
    ap.add_argument("--max-seq-len", type=int, default=1024)
    ap.add_argument("--image-soft-tokens", type=int, default=560)
    ap.add_argument("--image-root", default=str(GROUND_IMG_ROOT))
    ap.add_argument("--projector-lr", type=float, default=1e-4)
    ap.add_argument("--train-projector", action="store_true")
    ap.add_argument("--vision-lora", action="store_true")
    ap.add_argument("--rank", type=int, default=16)
    ap.add_argument("--alpha", type=int, default=32)
    ap.add_argument("--dropout", type=float, default=0.05)
    ap.add_argument("--lr", type=float, default=2e-4)
    ap.add_argument("--weight-decay", type=float, default=0.01)
    ap.add_argument("--warmup-fraction", type=float, default=0.03)
    ap.add_argument("--batch-size", type=int, default=8)
    ap.add_argument("--grad-accum", type=int, default=2)
    ap.add_argument("--action-repeat", type=int, default=0)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--log-every", type=int, default=10)
    ap.add_argument("--save-every", type=int, default=500)
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--max-steps", type=int, default=0)
    ap.add_argument("--max-samples", type=int, default=0)
    ap.add_argument("--peak-tflops", type=float, default=40.6)
    ap.add_argument("--mfu", type=float, default=0.30)
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--dry-steps", type=int, default=20)
    ap.add_argument("--heldout-desktop", default="")
    ap.add_argument("--heldout-image-root", default="")
    ap.add_argument("--heldout-eval-every", type=int, default=0)
    ap.add_argument("--heldout-eval-at", default="")
    return ap.parse_args()


def load_rows(args):
    actions = []
    with open(args.actions) as f:
        for line in f:
            line = line.strip()
            if line:
                row = json.loads(line)
                for _ in range(args.action_repeat):
                    actions.append(("action", row))
    grounding = []
    with open(args.grounding) as f:
        for line in f:
            line = line.strip()
            if line:
                grounding.append(("grounding", json.loads(line)))
    rows = actions + grounding
    rng = random.Random(args.seed)
    rng.shuffle(rows)
    if args.max_samples:
        rows = rows[: args.max_samples]
    return rows


def normalize_ids(x):
    if isinstance(x, list) and x and isinstance(x[0], list):
        if len(x) == 1:
            return x[0]
        raise ValueError("unexpected batch input_ids")
    return x


def build_action(processor, row):
    ids = processor.apply_chat_template([{"role": "system", "content": row["system"]}, {"role": "user", "content": row["user"]}], add_generation_prompt=True, tokenize=True, return_dict=True)
    prompt = normalize_ids(ids["input_ids"])
    ans = processor.tokenizer(row["assistant"], add_special_tokens=False)["input_ids"]
    eot = processor.tokenizer.convert_tokens_to_ids(EOT)
    nl = processor.tokenizer("\n", add_special_tokens=False)["input_ids"]
    suffix = list(ans) + [eot] + nl
    full = list(prompt) + suffix
    labels = [-100] * len(prompt) + suffix
    return {"input_ids": torch.tensor([full], dtype=torch.long), "attention_mask": torch.ones((1, len(full)), dtype=torch.long), "labels": torch.tensor([labels], dtype=torch.long)}


def build_grounding(processor, row):
    from PIL import Image
    img = Image.open(GROUND_IMG_ROOT / row["image"]).convert("RGB")
    ids = processor.apply_chat_template([{"role": "user", "content": [{"type": "image", "image": img}, {"type": "text", "text": row["prompt"]}]}], add_generation_prompt=True, tokenize=True, return_dict=True)
    prompt = normalize_ids(ids["input_ids"])
    ans = processor.tokenizer(row["answer"], add_special_tokens=False)["input_ids"]
    eot = processor.tokenizer.convert_tokens_to_ids(EOT)
    nl = processor.tokenizer("\n", add_special_tokens=False)["input_ids"]
    suffix = list(ans) + [eot] + nl
    full = list(prompt) + suffix
    labels = [-100] * len(prompt) + suffix
    out = {
        "input_ids": torch.tensor([full], dtype=torch.long),
        "attention_mask": torch.ones((1, len(full)), dtype=torch.long),
        "labels": torch.tensor([labels], dtype=torch.long),
    }
    if "pixel_values" in ids:
        out["pixel_values"] = ids["pixel_values"].to(torch.bfloat16)
    if "image_position_ids" in ids:
        out["image_position_ids"] = ids["image_position_ids"].to(torch.long)
    if "mm_token_type_ids" in ids:
        mm = normalize_ids(ids["mm_token_type_ids"])
        out["mm_token_type_ids"] = torch.tensor([list(mm) + [0] * (len(full) - len(mm))], dtype=torch.long)
    return out


def pad_collate(batch):
    max_len = max(x["input_ids"].shape[1] for x in batch)
    out = {}
    for key in ("input_ids", "attention_mask", "labels"):
        rows = []
        for x in batch:
            t = x[key]
            if t.shape[1] < max_len:
                pad_val = -100 if key == "labels" else 0
                pad = torch.full((t.shape[0], max_len - t.shape[1]), pad_val, dtype=t.dtype)
                t = torch.cat([t, pad], dim=1)
            rows.append(t)
        out[key] = torch.cat(rows, dim=0)
    if any("mm_token_type_ids" in x for x in batch):
        rows = []
        for x in batch:
            t = x.get("mm_token_type_ids")
            if t is None:
                t = torch.zeros_like(x["input_ids"])
            if t.shape[1] < max_len:
                pad = torch.zeros((t.shape[0], max_len - t.shape[1]), dtype=t.dtype)
                t = torch.cat([t, pad], dim=1)
            rows.append(t)
        out["mm_token_type_ids"] = torch.cat(rows, dim=0)
    pv = [x["pixel_values"] for x in batch if "pixel_values" in x]
    if pv:
        out["pixel_values"] = torch.cat(pv, dim=0)
        out["image_position_ids"] = torch.cat([x["image_position_ids"] for x in batch if "image_position_ids" in x], dim=0)
    return out


def hidden_loss(model, base, batch):
    labels = batch["labels"]
    inputs = {k: v for k, v in batch.items() if k != "labels"}
    keep = torch.zeros_like(labels, dtype=torch.bool)
    keep[:, :-1] = labels[:, 1:] != -100
    hidden = model(**inputs, logits_to_keep=0).logits
    logits = base.lm_head(hidden[keep])
    cap = getattr(base.config.get_text_config(), "final_logit_softcapping", None)
    if cap is not None:
        logits = logits / cap
        logits = torch.tanh(logits)
        logits = logits * cap
    targets = labels[:, 1:][labels[:, 1:] != -100]
    return torch.nn.functional.cross_entropy(logits.float(), targets)


class VramMonitor:
    def __init__(self):
        import threading
        self.stop = False
        self.samples = []
        self.thread = threading.Thread(target=self.run, daemon=True)

    def start(self):
        self.thread.start()

    def run(self):
        import subprocess
        while not self.stop:
            try:
                out = subprocess.check_output(["nvidia-smi", "--query-gpu=memory.used", "--format=csv,noheader,nounits"], text=True).strip()
                self.samples.append(int(out.splitlines()[0]))
            except Exception:
                pass
            time.sleep(0.2)

    def finish(self):
        self.stop = True
        self.thread.join(timeout=1.0)
        return (max(self.samples) if self.samples else 0, self.samples[0] if self.samples else 0)


def patch_low_mem_loader():
    import accelerate as accpkg
    import accelerate.big_modeling as abm
    import transformers.integrations.accelerate as tacc
    import transformers.modeling_utils as mu
    from transformers.quantizers.quantizer_bnb_4bit import Bnb4BitHfQuantizer

    mu.caching_allocator_warmup = lambda *a, **k: None

    def no_dispatch(model, *a, **k):
        return model

    tacc.dispatch_model = no_dispatch
    abm.dispatch_model = no_dispatch
    accpkg.dispatch_model = no_dispatch
    mu.accelerate_dispatch = lambda *a, **k: None

    orig_validate = Bnb4BitHfQuantizer.validate_environment

    def validate(self, *args, **kwargs):
        cfg = self.quantization_config
        old = getattr(cfg, "llm_int8_enable_fp32_cpu_offload", False)
        cfg.llm_int8_enable_fp32_cpu_offload = True
        try:
            return orig_validate(self, *args, **kwargs)
        finally:
            cfg.llm_int8_enable_fp32_cpu_offload = old

    Bnb4BitHfQuantizer.validate_environment = validate


def load_unsloth_model(args):
    from unsloth import FastVisionModel
    from transformers import AutoConfig, BitsAndBytesConfig

    patch_low_mem_loader()
    cfg = AutoConfig.from_pretrained(args.model_dir)
    cfg.audio_config = None
    bcfg = BitsAndBytesConfig(
        load_in_4bit=True,
        bnb_4bit_quant_type="nf4",
        bnb_4bit_compute_dtype=torch.bfloat16,
        bnb_4bit_use_double_quant=True,
        bnb_4bit_quant_storage=torch.uint8,
        llm_int8_skip_modules=["lm_head", "model.vision_tower", "model.embed_vision"],
    )
    device_map = {"model.language_model.embed_tokens_per_layer": "cpu", "model.vision_tower": "cpu", "": 0}
    t_load = time.time()
    model, _ = FastVisionModel.from_pretrained(
        args.model_dir,
        config=cfg,
        quantization_config=bcfg,
        load_in_4bit=True,
        device_map=device_map,
        offload_embedding=False,
        use_gradient_checkpointing="unsloth",
        max_seq_length=args.max_seq_len,
    )
    for p in model.parameters():
        p.requires_grad_(False)
    proj = projector_module(model)
    if proj is not None and proj.weight.dtype != torch.bfloat16:
        raise RuntimeError(f"model.embed_vision projector must stay bf16, got {proj.weight.dtype}")
    lm = model.model.language_model
    model.model.vision_tower.to("cuda")
    torch.cuda.empty_cache()
    import unsloth.models.nf4_embedding as nfmod
    nfmod._QUANT_CHUNK_ELEMENTS = 4 * 1024 * 1024
    saved = nfmod.quantize_frozen_embeddings_nf4(model, force=True, verbose=False)
    lm.embed_tokens_per_layer.to("cuda")
    gc.collect()
    torch.cuda.empty_cache()
    vision_lora = bool(getattr(args, "vision_lora", False))
    target_modules = ["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"] if vision_lora else TARGET_MODULES
    model = FastVisionModel.get_peft_model(
        model,
        r=args.rank,
        lora_alpha=args.alpha,
        lora_dropout=args.dropout,
        target_modules=target_modules,
        bias="none",
        finetune_vision_layers=vision_lora,
        finetune_audio_layers=False,
        use_gradient_checkpointing="unsloth",
        random_state=args.seed,
    )
    print(f"loaded unsloth model in {time.time() - t_load:.1f}s nf4_embed_saved={saved / 2**30:.2f}GiB", flush=True)
    return model


def projector_module(model):
    for name, module in model.named_modules():
        if name.endswith("embed_vision.embedding_projection"):
            return module
    return None


def save_projector(model, path):
    from safetensors.torch import save_file
    proj = projector_module(model)
    if proj is None:
        raise RuntimeError("projector module not found")
    tensor = proj.weight.detach().to("cpu", dtype=torch.bfloat16).contiguous()
    save_file({"model.embed_vision.embedding_projection.weight": tensor}, str(path))


def load_projector(model, path):
    from safetensors.torch import load_file
    proj = projector_module(model)
    if proj is None:
        raise RuntimeError("projector module not found")
    state = load_file(str(path))
    tensor = state.get("model.embed_vision.embedding_projection.weight")
    if tensor is None:
        raise RuntimeError(f"projector weight missing in {path}")
    if tuple(tensor.shape) != tuple(proj.weight.shape):
        raise RuntimeError(f"projector shape mismatch: {tuple(tensor.shape)} vs {tuple(proj.weight.shape)}")
    with torch.no_grad():
        proj.weight.copy_(tensor.to(device=proj.weight.device, dtype=proj.weight.dtype))


def load_adapter_weights(model, adapter_file):
    from safetensors.torch import load_file
    weights = load_file(str(adapter_file))
    params = dict(model.named_parameters())
    loaded = 0
    with torch.no_grad():
        for k, v in weights.items():
            mapped = k.replace(".lora_A.weight", ".lora_A.default.weight").replace(".lora_B.weight", ".lora_B.default.weight")
            target = mapped if mapped in params else (k if k in params else None)
            if target is None:
                raise RuntimeError(f"adapter parameter not found in unsloth model: {k}")
            if tuple(params[target].shape) != tuple(v.shape):
                raise RuntimeError(f"adapter shape mismatch for {k}: {tuple(v.shape)} vs {tuple(params[target].shape)}")
            params[target].copy_(v)
            loaded += 1
    return loaded


def rebuild_answer_tail_check(processor, action_row, grounding_row):
    tok = processor.tokenizer
    eot = tok.convert_tokens_to_ids(EOT)
    full = processor.apply_chat_template([{"role": "system", "content": action_row["system"]}, {"role": "user", "content": action_row["user"]}, {"role": "assistant", "content": action_row["assistant"]}], add_generation_prompt=False, tokenize=True, return_dict=True)
    ids = normalize_ids(full["input_ids"])
    nl = tok("\n", add_special_tokens=False)["input_ids"]
    ans = tok(action_row["assistant"], add_special_tokens=False)["input_ids"] + [eot] + nl
    if ids[-len(ans):] != ans:
        raise RuntimeError(f"answer tail mismatch for action: {tok.decode(ids[-len(ans):])!r} vs {tok.decode(ans)!r}")


def dry_run(args, processor, rows):
    from peft import LoraConfig, get_peft_model
    from transformers import Gemma4Config, Gemma4ForConditionalGeneration
    md = args.model_dir
    d = json.load(open(Path(md) / "config.json"))
    tc = d["text_config"]
    tc.update(num_hidden_layers=2, hidden_size=64, intermediate_size=128, num_attention_heads=4, num_key_value_heads=1, head_dim=16, global_head_dim=32, num_global_key_value_heads=1, vocab_size=processor.tokenizer.vocab_size, hidden_size_per_layer_input=16, layer_types=["sliding_attention", "full_attention"], num_kv_shared_layers=0, use_double_wide_mlp=False, max_position_embeddings=2048)
    for k in ("kv_sharing_modes", "per_layer_config"):
        tc.pop(k, None)
    tc["vocab_size_per_layer_input"] = tc["vocab_size"]
    vc = d["vision_config"]
    vc.update(hidden_size=32, intermediate_size=64, num_hidden_layers=1, num_attention_heads=4, num_key_value_heads=4, head_dim=8, max_position_embeddings=2048)
    d["vision_config"] = vc
    d["audio_config"] = None
    cfg = Gemma4Config(**d)
    torch.set_num_threads(min(4, os.cpu_count() or 1))
    model = Gemma4ForConditionalGeneration(cfg).float()
    model.config.use_cache = False
    print(f"dry-run tiny model params={sum(p.numel() for p in model.parameters())/1e6:.1f}M", flush=True)
    for p in model.parameters():
        p.requires_grad_(False)
    lora = LoraConfig(r=args.rank, lora_alpha=args.alpha, lora_dropout=args.dropout, target_modules=TARGET_MODULES, bias="none", task_type="CAUSAL_LM")
    model = get_peft_model(model, lora)
    model.train()
    params = [p for p in model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=args.lr)
    samples = []
    ai = 0
    gi = 0
    acts = [r for k, r in rows if k == "action"]
    grs = [r for k, r in rows if k == "grounding"]
    for i in range(args.dry_steps):
        if i % 2 == 0 and acts:
            samples.append(("action", acts[ai % len(acts)]))
            ai += 1
        elif grs:
            samples.append(("grounding", grs[gi % len(grs)]))
            gi += 1
    times = []
    data_times = []
    losses = []
    act_lens = []
    gr_lens = []
    for i, (kind, row) in enumerate(samples):
        t0 = time.perf_counter()
        batch = build_action(processor, row) if kind == "action" else build_grounding(processor, row)
        data_times.append(time.perf_counter() - t0)
        t1 = time.perf_counter()
        outputs = model(**batch)
        loss = outputs.loss
        loss.backward()
        torch.nn.utils.clip_grad_norm_(params, 1.0)
        opt.step()
        opt.zero_grad(set_to_none=True)
        times.append(time.perf_counter() - t1)
        losses.append(float(loss.detach()))
        seq_len = int(batch["input_ids"].shape[1])
        (act_lens if kind == "action" else gr_lens).append(seq_len)
        print(f"dry step {i + 1}/{len(samples)} kind={kind} loss={losses[-1]:.4f} seq={seq_len} step_ms={(times[-1] + data_times[-1]) * 1000:.1f}", flush=True)
    n_act = sum(1 for k, _ in rows if k == "action")
    n_gr = sum(1 for k, _ in rows if k == "grounding")
    avg_act = sum(act_lens) / len(act_lens) if act_lens else 420
    avg_gr = sum(gr_lens) / len(gr_lens) if gr_lens else 420
    avg_tokens = (avg_act * n_act + avg_gr * n_gr) / max(1, n_act + n_gr)
    total_tokens = n_act * avg_act + n_gr * avg_gr
    active_params = 2.3e9
    vision_params = 0.167e9
    image_tokens_per_ground = 2520
    flops = 6.0 * active_params * total_tokens + 2.0 * vision_params * image_tokens_per_ground * n_gr
    eff_tflops = args.peak_tflops * args.mfu
    est_gpu_hours = flops / (eff_tflops * 1e12) / 3600.0
    result = {
        "dry_run_steps": len(samples),
        "dry_run_mean_total_ms": round(sum(times[i] + data_times[i] for i in range(len(times))) / max(1, len(times)) * 1000, 2),
        "dry_run_mean_compute_ms": round(sum(times) / max(1, len(times)) * 1000, 2),
        "dry_run_mean_data_ms": round(sum(data_times) / max(1, len(data_times)) * 1000, 2),
        "dry_run_loss_first": losses[0] if losses else None,
        "dry_run_loss_last": losses[-1] if losses else None,
        "train_rows_actions": n_act,
        "train_rows_grounding": n_gr,
        "train_rows_total": n_act + n_gr,
        "plugin_tiny_params": sum(p.numel() for p in model.parameters()),
        "trainable_params": sum(p.numel() for p in params),
        "config": {
            "model": "google/gemma-4-E2B-it",
            "quantization": "unsloth nf4 4-bit linear + nf4 per-layer embeddings (vision tower bf16 frozen)",
            "target_modules": TARGET_MODULES,
            "rank": args.rank,
            "alpha": args.alpha,
            "dropout": args.dropout,
            "lr": args.lr,
            "batch_size": args.batch_size,
            "grad_accum": args.grad_accum,
            "effective_batch": args.batch_size * args.grad_accum,
            "max_seq_len": args.max_seq_len,
            "image_soft_tokens": args.image_soft_tokens,
            "epochs": args.epochs,
        },
        "estimated_gpu_hours_per_epoch": round(est_gpu_hours, 2),
        "estimate_assumptions": {
            "avg_tokens_per_sample": avg_tokens,
            "active_lm_params": active_params,
            "vision_params": vision_params,
            "image_patches_per_grounding": image_tokens_per_ground,
            "peak_tflops_rtx3070": args.peak_tflops,
            "mfu": args.mfu,
            "effective_tflops": round(eff_tflops, 2),
        },
    }
    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    (outdir / "dryrun.json").write_text(json.dumps(result, indent=2))
    print(json.dumps(result, indent=2), flush=True)


def build_grounding_prompt(processor, row, image_root):
    from PIL import Image
    img = Image.open(Path(image_root) / row["image"]).convert("RGB")
    ids = processor.apply_chat_template([{"role": "user", "content": [{"type": "image", "image": img}, {"type": "text", "text": row["prompt"]}]}], add_generation_prompt=True, tokenize=True, return_dict=True)
    prompt = normalize_ids(ids["input_ids"])
    out = {
        "input_ids": torch.tensor([prompt], dtype=torch.long),
        "attention_mask": torch.ones((1, len(prompt)), dtype=torch.long),
    }
    if "pixel_values" in ids:
        out["pixel_values"] = ids["pixel_values"].to(torch.bfloat16)
    if "image_position_ids" in ids:
        out["image_position_ids"] = ids["image_position_ids"].to(torch.long)
    if "mm_token_type_ids" in ids:
        mm = normalize_ids(ids["mm_token_type_ids"])
        if len(mm) < len(prompt):
            mm = list(mm) + [0] * (len(prompt) - len(mm))
        out["mm_token_type_ids"] = torch.tensor([list(mm)[:len(prompt)]], dtype=torch.long)
    return out, len(prompt)


def _strip_json_fence(text):
    lines = text.strip().splitlines()
    if lines and lines[0].strip().startswith("```"):
        lines = lines[1:]
    if lines and lines[-1].strip() == "```":
        lines = lines[:-1]
    return "\n".join(lines).strip()


def _grounding_prompt_len(processor, row, image_root):
    if "width" in row and "height" in row:
        w, h = row["width"], row["height"]
    else:
        from PIL import Image
        with Image.open(Path(image_root) / row["image"]) as im:
            w, h = im.size
    soft = getattr(processor.image_processor, "max_soft_tokens", 560)
    max_patches = soft * 9
    factor = math.sqrt(max_patches * 256 / (w * h))
    side = 48
    th = max(1, int(math.floor(factor * h / side)))
    tw = max(1, int(math.floor(factor * w / side)))
    ids = processor.tokenizer.apply_chat_template(
        [{"role": "user", "content": [{"type": "text", "text": row["prompt"]}]}],
        add_generation_prompt=True, tokenize=True,
    )
    if hasattr(ids, "keys"):
        ids = ids["input_ids"]
    if isinstance(ids, list) and ids and isinstance(ids[0], list):
        ids = ids[0]
    return len(ids) + th * tw + 2


def eval_heldout_desktop(model, processor, path, image_root, outdir, step):
    import traceback
    t0 = time.time()
    rows = json.loads(Path(path).read_text())
    outdir = Path(outdir) / "heldout_eval"
    outdir.mkdir(parents=True, exist_ok=True)
    result = {"step": step, "n": len(rows), "correct": 0, "parse_fail": 0, "by_source": {}, "rows": []}
    tok = processor.tokenizer
    cfg = getattr(model, "config", None)
    old_cache = getattr(cfg, "use_cache", None) if cfg is not None else None
    if cfg is not None:
        cfg.use_cache = True
    model.eval()
    batch_size = 4
    try:
        groups = {}
        for index, row in enumerate(rows):
            plen = _grounding_prompt_len(processor, row, image_root)
            groups.setdefault(plen, []).append(index)
        records = {}
        with torch.no_grad():
            for prompt_len in sorted(groups):
                indices = groups[prompt_len]
                for start in range(0, len(indices), batch_size):
                    chunk_indices = indices[start:start + batch_size]
                    count = len(chunk_indices)
                    while len(chunk_indices) < batch_size:
                        chunk_indices = chunk_indices + [chunk_indices[-1]]
                    items = []
                    for index in chunk_indices:
                        inp, actual = build_grounding_prompt(processor, rows[index], image_root)
                        if actual != prompt_len:
                            raise RuntimeError(f"prompt length mismatch {actual} != {prompt_len}")
                        items.append((index, inp))
                    batch = {k: torch.cat([it[1][k] for it in items], dim=0).to("cuda") for k in items[0][1]}
                    gen = model.generate(**batch, max_new_tokens=32, do_sample=False, use_cache=True)
                    for offset in range(count):
                        index = chunk_indices[offset]
                        row = rows[index]
                        text = tok.decode(gen[offset][prompt_len:], skip_special_tokens=False)
                        rec = {"image": row["image"], "source": row["source"], "instruction": row["instruction"], "answer": text, "inside": False}
                        try:
                            point = parse_point(_strip_json_fence(text.split(EOT, 1)[0]))
                            if point is None:
                                result["parse_fail"] += 1
                            else:
                                x, y = point
                                px, py = x / 1000.0 * row["width"], y / 1000.0 * row["height"]
                                bx, by, bw, bh = row["bbox"]
                                rec["inside"] = bx <= px <= bx + bw and by <= py <= by + bh
                        except Exception as e:
                            rec["error"] = str(e)
                        records[index] = rec
        for index in range(len(rows)):
            rec = records[index]
            result["rows"].append(rec)
            if rec["inside"]:
                result["correct"] += 1
            st = result["by_source"].setdefault(rec["source"], {"n": 0, "correct": 0})
            st["n"] += 1
            if rec["inside"]:
                st["correct"] += 1
        result["accuracy"] = result["correct"] / max(1, result["n"])
        result["seconds"] = round(time.time() - t0, 1)
        (outdir / f"heldout_desktop_step{step}.json").write_text(json.dumps(result, indent=2))
        print(f"heldout_desktop step={step} n={result['n']} correct={result['correct']} acc={result['accuracy']:.4f} parse_fail={result['parse_fail']} seconds={result['seconds']}", flush=True)
    except Exception:
        traceback.print_exc()
        (outdir / f"heldout_desktop_step{step}.error.json").write_text(json.dumps({"error": traceback.format_exc()}, indent=2))
    finally:
        model.train()
        if cfg is not None and old_cache is not None:
            cfg.use_cache = old_cache
        torch.cuda.empty_cache()
    return result


def train(args, processor, rows):
    import bitsandbytes as bnb
    from unsloth import FastVisionModel

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    model = load_unsloth_model(args)
    base = model.base_model.model
    proj = projector_module(model)
    proj_params = []
    if args.train_projector:
        if proj is None:
            raise RuntimeError("embed_vision.embedding_projection module not found")
        for p in proj.parameters():
            p.requires_grad_(True)
        proj_params = [p for p in proj.parameters() if p.requires_grad]
    resume_ckpt = None
    if args.resume:
        ckpts = sorted(outdir.glob("checkpoint-*"), key=lambda p: int(p.name.split("-")[-1]) if p.name.split("-")[-1].isdigit() else -1)
        for c in reversed(ckpts):
            if (c / "trainer_state.pt").exists() and (c / "adapter_model.safetensors").exists():
                resume_ckpt = c
                break
    if resume_ckpt is not None:
        loaded = load_adapter_weights(model, resume_ckpt / "adapter_model.safetensors")
        print(f"resuming adapter from {resume_ckpt} ({loaded} tensors)", flush=True)
        if args.train_projector:
            ppath = resume_ckpt / "projector.safetensors"
            if ppath.exists():
                load_projector(model, ppath)
                print(f"resuming projector from {ppath}", flush=True)
            else:
                print(f"no projector state in {resume_ckpt}", flush=True)
    model.train()
    if hasattr(model, "enable_input_require_grads"):
        model.enable_input_require_grads()
    params = [p for p in model.parameters() if p.requires_grad]
    proj_ids = {id(p) for p in proj_params}
    lora_params = [p for p in params if id(p) not in proj_ids]
    opt_groups = [{"params": lora_params, "lr": args.lr}]
    if proj_params:
        opt_groups.append({"params": proj_params, "lr": args.projector_lr})
    opt = bnb.optim.AdamW8bit(opt_groups, lr=args.lr, weight_decay=args.weight_decay)
    print(f"optimizer={type(opt).__name__} projector_params={sum(p.numel() for p in proj_params)} projector_lr={args.projector_lr}", flush=True)
    steps_per_epoch = max(1, math.ceil(len(rows) / (args.batch_size * args.grad_accum)))
    total_steps = steps_per_epoch * args.epochs
    if args.max_steps:
        total_steps = min(total_steps, args.max_steps)
    warmup = max(1, int(total_steps * args.warmup_fraction))

    def lr_lambda(step):
        if step < warmup:
            return step / warmup
        return max(0.0, 0.5 * (1.0 + math.cos(math.pi * (step - warmup) / max(1, total_steps - warmup))))

    sched = torch.optim.lr_scheduler.LambdaLR(opt, lr_lambda)
    state = None
    if resume_ckpt is not None:
        state = torch.load(resume_ckpt / "trainer_state.pt", map_location="cpu", weights_only=False)
        if "optimizer" in state:
            opt.load_state_dict(state["optimizer"])
        if "scheduler" in state:
            sched.load_state_dict(state["scheduler"])
        else:
            for _ in range(int(state.get("step", 0))):
                sched.step()
    meta = vars(args).copy()
    meta["stack"] = "unsloth"
    meta["trainable_params"] = sum(p.numel() for p in params)
    meta["projector_params"] = sum(p.numel() for p in proj_params)
    meta["lora_params"] = sum(p.numel() for p in lora_params)
    meta["total_params"] = sum(p.numel() for p in model.parameters())
    (outdir / "train_config.json").write_text(json.dumps(meta, indent=2))
    load_alloc = torch.cuda.memory_allocated() / 2**30
    load_res = torch.cuda.memory_reserved() / 2**30
    print(f"rows={len(rows)} trainable={meta['trainable_params']} total={meta['total_params']} steps_per_epoch={steps_per_epoch} total_steps={total_steps} vram_alloc={load_alloc:.2f}GiB vram_reserved={load_res:.2f}GiB", flush=True)
    step = int(state["step"]) if state else 0
    start_epoch = int(state["epoch"]) if state else 0
    start_pos = int(state["pos"]) if state else 0
    accum = 0
    running = torch.zeros((), device="cuda")
    accum_samples = 0
    accum_data_s = 0.0
    accum_model_s = 0.0
    step_losses = {}
    t_start = time.time()
    resume_step = step
    stop = False
    mon = VramMonitor()
    mon.start()

    def write_stats(final=False):
        secs = time.time() - t_start
        peak_alloc = torch.cuda.max_memory_allocated() / 2**30
        peak_res = torch.cuda.max_memory_reserved() / 2**30
        cur_alloc = torch.cuda.memory_allocated() / 2**30
        vals = list(step_losses.values())
        return {
            "steps": step,
            "total_steps": total_steps,
            "seconds": round(secs, 1),
            "sec_per_step": round(secs / max(1, step - resume_step), 3),
            "trainable_params": meta["trainable_params"],
            "vram_after_load_gib": round(load_alloc, 2),
            "vram_peak_allocated_gib": round(peak_alloc, 2),
            "vram_peak_reserved_gib": round(peak_res, 2),
            "vram_current_allocated_gib": round(cur_alloc, 2),
            "peak_nvidia_smi_mib": max(mon.samples) if mon.samples else 0,
            "baseline_nvidia_smi_mib": mon.samples[0] if mon.samples else 0,
            "loss_first": vals[0] if vals else None,
            "loss_last": vals[-1] if vals else None,
            "loss_mean": round(sum(vals) / len(vals), 5) if vals else None,
        }

    for epoch in range(start_epoch, args.epochs):
        if stop:
            break
        epoch_rng = random.Random(args.seed * 1000 + epoch)
        order = list(range(len(rows)))
        epoch_rng.shuffle(order)
        start_bi = start_pos if epoch == start_epoch else 0
        for bi in range(start_bi, len(order), args.batch_size):
            if step >= total_steps:
                stop = True
                break
            idxs = order[bi:bi + args.batch_size]
            batch_list = []
            t0 = time.perf_counter()
            for idx in idxs:
                kind, row = rows[idx]
                b = build_action(processor, row) if kind == "action" else build_grounding(processor, row)
                if b["input_ids"].shape[1] > args.max_seq_len:
                    continue
                batch_list.append(b)
            if not batch_list:
                continue
            batch = pad_collate(batch_list)
            batch = {k: v.to("cuda") for k, v in batch.items()}
            accum_data_s += time.perf_counter() - t0
            t1 = time.perf_counter()
            loss_full = hidden_loss(model, base, batch)
            loss = loss_full / args.grad_accum
            loss.backward()
            accum_model_s += time.perf_counter() - t1
            running = running + loss_full.detach()
            accum += 1
            accum_samples += len(batch_list)
            if accum >= args.grad_accum:
                torch.nn.utils.clip_grad_norm_(params, 1.0)
                opt.step()
                sched.step()
                opt.zero_grad(set_to_none=True)
                accum = 0
                step += 1
                cur_loss = float(running.item()) / max(1, accum_samples)
                step_losses[step] = cur_loss
                running = torch.zeros((), device="cuda")
                accum_samples = 0
                pos_after = bi + args.batch_size
                if step % args.log_every == 0:
                    dt = time.time() - t_start
                    p_alloc = torch.cuda.max_memory_allocated() / 2**30
                    p_res = torch.cuda.max_memory_reserved() / 2**30
                    sm = max(mon.samples) if mon.samples else 0
                    print(f"step={step}/{total_steps} loss={cur_loss:.4f} lr={sched.get_last_lr()[0]:.2e} elapsed={dt:.0f}s s/step={dt / max(1, step - resume_step):.2f} data_s={accum_data_s:.2f} model_s={accum_model_s:.2f} peak_alloc={p_alloc:.2f}GiB peak_res={p_res:.2f}GiB sm_peak={sm}MiB", flush=True)
                accum_data_s = 0.0
                accum_model_s = 0.0
                if args.save_every and step % args.save_every == 0:
                    ckpt = outdir / f"checkpoint-{step}"
                    ckpt.mkdir(parents=True, exist_ok=True)
                    model.save_pretrained(ckpt)
                    if args.train_projector:
                        save_projector(model, ckpt / "projector.safetensors")
                    torch.save({"step": step, "epoch": epoch, "pos": pos_after, "optimizer": opt.state_dict(), "scheduler": sched.state_dict()}, ckpt / "trainer_state.pt")
                    (outdir / "train_stats.json").write_text(json.dumps(write_stats(), indent=2))
                    print(f"saved checkpoint-{step}", flush=True)
                eval_at = {int(v) for v in args.heldout_eval_at.split(",") if v.strip()} if args.heldout_eval_at else set()
                if args.heldout_desktop and ((args.heldout_eval_every and step % args.heldout_eval_every == 0) or step in eval_at):
                    eval_heldout_desktop(model, processor, args.heldout_desktop, args.heldout_image_root, outdir, step)
        if stop:
            break
        if epoch + 1 >= args.epochs:
            epoch += 1
            break
        epoch += 1
    stats = write_stats(True)
    mon.finish()
    stats["peak_nvidia_smi_mib"] = max(mon.samples) if mon.samples else 0
    stats["baseline_nvidia_smi_mib"] = mon.samples[0] if mon.samples else 0
    model.save_pretrained(outdir)
    if args.train_projector:
        save_projector(model, outdir / "projector.safetensors")
    processor.save_pretrained(outdir)
    (outdir / "train_stats.json").write_text(json.dumps(stats, indent=2))
    print(f"done steps={step} out={outdir}", flush=True)
    print(json.dumps(stats, indent=2), flush=True)


def _expected_soft_tokens(width, height, soft_tokens):
    max_patches = soft_tokens * 9
    factor = math.sqrt(max_patches * 256 / (width * height))
    side = 48
    th = max(1, int(math.floor(factor * height / side))) * side
    tw = max(1, int(math.floor(factor * width / side))) * side
    return (th // side) * (tw // side)


def _gguf_chat_template(gguf_path):
    if not gguf_path.is_file():
        return None
    try:
        import sys
        sys.path.insert(0, str(LUPA_DATA / "runtime" / "llama-mtmd" / "gguf-py"))
        import gguf
        value = gguf.GGUFReader(str(gguf_path)).fields["tokenizer.chat_template"].contents()
        return value.decode() if isinstance(value, bytes) else value
    except Exception:
        return None


def assert_processor_contract(processor, args):
    import hashlib
    from PIL import Image
    template = processor.tokenizer.chat_template
    template_file = (Path(args.model_dir) / "chat_template.jinja").read_text()
    if template != template_file:
        raise RuntimeError("processor chat template differs from chat_template.jinja")
    expected_sha = "0a2c8073c878ab1da004bee933a998606537bbb62016310352c7285c3f01c5b5"
    digest = hashlib.sha256(template.encode()).hexdigest()
    if digest != expected_sha:
        raise RuntimeError(f"chat template sha256 {digest} != GGUF parity sha {expected_sha}")
    gguf_template = _gguf_chat_template(LUPA_DATA / "models" / "omni" / "gemma-4-E2B-it-Q4_0.gguf")
    if gguf_template is not None and gguf_template != template:
        raise RuntimeError("GGUF chat template differs from processor chat template")
    width, height = 1600, 900
    ids = processor.apply_chat_template(
        [{"role": "user", "content": [{"type": "image", "image": Image.new("RGB", (width, height), (128, 128, 128))}, {"type": "text", "text": "Save"}]}],
        add_generation_prompt=True, tokenize=True, return_dict=True,
    )
    mm = normalize_ids(ids["mm_token_type_ids"])
    tokens = sum(1 for value in mm if value == 1)
    expected = _expected_soft_tokens(width, height, args.image_soft_tokens)
    if tokens != expected or (args.image_soft_tokens == 560 and tokens != 527):
        raise RuntimeError(f"processor soft-token count {tokens} != {expected} (527 for 560) at {width}x{height}")
    print(f"processor contract ok: soft_tokens={tokens} at {args.image_soft_tokens} for {width}x{height}; chat_template sha256={digest[:16]}", flush=True)


def main():
    args = parse_args()
    if args.heldout_desktop:
        if not args.heldout_image_root:
            raise SystemExit("--heldout-desktop requires explicit --heldout-image-root")
        if Path(args.heldout_image_root).resolve() == Path(args.image_root).resolve():
            raise SystemExit("--heldout-image-root must differ from --image-root")
    if not args.dry_run:
        from unsloth import FastVisionModel
    from transformers import AutoProcessor
    processor = AutoProcessor.from_pretrained(args.model_dir)
    global GROUND_IMG_ROOT
    GROUND_IMG_ROOT = Path(args.image_root)
    if args.image_soft_tokens != getattr(processor.image_processor, "max_soft_tokens", 560):
        processor.image_processor.max_soft_tokens = args.image_soft_tokens
        processor.image_seq_length = args.image_soft_tokens
    assert_processor_contract(processor, args)
    rows = load_rows(args)
    acts = [r for k, r in rows if k == "action"]
    grs = [r for k, r in rows if k == "grounding"]
    if acts and grs and not args.dry_run:
        rebuild_answer_tail_check(processor, acts[0], grs[0])
    if args.dry_run:
        dry_run(args, processor, rows)
        return
    if not torch.cuda.is_available():
        raise SystemExit("CUDA is required for real training; use --dry-run for CPU pipeline check")
    train(args, processor, rows)


if __name__ == "__main__":
    main()

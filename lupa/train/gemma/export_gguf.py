import argparse
import json
import math
import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import torch
from safetensors import safe_open

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
ROOT = LUPA_DATA / "train" / "gemma"
LLAMA = LUPA_DATA / "runtime" / "llama-mtmd"
MODELS_OMNI = LUPA_DATA / "models" / "omni"


def parse_args():
    ap = argparse.ArgumentParser()
    ap.add_argument("--adapter", default=str(ROOT / "runs" / "lora-e2b"))
    ap.add_argument("--base", default=str(ROOT / "models" / "gemma-4-E2B-it"))
    ap.add_argument("--work", default=str(ROOT / "runs" / "export"))
    ap.add_argument("--gguf", default=str(ROOT / "runs" / "export" / "gemma-4-E2B-it-lupa-Q4_0.gguf"))
    ap.add_argument("--mmproj", default=str(MODELS_OMNI / "mmproj-gemma-4-E2B-it-Q8_0.gguf"))
    ap.add_argument("--llama-dir", default=str(LLAMA))
    ap.add_argument("--python", default=str(ROOT / "venv-unsloth" / "bin" / "python"))
    ap.add_argument("--quant", default="Q4_0")
    ap.add_argument("--keep-bf16", action="store_true")
    ap.add_argument("--skip-quantize", action="store_true")
    return ap.parse_args()


def load_lora_into_map(adapter_dir):
    adapter_dir = Path(adapter_dir)
    cfg_path = adapter_dir / "adapter_config.json"
    if not cfg_path.exists():
        raise SystemExit(f"missing adapter_config.json in {adapter_dir}")
    cfg = json.loads(cfg_path.read_text())
    if cfg.get("use_dora"):
        raise SystemExit("DoRA adapters are not supported by this streaming merger")
    r = int(cfg["r"])
    alpha = float(cfg["lora_alpha"])
    scale = alpha / math.sqrt(r) if cfg.get("use_rslora") else alpha / r
    rank_pattern = cfg.get("rank_pattern") or {}
    alpha_pattern = cfg.get("alpha_pattern") or {}
    weights_path = adapter_dir / "adapter_model.safetensors"
    if not weights_path.exists():
        raise SystemExit(f"missing {weights_path}")
    lora = {}
    with safe_open(str(weights_path), framework="pt", device="cpu") as f:
        keys = list(f.keys())
        pairs = {}
        for k in keys:
            if ".lora_A." in k:
                base = k.replace("base_model.model.", "").replace(".lora_A.", ".")
                base = base.rsplit(".", 1)[0] + ".weight"
                pairs.setdefault(base, {})["A"] = k
            elif ".lora_B." in k:
                base = k.replace("base_model.model.", "").replace(".lora_B.", ".")
                base = base.rsplit(".", 1)[0] + ".weight"
                pairs.setdefault(base, {})["B"] = k
        for base, pair in pairs.items():
            if "A" not in pair or "B" not in pair:
                raise SystemExit(f"incomplete LoRA pair for {base}")
            mod = base[: -len(".weight")]
            r_eff = int(rank_pattern.get(mod, r))
            alpha_eff = float(alpha_pattern.get(mod, alpha)) if alpha_pattern else alpha
            sc = alpha_eff / math.sqrt(r) if cfg.get("use_rslora") else alpha_eff / r_eff
            lora[base] = (f.get_tensor(pair["A"]), f.get_tensor(pair["B"]), sc)
    return lora, cfg, scale


def copy_stream(src, dst, start, length, buf=8 * 1024 * 1024):
    with open(src, "rb") as fi, open(dst, "r+b") as fo:
        fi.seek(start)
        fo.seek(start)
        remaining = length
        while remaining > 0:
            chunk = fi.read(min(buf, remaining))
            if not chunk:
                raise IOError("unexpected eof")
            fo.write(chunk)
            remaining -= len(chunk)


def load_projector_weights(adapter_dir):
    p = Path(adapter_dir) / "projector.safetensors"
    if not p.exists():
        return {}
    out = {}
    with safe_open(str(p), framework="pt", device="cpu") as f:
        for k in f.keys():
            out[k] = f.get_tensor(k)
    return out


def merge_safetensors(base_file, out_file, lora, overrides=None):
    overrides = overrides or {}
    with open(base_file, "rb") as f:
        n = struct.unpack("<Q", f.read(8))[0]
        header = json.loads(f.read(n))
        data_start = 8 + n
    meta = header.get("__metadata__")
    tensors = {k: v for k, v in header.items() if k != "__metadata__"}
    for base_key, (A, B, _sc) in lora.items():
        if base_key not in tensors:
            raise SystemExit(f"adapter target not in base checkpoint: {base_key}")
        expect = (int(B.shape[0]), int(A.shape[1]))
        if tuple(tensors[base_key]["shape"]) != expect:
            raise SystemExit(f"shape mismatch for {base_key}: {tensors[base_key]['shape']} vs {list(expect)}")
    for base_key, tensor in overrides.items():
        if base_key not in tensors:
            raise SystemExit(f"projector target not in base checkpoint: {base_key}")
        if tuple(tensors[base_key]["shape"]) != tuple(tensor.shape):
            raise SystemExit(f"shape mismatch for {base_key}: {tensors[base_key]['shape']} vs {list(tensor.shape)}")
    new_header = {}
    offset = 0
    order = list(tensors.keys())
    for k in order:
        t = tensors[k]
        numel = 1
        for s in t["shape"]:
            numel *= int(s)
        size_bytes = {"F32": 4, "F16": 2, "BF16": 2, "F64": 8, "I64": 8, "I32": 4, "I16": 2, "I8": 1, "U8": 1, "BOOL": 1}.get(t["dtype"])
        if size_bytes is None:
            size_bytes = t["data_offsets"][1] - t["data_offsets"][0]
            size_bytes = size_bytes // numel if numel else size_bytes
        nbytes = numel * size_bytes
        new_header[k] = {"dtype": t["dtype"], "shape": t["shape"], "data_offsets": [offset, offset + nbytes]}
        offset += nbytes
    if meta:
        new_header["__metadata__"] = meta
    hdr_bytes = json.dumps(new_header, separators=(",", ":")).encode("utf-8")
    pad = (8 - (len(hdr_bytes) % 8)) % 8
    hdr_bytes += b" " * pad
    merged = lora
    total = offset
    with open(out_file, "wb") as fo:
        fo.write(struct.pack("<Q", len(hdr_bytes)))
        fo.write(hdr_bytes)
        fo.truncate(8 + len(hdr_bytes) + total)
    base_data_start = data_start
    out_data_start = 8 + len(hdr_bytes)
    with open(base_file, "rb") as fi, safe_open(str(base_file), framework="pt", device="cpu") as sf:
        for k in order:
            t = tensors[k]
            nbytes = t["data_offsets"][1] - t["data_offsets"][0]
            out_off = out_data_start + new_header[k]["data_offsets"][0]
            if k in overrides:
                base_t = sf.get_tensor(k)
                vals = overrides[k].to(torch.bfloat16)
                if vals.shape != base_t.shape:
                    raise RuntimeError(f"shape mismatch for {k}")
                arr = vals.contiguous().view(torch.uint8).numpy().tobytes()
                if len(arr) != nbytes:
                    raise RuntimeError(f"size mismatch writing {k}: {len(arr)} vs {nbytes}")
                with open(out_file, "r+b") as fo:
                    fo.seek(out_off)
                    fo.write(arr)
            elif k in merged:
                A, B, sc = merged[k]
                base_t = sf.get_tensor(k).to(torch.float32)
                delta = (B.to(torch.float32) @ A.to(torch.float32)) * sc
                vals = (base_t + delta).to(torch.bfloat16)
                if vals.shape != base_t.shape:
                    raise RuntimeError(f"shape mismatch for {k}")
                arr = vals.contiguous().view(torch.uint8).numpy().tobytes()
                if len(arr) != nbytes:
                    raise RuntimeError(f"size mismatch writing {k}: {len(arr)} vs {nbytes}")
                with open(out_file, "r+b") as fo:
                    fo.seek(out_off)
                    fo.write(arr)
            else:
                fi.seek(base_data_start + t["data_offsets"][0])
                with open(out_file, "r+b") as fo:
                    fo.seek(out_off)
                    rem = nbytes
                    while rem > 0:
                        chunk = fi.read(min(8 * 1024 * 1024, rem))
                        if not chunk:
                            raise IOError("unexpected eof copying tensor")
                        fo.write(chunk)
                        rem -= len(chunk)


def run(cmd, **kw):
    print("+", " ".join(str(c) for c in cmd), flush=True)
    r = subprocess.run([str(c) for c in cmd], **kw)
    if r.returncode != 0:
        raise SystemExit(f"command failed rc={r.returncode}: {cmd}")


def build_mmproj(merged_dir, out_path, python, llama_dir, model_name):
    out_path = Path(out_path)
    tmp = out_path.with_name(out_path.name + ".tmp")
    for path in (out_path, tmp):
        if path.exists() or path.is_symlink():
            path.unlink()
    conv_env = dict(os.environ)
    conv_env["LLAMA_DIR"] = str(llama_dir)
    run([
        python,
        str(Path(__file__).with_name("convert_lowmem.py")),
        str(merged_dir),
        "--outfile", str(tmp),
        "--outtype", "q8_0",
        "--mmproj",
        "--model-name", model_name,
    ], env=conv_env)
    os.replace(tmp, out_path)
    return out_path


def file_sha256(path):
    import hashlib
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(8 * 1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    args = parse_args()
    adapter = Path(args.adapter)
    base = Path(args.base)
    work = Path(args.work)
    work.mkdir(parents=True, exist_ok=True)
    merged_dir = work / "merged-hf"
    merged_dir.mkdir(parents=True, exist_ok=True)
    lora, adapter_cfg, scale = load_lora_into_map(adapter)
    projector = load_projector_weights(adapter)
    projector_trained = bool(projector)
    vision_trained = any("vision_tower" in k for k in lora)
    print(f"lora targets={len(lora)} projector_tensors={len(projector)} vision_tower_lora={vision_trained} r={adapter_cfg['r']} alpha={adapter_cfg['lora_alpha']} scale={scale}", flush=True)
    base_file = base / "model.safetensors"
    if not base_file.exists():
        raise SystemExit(f"missing base {base_file}")
    out_file = merged_dir / "model.safetensors"
    merge_safetensors(base_file, out_file, lora, projector)
    del lora, projector
    import gc
    gc.collect()
    for name in ["config.json", "processor_config.json", "tokenizer.json", "tokenizer_config.json", "chat_template.jinja", "generation_config.json", "README.md"]:
        src = base / name
        if src.exists():
            shutil.copy2(src, merged_dir / name)
    print(f"merged {out_file} bytes={out_file.stat().st_size}", flush=True)
    bf16_gguf = work / "gemma-4-E2B-it-lupa-bf16.gguf"
    gguf_path = Path(args.gguf)
    gguf_path.parent.mkdir(parents=True, exist_ok=True)
    llama_dir = Path(args.llama_dir)
    if args.skip_quantize:
        outtype = "bf16"
        final_gguf = gguf_path
    else:
        outtype = "bf16"
        final_gguf = gguf_path
    conv_env = dict(os.environ)
    conv_env["LLAMA_DIR"] = str(llama_dir)
    run([
        args.python,
        str(Path(__file__).with_name("convert_lowmem.py")),
        str(merged_dir),
        "--outfile", str(bf16_gguf),
        "--outtype", outtype,
    ], env=conv_env)
    mmproj_out = None
    if not args.skip_quantize:
        qbin = llama_dir / "build" / "bin" / "llama-quantize"
        if not qbin.exists():
            run(["cmake", "--build", str(llama_dir / "build"), "--target", "llama-quantize", "-j", "4"])
        env = dict(os.environ)
        env["LD_LIBRARY_PATH"] = str(llama_dir / "build" / "bin") + ":" + env.get("LD_LIBRARY_PATH", "")
        run([str(qbin), str(bf16_gguf), str(final_gguf), args.quant], env=env)
        if not args.keep_bf16 and final_gguf.exists():
            bf16_gguf.unlink()
    base_mmproj = Path(args.mmproj)
    mmproj_out = build_mmproj(merged_dir, work / base_mmproj.name, args.python, llama_dir, base.name)
    manifest = {
        "gguf": str(final_gguf),
        "mmproj": str(mmproj_out),
        "merged_hf": str(merged_dir),
        "adapter": str(adapter),
        "quant": args.quant,
        "projector_trained": projector_trained,
        "vision_tower_trained": vision_trained,
        "mmproj_rebuilt": True,
        "mmproj_reused": False,
        "mmproj_sha256": file_sha256(mmproj_out),
        "mmproj_matches_base": base_mmproj.is_file() and file_sha256(mmproj_out) == file_sha256(base_mmproj),
    }
    (work / "EXPORT.json").write_text(json.dumps(manifest, indent=2))
    print(json.dumps(manifest, indent=2), flush=True)


if __name__ == "__main__":
    main()

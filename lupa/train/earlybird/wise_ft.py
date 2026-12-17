import argparse
import os
import shutil

from safetensors.torch import load_file, save_file


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stock", required=True)
    ap.add_argument("--ft", required=True)
    ap.add_argument("--tag", required=True)
    ap.add_argument("--alphas", default="0.5,0.6,0.7,0.8,0.9")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    stock = load_file(os.path.join(a.stock, "model.safetensors"))
    ft = load_file(os.path.join(a.ft, "model.safetensors"))
    if set(stock) != set(ft):
        raise SystemExit(f"key mismatch: {set(stock) ^ set(ft)}")
    for k in stock:
        if stock[k].shape != ft[k].shape:
            raise SystemExit(f"shape mismatch {k}: {stock[k].shape} vs {ft[k].shape}")
    for alpha_s in a.alphas.split(","):
        alpha = float(alpha_s)
        tag = f"{a.tag}_a{int(round(alpha * 100))}"
        dst = os.path.join(a.out, tag)
        model_dir = os.path.join(dst, "model")
        os.makedirs(model_dir, exist_ok=True)
        merged = {}
        for k, s in stock.items():
            f = ft[k]
            if s.is_floating_point() and f.is_floating_point():
                merged[k] = ((1.0 - alpha) * s.float() + alpha * f.float()).to(s.dtype)
            else:
                merged[k] = s.clone()
        save_file(merged, os.path.join(model_dir, "model.safetensors"), metadata={"format": "pt"})
        for name in os.listdir(a.stock):
            if name == "model.safetensors":
                continue
            src = os.path.join(a.stock, name)
            if os.path.isfile(src):
                shutil.copy(src, os.path.join(model_dir, name))
        print(f"{tag}: alpha={alpha}")


if __name__ == "__main__":
    main()

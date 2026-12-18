#!/usr/bin/env python3
import argparse
import sys
from pathlib import Path

import torch
import torch.nn as nn

from eval_detector import build_model, build_model_deim

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

DATA_ROOT = paths.data()


class ExportModel(nn.Module):
    def __init__(self, model, post):
        super().__init__()
        self.model = model
        self.post = post

    def forward(self, images, orig_target_sizes):
        return self.post(self.model(images), orig_target_sizes)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dfine", default=str(DATA_ROOT / "train/detector/D-FINE"))
    ap.add_argument("--deim", default=str(DATA_ROOT / "train/detector/DEIM"))
    ap.add_argument("--framework", choices=["dfine", "deim"], default="dfine")
    ap.add_argument("--config", required=True)
    ap.add_argument("--checkpoint", required=True)
    ap.add_argument("--out", default=str(DATA_ROOT / "models/detector/dfine_n_ui.onnx"))
    ap.add_argument("--opset", type=int, default=16)
    args = ap.parse_args()
    if args.framework == "deim":
        model, post, _ = build_model_deim(args.deim, args.config, args.checkpoint)
    else:
        model, post, _ = build_model(args.dfine, args.config, args.checkpoint)
    wrapper = ExportModel(model, post).eval()
    data = torch.rand(1, 3, 640, 640)
    size = torch.tensor([[640, 640]], dtype=torch.int64)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    torch.onnx.export(
        wrapper,
        (data, size),
        str(out),
        input_names=["images", "orig_target_sizes"],
        output_names=["labels", "boxes", "scores"],
        dynamic_axes={"images": {0: "N"}, "orig_target_sizes": {0: "N"}},
        opset_version=args.opset,
        do_constant_folding=True,
    )
    import onnx
    m = onnx.load(str(out), load_external_data=True)
    for init in m.graph.initializer:
        init.external_data.clear()
        init.data_location = onnx.TensorProto.DEFAULT
    onnx.save(m, str(out))
    data_file = Path(str(out) + ".data")
    if data_file.exists():
        data_file.unlink()
    m = onnx.load(str(out))
    onnx.checker.check_model(m)
    print(f"wrote {out} ({out.stat().st_size / 1e6:.2f} MB)")


if __name__ == "__main__":
    main()

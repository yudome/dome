import json
import os
import runpy
import struct
import sys
from pathlib import Path

import numpy as np

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
LLAMA_DIR = Path(os.environ.get("LLAMA_DIR", LUPA_DATA / "runtime" / "llama-mtmd"))
sys.path.insert(0, str(LLAMA_DIR))
sys.path.insert(1, str(LLAMA_DIR / "gguf-py"))

import gguf
from conversion.gemma import Gemma3Model

_orig_modify = Gemma3Model.modify_tensors


def _ple_stream(model, data_torch, name):
    vocab, hidden = (int(x) for x in data_torch.shape)
    target_vocab = int(model.hparams.get("vocab_size", vocab))
    if vocab > target_vocab:
        raise ValueError(f"embedding rows {vocab} exceed vocab_size {target_vocab}")
    st_file = Path(model.dir_model) / "model.safetensors"
    with open(st_file, "rb") as f:
        header_len = struct.unpack("<Q", f.read(8))[0]
        header = json.loads(f.read(header_len))
        data_start = 8 + header_len
    candidates = [name]
    if name.startswith("model."):
        candidates.append("model.language_model." + name[len("model."):])
    src = next((k for k in candidates if k in header), None)
    if src is None:
        matches = [k for k in header if k.endswith(name) or name.endswith(k)]
        if len(matches) != 1:
            raise KeyError(f"cannot locate {name} in {st_file}: {matches[:4]}")
        src = matches[0]
    info = header[src]
    if info["dtype"] != "BF16":
        raise ValueError(f"{src} is {info['dtype']}, expected BF16")
    byte_off = data_start + info["data_offsets"][0]
    rows = np.memmap(st_file, dtype=np.uint16, mode="r", offset=byte_off, shape=(vocab, hidden))
    chunk_rows = 1024

    def chunk(start, stop):
        def load():
            arr = np.asarray(rows[start:stop], dtype=np.uint16)
            return (arr.astype(np.uint32) << 16).view(np.float32).copy()
        return load

    chunks = [chunk(s, min(s + chunk_rows, vocab)) for s in range(0, vocab, chunk_rows)]
    if target_vocab > vocab:
        chunks.append(lambda: np.zeros((target_vocab - vocab, hidden), dtype=np.float32))
    table = gguf.LazyChunkedTensor(chunks, shape=(target_vocab, hidden), dtype=np.float32)
    gname = gguf.TENSOR_NAMES[gguf.MODEL_TENSOR.PER_LAYER_TOKEN_EMBD] + ".weight"
    return [(gname, table)]


def _modify_tensors(self, data_torch, name, bid):
    if "embed_tokens_per_layer" in name:
        yield from _ple_stream(self, data_torch, name)
        return
    yield from _orig_modify(self, data_torch, name, bid)


Gemma3Model.modify_tensors = _modify_tensors

if __name__ == "__main__":
    runpy.run_path(str(LLAMA_DIR / "convert_hf_to_gguf.py"), run_name="__main__")

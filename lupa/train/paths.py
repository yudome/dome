import json
import os
import shutil
import subprocess
from pathlib import Path


def _env(name: str) -> str | None:
    value = os.environ.get(name)
    return value if value else None


def _home() -> Path:
    return Path(os.environ.get("HOME") or "")


def data() -> Path:
    value = _env("LUPA_DATA")
    return Path(value) if value else _home() / "lupa-data"


def models() -> Path:
    value = _env("LUPA_MODELS_DIR")
    return Path(value) if value else data() / "models"


def cache() -> Path:
    return data() / "cache"


def memory() -> Path:
    return data() / "memory" / "memory.redb"


def eval() -> Path:
    value = _env("LUPA_EVAL_DIR")
    return Path(value) if value else data() / "eval"


def train() -> Path:
    value = _env("LUPA_TRAIN_DIR")
    return Path(value) if value else data() / "train"


def runtime() -> Path:
    return data() / "runtime"


def llama_mtmd() -> Path:
    value = _env("LUPA_LLAMA_MTMD_DIR")
    return Path(value) if value else runtime() / "llama-mtmd"


def all_paths() -> dict[str, Path]:
    return {
        "data": data(),
        "models": models(),
        "cache": cache(),
        "memory": memory(),
        "eval": eval(),
        "train": train(),
        "runtime": runtime(),
        "llama_mtmd": llama_mtmd(),
    }


def check() -> None:
    binary = shutil.which("lupa")
    if binary is None:
        return
    output = subprocess.run(
        [binary, "paths", "--json"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    actual = {key: Path(value) for key, value in json.loads(output).items()}
    expected = all_paths()
    if actual != expected:
        raise AssertionError(f"paths mismatch: lupa={actual} python={expected}")


if __name__ == "__main__":
    check()
    print("paths ok")

import os
from pathlib import Path


def data_dir():
    return Path(os.environ.get("LUPA_DATA") or Path.home() / "lupa-data")

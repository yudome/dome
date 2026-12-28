#!/usr/bin/env python3
import os
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def main():
    repo = root()
    srcdir = os.environ.get("TEST_SRCDIR")
    ws = os.environ.get("TEST_WORKSPACE")
    gate = None
    if srcdir and ws:
        candidate = Path(srcdir) / ws / "desktop" / "check" / "gate"
        if candidate.is_file():
            gate = candidate
    if gate is None:
        gate = repo / "target" / "bin" / "desktop" / "check" / "gate"
    for sub in ("desktop", "desktop/starter"):
        result = subprocess.run([str(gate), "--root", str(repo / sub)])
        if result.returncode != 0:
            raise SystemExit(result.returncode)
    print("desktop code gate clean")


if __name__ == "__main__":
    main()

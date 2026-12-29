#!/usr/bin/env python3
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def main():
    srcdir = os.environ.get("TEST_SRCDIR")
    ws = os.environ.get("TEST_WORKSPACE")
    temp = None
    if srcdir and ws:
        base = Path(srcdir) / ws
        gate = base / "desktop" / "check" / "gate"
        temp = Path(tempfile.mkdtemp(prefix="dome-gate-test-"))
        desktop = temp / "desktop"
        desktop.mkdir()
        for source, dest in (
            ("check", "check"),
            ("examples", "examples"),
            ("kit", "kit"),
            ("kit-macro", "kit/macro"),
            ("kit-theme", "kit/theme"),
            ("run", "run"),
            ("shell", "shell"),
            ("source", "source"),
            ("starter", "starter"),
        ):
            target = desktop / dest
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copytree(base / "pkg" / source, target, dirs_exist_ok=True)
        shutil.copy2(base / "pkg-allowed.toml", desktop / "allowed.toml")
        repo = temp
    else:
        repo = root()
        gate = repo / "target" / "bin" / "desktop" / "check" / "gate"
    try:
        for sub in ("desktop", "desktop/starter"):
            result = subprocess.run([str(gate), "--root", str(repo / sub)])
            if result.returncode != 0:
                raise SystemExit(result.returncode)
        print("desktop code gate clean")
    finally:
        if temp is not None:
            shutil.rmtree(temp, ignore_errors=True)


if __name__ == "__main__":
    main()

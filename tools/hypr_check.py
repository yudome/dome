#!/usr/bin/env python3
import os
import subprocess

import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))


def main():
    root = Path(os.environ["TEST_SRCDIR"]) if os.environ.get("TEST_SRCDIR") else Path(__file__).resolve().parent.parent
    result = subprocess.run(["luajit", "tests/hypr/versions.lua"], cwd=root)
    if result.returncode != 0:
        raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
import subprocess

import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def main():
    result = subprocess.run(["luajit", "tests/hypr/versions.lua"], cwd=root())
    if result.returncode != 0:
        raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()

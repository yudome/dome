#!/usr/bin/env python3
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, root, run, target_bin


def main():
    repo = root()
    bazel(["build", "//desktop/check:gate"])
    run([target_bin("desktop/check", "gate"), "--root", repo / "desktop"], cwd=repo)
    print("lint clean")


if __name__ == "__main__":
    main()

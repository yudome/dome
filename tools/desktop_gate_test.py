#!/usr/bin/env python3
import os
import subprocess
from pathlib import Path


def main():
    desktop = Path(os.environ["TEST_SRCDIR"], os.environ["TEST_WORKSPACE"], "desktop")
    if not (desktop / "shell/src/main.rs").is_file():
        raise SystemExit("the desktop sources are not in the test's data")
    for root in (desktop, desktop / "starter"):
        subprocess.run([desktop / "check/gate", "--root", root], check=True)
    print("desktop code gate clean")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
import os
import shutil
import sys
import tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, die, root, run, release_bin


EXAMPLES = ["surfaces", "live", "edges", "gallery", "panel", "dock", "night"]


def main():
    repo = root()
    drawn = os.environ.get("DESKTOP_DRAWN", "1") != "0"
    targets = ["//desktop/check:gate"]
    if drawn:
        targets += ["//desktop/examples:" + name for name in EXAMPLES]
        targets += ["//desktop/shell:shell", "//desktop/starter:my-shell"]
    bazel(["build", "--config=release", *targets])
    gate = release_bin("desktop/check", "gate")
    if not drawn:
        run([gate, "--root", repo / "desktop"])
        run([gate, "--root", repo / "desktop" / "starter"])
        print("desktop gate clean")
        return
    room = Path(tempfile.mkdtemp(prefix="dome-gate-"))
    try:
        bins = {}
        for name in EXAMPLES:
            bins[name] = release_bin("desktop/examples", name)
        bins["dome-shell"] = release_bin("desktop/shell", "dome-shell")
        bins["my-shell"] = release_bin("desktop/starter", "my-shell")
        for name, path in bins.items():
            if not path.is_file():
                die(f"missing {path}")
            os.symlink(path, room / name)
        env = os.environ.copy()
        env["DOME_GATE_BIN_DIR"] = str(room)
        run([gate, "--root", repo / "desktop", *EXAMPLES, "dome-shell"], env=env)
        run([gate, "--root", repo / "desktop" / "starter", "my-shell"], env=env)
        print("desktop gate clean")
    finally:
        shutil.rmtree(room, ignore_errors=True)


if __name__ == "__main__":
    main()

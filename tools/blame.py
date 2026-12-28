#!/usr/bin/env python3
import sys

from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, root, run, release_bin


def main():
    args = sys.argv[1:]
    metric = args[0] if args else "mem"
    if metric not in ("mem", "cpu") or len(args) > 2:
        raise SystemExit("usage: bazel run blame -- [mem|cpu] [surface]")
    repo = root()
    bazel(["build", "--config=release", "//daemon:yudaemond"])
    daemon = release_bin("daemon", "yudaemond")
    verb = "cpu" if metric == "cpu" else "blame"
    cmd = [daemon, "mem", verb, "--budget", repo / "bench" / "mem.json"]
    if len(args) > 1:
        cmd.append(args[1])
    run(cmd, cwd=repo)


if __name__ == "__main__":
    main()

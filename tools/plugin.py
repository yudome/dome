#!/usr/bin/env python3
import os
from pathlib import Path

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, root, run, target_bin


def main():
    repo = root()
    bazel(["build", "--config=release", "//daemon:yudaemond"])
    daemon = target_bin("daemon", "yudaemond")
    for manifest in sorted((repo / "plugins").glob("*/plugin.toml")):
        plugin_id = manifest.parent.name
        env = os.environ.copy()
        env["DOTFILES_REPO"] = str(repo)
        run([daemon, "plugin", "build", plugin_id], cwd=repo, env=env)
        print(f"built {plugin_id}")


if __name__ == "__main__":
    main()

import os
import shutil
import subprocess
import sys
from pathlib import Path


def root():
    env = os.environ.get("BUILD_WORKSPACE_DIRECTORY")
    if env:
        return Path(env).resolve()
    return Path(__file__).resolve().parent.parent


def buck2():
    return os.environ.get("DOME_BUILDER") == "buck2"


def target_bin(package, name=None):
    base = root() / "target" / "bin" / package
    return base / name if name else base


def run(argv, cwd=None, check=True, env=None):
    result = subprocess.run([str(a) for a in argv], cwd=cwd, env=env)
    if check and result.returncode != 0:
        raise SystemExit(result.returncode)
    return result.returncode


def bazel(args):
    if buck2():
        return run([root() / "dome", *("--release" if a == "--config=release" else a for a in args)])
    return run(["bazel", *args], cwd=root())


def die(message):
    print(message, file=sys.stderr)
    raise SystemExit(2)


def xdg_cache_home():
    return Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")


def xdg_state_home():
    return Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local" / "state")


def xdg_data_home():
    return Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share")


def prefix():
    return Path(os.environ.get("PREFIX") or Path.home() / ".local")


def outside_slice(argv):
    argv = [str(a) for a in argv]
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    if shutil.which("systemd-run") and Path(runtime, "systemd/private").exists():
        return ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--slice=app.slice", "--", *argv]
    return argv

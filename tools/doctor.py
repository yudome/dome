#!/usr/bin/env python3
import os
import shutil
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root, target_bin


def capture(command):
    result = subprocess.run(["sh", "-c", command], capture_output=True, text=True)
    return result.stdout.strip()


def which_or_env(name, env):
    value = os.environ.get(env)
    if value:
        return Path(value).exists()
    return shutil.which(name) is not None


def main():
    repo = root()
    as_json = "--json" in sys.argv[1:]
    missing = 0
    if not as_json:
        def mark(ok, label):
            nonlocal missing
            print(("ok   " if ok else "miss ") + label)
            if not ok:
                missing = 1

        mark(which_or_env("buck2", "DOME_BUCK2"), "buck2")
        mark(which_or_env("nativelink", "DOME_NATIVELINK"), "nativelink")
        zig = os.environ.get("DOME_NIX_ZIG")
        mark(Path(zig, "zig").is_file() if zig else shutil.which("zig") is not None, "zig")
        for tool in ["make", "qemu-system-x86_64", "qemu-img", "mkosi", "pasta", "nft", "unshare"]:
            mark(shutil.which(tool) is not None, tool)
        for path in ["/usr/lib/virtiofsd", "/usr/bin/passt", "/dev/kvm", "/dev/vhost-vsock", "/dev/dri/renderD128"]:
            mark(Path(path).exists(), path)
        mark(target_bin("daemon", "yudaemond").is_file(), "daemon binary")
        if os.environ.get("DOME_NIX") == "1":
            includes = [Path(path) for path in os.environ.get("DOME_NIX_INCLUDES", "").split(":") if path]
            mark(any((path / "ghostty" / "vt.h").is_file() for path in includes), "libghostty-vt (terminal wallpapers)")
            mark(shutil.which("luajit") is not None, "luajit (terminal wallpapers)")
        else:
            mark(Path("/usr/include/ghostty/vt.h").is_file() and Path("/usr/lib/libghostty-vt.so").is_file(), "libghostty-vt (terminal wallpapers)")
            mark(shutil.which("luajit") is not None, "luajit (terminal wallpapers)")
        enabled = subprocess.run(
            ["systemctl", "--user", "is-enabled", "yudaemond"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        ).returncode == 0
        mark(enabled, "yudaemond.service")
        print("")
    daemon = target_bin("daemon", "yudaemond")
    if not daemon.is_file():
        raise SystemExit("build yudaemond first: nix run .#build -- daemon")
    argv = [daemon, "--json", "vm", "doctor"] if as_json else [daemon, "vm", "doctor"]
    result = subprocess.run(argv, cwd=repo)
    if result.returncode != 0:
        raise SystemExit(result.returncode)
    if missing:
        raise SystemExit("doctor found missing pieces")


if __name__ == "__main__":
    main()

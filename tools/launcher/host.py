import os
import re
import shutil
import subprocess
from pathlib import Path

LOADER = Path("/lib64/ld-linux-x86-64.so.2")
FOLDERS = ("/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu")
OWN = ("libc.so.6", "libpam.so.0", "libEGL.so.1", "libvulkan.so.1")


def version(text):
    found = re.search(r"\b(\d+)\.(\d+)\b", text)
    return (int(found[1]), int(found[2])) if found else (0, 0)


def ready():
    built = os.environ.get("DOME_NIX_GLIBC", "")
    if not built or not LOADER.exists() or "libc.so.6" not in supplied():
        return False
    found = subprocess.run([LOADER, "--version"], capture_output=True, text=True)
    return found.returncode == 0 and version(found.stdout) >= version(built)


def supplied():
    return [name for name in OWN if any((Path(folder) / name).exists() for folder in FOLDERS)]


def fit(source, target):
    if not source.is_file():
        return False
    if target.is_file() and not target.is_symlink() and target.stat().st_mtime_ns == source.stat().st_mtime_ns:
        return True
    with source.open("rb") as file:
        if file.read(4) != b"\x7fELF":
            return False
    patchelf = os.environ["DOME_NIX_PATCHELF"]
    shown = subprocess.run([patchelf, "--print-interpreter", "--print-rpath", source], capture_output=True, text=True)
    if shown.returncode or not shown.stdout.startswith("/nix/"):
        return False
    folders = shown.stdout.splitlines()[1:]
    system = supplied()
    kept = [folder for folder in ":".join(folders).split(":") if folder and not any((Path(folder) / name).exists() for name in system)]
    target.parent.mkdir(parents=True, exist_ok=True)
    fresh = target.with_name(f".{target.name}.{os.getpid()}")
    shutil.copyfile(source, fresh)
    fresh.chmod(0o755)
    subprocess.run([patchelf, "--set-interpreter", LOADER, "--set-rpath", ":".join(kept), fresh], check=True)
    os.utime(fresh, ns=(source.stat().st_atime_ns, source.stat().st_mtime_ns))
    os.replace(fresh, target)
    return True

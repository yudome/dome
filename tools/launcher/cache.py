import os
import shutil
import subprocess
import time
from pathlib import Path

from . import report, service, setup
from .settings import CACHE, GB, ROOT, number

DAY = 86400


def _files(folder):
    stack = [folder]
    while stack:
        try:
            with os.scandir(stack.pop()) as entries:
                for entry in entries:
                    if entry.is_dir(follow_symlinks=False):
                        stack.append(entry.path)
                    else:
                        yield entry.stat(follow_symlinks=False)
        except OSError:
            continue


def _size(folder):
    return sum(info.st_blocks * 512 for info in _files(folder))


def stats():
    total = 0
    for name in ("service", "zig", "rustc", "downloads", "toolchains"):
        found = _size(CACHE / name)
        total += found
        print(f"{name:<12} {report.size(found):>9}")
    print(f"{'total':<12} {report.size(total):>9}  budget {number('disk_gb')} GB")
    places, executed, reused, joined = report.reuse()
    asked = executed + reused + joined
    if asked:
        print(f"last builds of {places} workspaces: {asked} actions, {executed} run, {reused} from the cache, {joined} joined to one already running")
        print(f"hit rate {100 * (reused + joined) // asked} %")
    return 0


def _quiet():
    return not service.busy() and not [b for b in report.active() if b["workspace"] != str(ROOT)]


def _oldest_first(folder):
    found = []
    for entry in folder.iterdir() if folder.is_dir() else []:
        try:
            found.append((entry.stat().st_mtime, entry))
        except OSError:
            pass
    return sorted(found, key=lambda pair: pair[0])


def _drop(path):
    if path.is_dir() and not path.is_symlink():
        shutil.rmtree(path, ignore_errors=True)
    else:
        path.unlink()


def _daemon_folders():
    top = Path.home() / ".buck" / "buckd"
    for info in top.rglob("buckd.info") if top.is_dir() else []:
        if ".unidaemons" in info.parts:
            continue
        yield Path("/") / info.parent.parent.relative_to(top), info.parent


def gc():
    freed = 0
    now = time.time()
    if not _quiet():
        print("dome: builds are running; only leftovers are cleaned")
    else:
        zig = CACHE / "zig"
        spare = number("disk_gb") * GB // 8
        kept = _size(zig)
        for part in ("tmp", "o", "h", "z"):
            for age, entry in _oldest_first(zig / part):
                if part != "tmp" and kept <= spare:
                    break
                found = _size(entry) if entry.is_dir() else entry.stat().st_blocks * 512
                _drop(entry)
                kept -= found
                freed += found
        for age, entry in _oldest_first(CACHE / "rustc"):
            if now - age > 14 * DAY:
                freed += _size(entry)
                _drop(entry)
    for folder, pattern in ((CACHE, "keys.*"), (CACHE / "downloads", "tmp*"), (CACHE / "toolchains", "tmp*")):
        for entry in folder.glob(pattern):
            if now - entry.stat().st_mtime > DAY:
                freed += _size(entry)
                _drop(entry)
    for workspace, folder in _daemon_folders():
        if not workspace.exists():
            shutil.rmtree(folder, ignore_errors=True)
            print(f"dome: forgot {workspace}")
    remote = CACHE / "remote"
    if remote.is_dir():
        for entry in remote.iterdir():
            if entry.is_dir() and entry.suffix != ".root":
                marker = entry.with_suffix(".root")
                root = marker.read_text().strip() if marker.is_file() else ""
                if not root or not Path(root).exists():
                    shutil.rmtree(entry, ignore_errors=True)
                    marker.unlink(missing_ok=True)
                    print(f"dome: forgot remote copy {entry.name}")
            elif entry.is_file() and entry.suffix == ".root" and not entry.with_suffix("").is_dir():
                entry.unlink(missing_ok=True)
    history = CACHE / "history"
    if history.exists() and history.stat().st_size > 1000**2:
        setup.replace(history, "\n".join(history.read_text().splitlines()[-500:]) + "\n")
    print(f"dome: freed {report.size(freed)}")
    return 0


def _forget():
    for workspace, _ in list(_daemon_folders()):
        if workspace == CACHE / "anchor" or (workspace / "tools" / "launcher").is_dir():
            subprocess.run(["buck2", "kill"], cwd=workspace, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def verify():
    service.start()
    code = subprocess.run([ROOT / "dome", "build", "--release", "//tools:cache-verify"]).returncode
    if code:
        return code
    code = subprocess.run([ROOT / "target/bin/tools/cache-verify", str(service.HOME / "cas")]).returncode
    if code:
        _forget()
    return code


def clean():
    if service.busy() or report.active():
        setup.die("builds are running; the shared cache was left alone")
    _forget()
    if not service.stop():
        setup.die("the build service did not stop; the shared cache was left alone")
    for name in ("cas", "cas.exec", "cas.tmp", "ac", "ac.exec", "ac.tmp", "work"):
        shutil.rmtree(service.HOME / name, ignore_errors=True)
    for name in ("zig", "rustc"):
        shutil.rmtree(CACHE / name, ignore_errors=True)
    print("dome: the shared cache is empty; downloads and toolchains were kept")
    return 0


def main(args):
    verbs = {"stats": stats, "verify": verify, "gc": gc, "clean": clean}
    quiet = args[1:] == ["--quiet"]
    if not args or args[0] not in verbs or args[1:] and not quiet:
        setup.die("usage: ./dome cache stats|verify|gc|clean")
    return verbs[args[0]]()

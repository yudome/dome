import json
import os
import shutil
import subprocess
from pathlib import Path

from .settings import ROOT
from .setup import die

BROAD = (".buckconfig", "BUCK", "build/", "third-party/", "tools/buckify.py", "tools/launcher/", "dome")
SILENT = ("docs/", ".github/", ".agents/", ".githooks/", ".claude/", "vm/", "systemd/", "lockscreen/")


def _run(argv, check=True):
    done = subprocess.run(argv, cwd=ROOT, capture_output=True, text=True)
    if check and done.returncode:
        die(f"{' '.join(argv[:2])} failed: {done.stderr.strip()[-600:]}")
    return done.stdout if done.returncode == 0 else None


def _jj(since):
    base = since or "fork_point(trunk() | @)"
    each = 'source.path() ++ "\\0" ++ target.path() ++ "\\0"'
    return set(filter(None, _run(["jj", "diff", "--from", base, "--to", "@", "-T", each]).split("\0")))


def _git(since):
    base = since
    for name in ("origin/main", "main"):
        base = base or (_run(["git", "merge-base", "HEAD", name], False) or "").strip()
    found = _run(["git", "diff", "--name-only", "--no-renames", "-z", base or "HEAD"])
    found += _run(["git", "ls-files", "--others", "--exclude-standard", "-z"])
    return set(filter(None, found.split("\0")))


def files(since=None):
    if (ROOT / ".jj").exists() and shutil.which("jj"):
        return _jj(since)
    return _git(since)


def names():
    if (ROOT / ".git").exists():
        found = _run(["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"]).split("\0")
    else:
        found = _run(["jj", "file", "list", "-T", 'path ++ "\\0"']).split("\0")
    return [name for name in found if name]


def fingerprint():
    found = []
    for name in names():
        try:
            info = os.stat(ROOT / name)
            found.append((name, info.st_mtime_ns, info.st_size))
        except OSError:
            found.append((name, 0, 0))
    return found


def _package(name):
    folder = Path(name).parent
    while folder != Path(".") and not (ROOT / folder / "BUCK").is_file():
        folder = folder.parent
    return "" if folder == Path(".") else str(folder)


def targets(since, everything, query=None):
    def find(args):
        if query:
            return query(args)
        return _run(["buck2", "uquery", *args])

    seeds, owned = set(), []
    for name in sorted(files(since)):
        if name.startswith(tuple(b for b in BROAD if b.endswith("/"))) or name in BROAD or name.endswith((".bzl", "Cargo.lock")):
            print(f"dome: {name} can change every target")
            return everything
        if name.startswith(SILENT) or name.endswith(".md") and not name.startswith("agent/"):
            continue
        package = _package(name)
        if name.endswith("/BUCK") or not (ROOT / name).exists():
            if not package:
                print(f"dome: {name} was removed; checking every target")
                return everything
            seeds.add(f"//{package}:")
        else:
            owned.append(name)
    if owned:
        owners = json.loads(find(["--json", "owner('%s')", *owned]))
        for name in owned:
            if owners.get(name):
                seeds.update(owners[name])
            elif not name.endswith((".md", "BUILD.bazel", ".bazel", ".gitignore")):
                print(f"dome: no target owns {name}; checking every target")
                return everything
    if not seeds:
        return []
    scope = "set(" + " ".join(everything) + ")"
    wanted = "set(" + " ".join(f"'{s}'" for s in sorted(seeds)) + ")"
    return sorted(json.loads(find(["--json", f"rdeps({scope}, {wanted})"])))

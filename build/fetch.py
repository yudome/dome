import fcntl
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path


def digest(path):
    sha = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            sha.update(block)
    return sha.hexdigest()


def held(store, name, make):
    ready = store / name
    if ready.exists():
        return ready
    store.mkdir(parents=True, exist_ok=True)
    with open(store / f"{name}.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not ready.exists():
            with tempfile.TemporaryDirectory(dir=store) as tmp:
                fresh = Path(tmp) / "fresh"
                make(fresh)
                os.replace(fresh, ready)
    return ready


def download(store, sha256, urls):
    def make(fresh):
        problems = []
        for url in urls * 3:
            try:
                request = urllib.request.Request(url, headers={"User-Agent": "dome-build"})
                with urllib.request.urlopen(request, timeout=60) as answer, open(fresh, "wb") as file:
                    shutil.copyfileobj(answer, file)
            except OSError as problem:
                problems.append(f"{url}: {problem}")
                continue
            found = digest(fresh)
            if found == sha256:
                return
            problems.append(f"{url}: checksum {found}, expected {sha256}")
        raise SystemExit("\n".join(problems))

    ready = held(store, sha256, make)
    if digest(ready) != sha256:
        ready.unlink()
        ready = held(store, sha256, make)
    return ready


def unpack(archive, prefix, out):
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        with tarfile.open(archive) as tar:
            if hasattr(tarfile, "data_filter"):
                tar.extractall(tmp, filter="data")
            else:
                tar.extractall(tmp)
        os.replace(Path(tmp) / prefix, out)


def checkout(store, repo, rev, folders, out):
    prefetched = store / f"{rev}.src"
    if prefetched.is_dir():
        out.mkdir(parents=True, exist_ok=True)
        for folder in folders:
            source = prefetched / folder
            if not source.exists():
                continue
            target = out / folder
            if source.is_dir():
                shutil.copytree(source, target, symlinks=True, dirs_exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(source, target)
        return

    def make(fresh):
        git = ["git", "-c", "init.defaultBranch=main", "-C", fresh]
        fresh.mkdir()
        subprocess.run([*git, "init", "--quiet", "--bare"], check=True)
        stalled = ["-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=15"]
        for _ in range(4):
            if not subprocess.run([*git, *stalled, "fetch", "--quiet", "--depth=1", repo, rev]).returncode:
                return
        raise SystemExit(f"could not fetch {rev} from {repo}")

    ready = held(store, f"{rev}.git", make)
    out.mkdir(parents=True, exist_ok=True)
    packed = subprocess.Popen(["git", "-C", ready, "archive", "--format=tar", rev, *folders], stdout=subprocess.PIPE)
    subprocess.run(["tar", "-xf", "-", "-C", out], stdin=packed.stdout, check=True)
    if packed.wait():
        raise SystemExit(f"git archive failed for {repo} {rev}")


def main(kind, store, out, *rest):
    store, out = Path(store), Path(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    if kind == "git":
        repo, rev, *folders = rest
        checkout(store, repo, rev, folders, out)
        return
    sha256, prefix, *urls = rest
    ready = download(store, sha256, urls)
    if kind == "download":
        return
    if kind == "file":
        shutil.copyfile(ready, out)
    else:
        unpack(ready, prefix, out)


if __name__ == "__main__":
    main(*sys.argv[1:])

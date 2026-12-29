import hashlib
import os
import shutil
import socket
import stat
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import urlparse

from . import affected, pins, settings, setup
from .settings import CACHE, ROOT


@dataclass
class Place:
    kind: str
    address: str
    key: str | None = field(default=None, repr=False)


def key(kind):
    if kind == "buildbuddy":
        found = os.environ.get("BUILDBUDDY_API_KEY")
        if found:
            return found
        done = subprocess.run(["git", "config", "--get", "buildbuddy.api-key"], cwd=ROOT, capture_output=True, text=True)
        return done.stdout.strip() or None
    if kind == "server":
        return os.environ.get("DOME_REMOTE_KEY") or None
    return None


def choose(flag):
    values = settings.remote()
    kind = (flag or values["use"] or "buildbuddy").strip()
    if kind == "buildbuddy":
        return Place("buildbuddy", "grpc://remote.buildbuddy.io:443", key("buildbuddy"))
    if kind == "ssh":
        host = values["ssh"].strip()
        if not host or host.startswith("-"):
            setup.die("remote ssh needs a host that does not start with -")
        return Place("ssh", host, None)
    if kind == "server":
        address = values["server"].strip()
        if not address:
            setup.die("remote server needs DOME_REMOTE_SERVER or [remote] server")
        if not address.startswith(("grpcs://", "grpc://")) or not address.split("://", 1)[1]:
            setup.die("remote server must start with grpcs:// or grpc://")
        return Place("server", address, key("server"))
    setup.die(f"unknown remote place: {kind!r}")


def config(place, salt=None):
    if salt is None:
        salt = os.environ.get("DOME_REMOTE_SALT", "")
    if "@sha256:" in pins.IMAGE:
        system = pins.IMAGE.split("@sha256:", 1)[1][:16]
    else:
        system = hashlib.sha256(pins.IMAGE.encode()).hexdigest()[:16]
    buster = hashlib.sha256(("dome" + (place.key or "")).encode()).hexdigest()[:16]
    lines = [
        "[dome]",
        "remote = on",
        f"image = {pins.IMAGE}",
        "rust = /opt/dome/rust",
        "zig = /opt/dome/zig",
        "zig_cache = /tmp/dome-zig-cache",
        "downloads = /tmp/dome-downloads",
        f"system = {system}",
    ]
    if salt:
        lines.append(f"salt = {salt}")
    lines += [
        "[buck2]",
        "share_daemon = false",
        f"daemon_buster = {buster}",
        "[buck2_re_client]",
        f"engine_address = {place.address}",
        f"action_cache_address = {place.address}",
        f"cas_address = {place.address}",
        f"tls = {'true' if place.kind == 'buildbuddy' or place.address.startswith('grpcs://') else 'false'}",
    ]
    if place.kind == "buildbuddy":
        lines.append("http_headers = x-buildbuddy-api-key:$DOME_RE_KEY")
    elif place.key:
        lines.append("http_headers = authorization:Bearer $DOME_RE_KEY")
    return "\n".join(lines) + "\n"


def _copy(source, dest):
    info = os.lstat(source)
    try:
        old = os.lstat(dest)
    except OSError:
        old = None
    if old is not None:
        if stat.S_ISLNK(info.st_mode):
            if stat.S_ISLNK(old.st_mode) and os.readlink(source) == os.readlink(dest):
                return
        elif stat.S_ISREG(info.st_mode) and stat.S_ISREG(old.st_mode) and info.st_size == old.st_size and info.st_mtime_ns == old.st_mtime_ns:
            return
    dest.parent.mkdir(parents=True, exist_ok=True)
    fresh = dest.with_name(f".{dest.name}.{os.getpid()}.tmp")
    if os.path.lexists(fresh):
        if fresh.is_dir() and not fresh.is_symlink():
            shutil.rmtree(fresh)
        else:
            fresh.unlink()
    if stat.S_ISLNK(info.st_mode):
        os.symlink(os.readlink(source), fresh)
    else:
        shutil.copy2(source, fresh, follow_symlinks=False)
    os.replace(fresh, dest)


def _prune(target, wanted):
    wanted_dirs = set()
    for name in wanted:
        folder = Path(name).parent
        while folder != Path("."):
            wanted_dirs.add(folder.as_posix())
            folder = folder.parent
    keep = {"buck-out", "target"}
    for folder, folders, files in os.walk(target, topdown=True, followlinks=False):
        current = Path(folder).relative_to(target)
        if current == Path("."):
            folders[:] = [name for name in folders if name not in keep]
        for name in files:
            path = Path(folder) / name
            relative = path.relative_to(target).as_posix()
            if relative != ".buckconfig.local" and relative not in wanted:
                path.unlink()
        for name in list(folders):
            path = Path(folder) / name
            relative = path.relative_to(target).as_posix()
            if path.is_symlink():
                if relative not in wanted:
                    path.unlink()
                folders.remove(name)
                continue
            if relative not in wanted_dirs:
                shutil.rmtree(path)
                folders.remove(name)


def target():
    return CACHE / "remote" / hashlib.sha256(str(ROOT).encode()).hexdigest()[:16]


def sync():
    target_path = target()
    wanted = affected.names()
    target_path.mkdir(parents=True, exist_ok=True)
    setup.replace(target_path.with_suffix(".root"), str(ROOT) + "\n")
    with setup.Lock("remote"):
        for name in wanted:
            source = ROOT / name
            dest = target_path / name
            if not os.path.lexists(source):
                if os.path.lexists(dest):
                    if dest.is_dir() and not dest.is_symlink():
                        shutil.rmtree(dest)
                    else:
                        dest.unlink()
                continue
            _copy(source, dest)
        _prune(target_path, set(wanted))
    return target_path


def _host_port(place):
    parsed = urlparse(place.address if "://" in place.address else "//" + place.address)
    if not parsed.hostname:
        return None
    if parsed.port:
        return parsed.hostname, parsed.port
    if place.kind == "ssh":
        return parsed.hostname, 22
    if place.kind == "buildbuddy" or parsed.scheme == "grpcs":
        return parsed.hostname, 443
    return parsed.hostname, 80


def reachable(place):
    target = _host_port(place)
    if not target:
        return False
    try:
        with socket.create_connection(target, 3):
            return True
    except OSError:
        return False


def run(place, command, capture):
    copy = sync()
    setup.replace(copy / ".buckconfig.local", config(place))
    env = os.environ.copy()
    if place.key:
        env["DOME_RE_KEY"] = place.key
    else:
        env.pop("DOME_RE_KEY", None)
    argv = ["buck2", command[0], "--fake-host", "linux", "--fake-arch", "x8664", *command[1:]]
    done = subprocess.run(argv, cwd=copy, env=env, stdout=subprocess.PIPE if capture else None, text=True)
    return done.returncode, done.stdout or ""

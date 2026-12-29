import fcntl
import hashlib
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from . import pins
from .settings import CACHE, MAC, ROOT

INCLUDES = [
    "EGL", "GLES2", "GLES3", "KHR", "libavcodec", "libavformat", "libavutil", "libswscale", "libswresample", "SDL3", "mpv",
    "freetype2", "systemd", "fontconfig", "libpng16", "xkbcommon", "polkit-1", "glib-2.0", "gio-unix-2.0", "pipewire-0.3",
    "spa-0.2", "webp", "turbojpeg.h", "ghostty", "wayland-client.h", "wayland-egl.h",
]
LIBRARIES = [
    "c.so.6", "m.so.6", "systemd.so", "polkit-gobject-1.so", "gio-2.0.so", "gobject-2.0.so", "glib-2.0.so", "wayland-client.so",
    "wayland-egl.so", "EGL.so", "GLESv2.so", "turbojpeg.so", "webp.so", "avformat.so", "avcodec.so", "avutil.so", "swscale.so",
    "swresample.so", "pipewire-0.3.so", "ghostty-vt.so", "freetype.so", "xkbcommon.so", "mpv.so", "SDL3.so", "fontconfig.so",
    "OpenGL.so", "luajit-5.1.so", "pam.so", "vulkan.so", "gstreamer-1.0.so",
]


def die(message):
    print(f"dome: {message}", file=sys.stderr)
    raise SystemExit(2)


class Lock:
    def __init__(self, name):
        CACHE.mkdir(parents=True, exist_ok=True)
        self.path = CACHE / f"{name}.lock"

    def __enter__(self):
        self.file = open(self.path, "w")
        fcntl.flock(self.file, fcntl.LOCK_EX)

    def __exit__(self, *_):
        self.file.close()


def replace(path, text):
    if path.is_file() and path.read_text() == text:
        return False
    path.parent.mkdir(parents=True, exist_ok=True)
    fresh = path.with_name(f"{path.name}.{os.getpid()}")
    fresh.write_text(text)
    os.replace(fresh, path)
    return True


def _download(url, sha, folder):
    target = folder / url.rsplit("/", 1)[1]
    print(f"dome: downloading {url}", file=sys.stderr)
    subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", target, url], check=True)
    seen = hashlib.sha256()
    with open(target, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            seen.update(block)
    found = seen.hexdigest()
    if found != sha:
        die(f"{url} has checksum {found}, expected {sha}")
    return target


def toolchain(kind):
    installed = Path("/opt/dome", kind)
    if installed.is_dir():
        return installed
    key = (platform.system(), platform.machine())
    parts = pins.TOOLCHAINS.get(key, {}).get(kind)
    if not parts:
        die(f"no {kind} toolchain for {' '.join(key)}")
    name = hashlib.sha256("".join(sha for _, sha in parts).encode()).hexdigest()[:16]
    version = pins.RUST if kind == "rust" else pins.ZIG
    home = CACHE / "toolchains" / f"{kind}-{version}-{name}"
    if home.is_dir():
        return home
    with Lock(f"toolchain-{kind}"):
        if home.is_dir():
            return home
        home.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=home.parent) as tmp:
            tmp = Path(tmp)
            ready = tmp / "ready"
            ready.mkdir()
            for i, (url, sha) in enumerate(parts):
                opened = tmp / f"part{i}"
                opened.mkdir()
                subprocess.run(["tar", "-xf", _download(url, sha, tmp), "-C", opened, "--strip-components=1"], check=True)
                if kind == "rust":
                    for piece in (opened / "components").read_text().split():
                        shutil.copytree(opened / piece, ready, dirs_exist_ok=True, symlinks=True, ignore=shutil.ignore_patterns("manifest.in", "share"))
                else:
                    ready.rmdir()
                    opened.rename(ready)
            ready.rename(home)
    return home


def _stamp(path):
    try:
        info = os.stat(path)
    except OSError:
        return ""
    return f"{os.path.realpath(path)} {info.st_size} {info.st_mtime_ns}\n"


def system_fingerprint():
    if MAC:
        text = subprocess.run(["/usr/bin/clang", "--version"], capture_output=True, text=True).stdout
        text += subprocess.run(["xcrun", "--show-sdk-version"], capture_output=True, text=True).stdout
        return hashlib.sha256(text.encode()).hexdigest()[:16]
    marker = _stamp("/var/lib/pacman/local") + "3"
    saved = CACHE / "system"
    try:
        old_marker, old = saved.read_text().rsplit("\n", 1)
        if old_marker == marker:
            return old
    except (OSError, ValueError):
        pass
    parts = [_stamp(f"/usr/bin/{tool}") for tool in ("gcc", "g++", "ld.lld", "ar", "as", "wayland-scanner")]
    parts += [_stamp(f"/usr/lib/lib{name}") for name in LIBRARIES]
    for top in [f"/usr/include/{name}" for name in INCLUDES] + ["/usr/share/wayland-protocols"]:
        parts.append(_stamp(top))
        for folder, folders, files in os.walk(top):
            folders.sort()
            parts += [_stamp(f"{folder}/{f}") for f in sorted(files)]
    found = hashlib.sha256("".join(parts).encode()).hexdigest()[:16]
    replace(saved, f"{marker}\n{found}")
    return found


def unshare():
    try:
        return subprocess.run(
            ["unshare", "--user", "--map-root-user", "--mount", "true"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        ).returncode == 0
    except OSError:
        return False


PRELUDE_PATCH = ROOT / "build" / "prelude.patch"


def _prelude_key():
    text = "\n".join((pins.BUCK2_VERSION, _stamp(shutil.which("buck2") or ""), PRELUDE_PATCH.read_text()))
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def _expand_prelude(target, key):
    work = target.parent / f".{key}.{os.getpid()}"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    (work / ".buckconfig").write_text("[cells]\nroot = .\nprelude = prelude\n[external_cells]\nprelude = bundled\n")
    try:
        done = subprocess.run(["buck2", "expand-external-cell", "prelude"], cwd=work, capture_output=True, text=True)
        if done.returncode:
            die(f"could not expand the bundled prelude: {(done.stdout + done.stderr).strip()}")
        expanded = work / "prelude"
        patched = subprocess.run(["patch", "-p1", "-N", "-F0", "-i", str(PRELUDE_PATCH)], cwd=expanded, capture_output=True, text=True)
        if patched.returncode:
            die(f"the prelude patch does not apply to buck2 {pins.BUCK2}: {(patched.stdout + patched.stderr).strip()}")
        (expanded / ".dome-prelude").write_text(key + "\n")
        shutil.rmtree(target, ignore_errors=True)
        expanded.rename(target)
    finally:
        subprocess.run(["buck2", "kill"], cwd=work, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        shutil.rmtree(work, ignore_errors=True)


def _ready(path, key):
    try:
        return (path / ".dome-prelude").read_text().strip() == key
    except OSError:
        return False


def prelude():
    key = _prelude_key()
    dest = ROOT / "prelude"
    if _ready(dest, key):
        return
    target = CACHE / "prelude" / key
    with Lock("prelude"):
        if _ready(dest, key):
            return
        if not _ready(target, key):
            _expand_prelude(target, key)
        scratch = ROOT / f".prelude.{os.getpid()}"
        shutil.rmtree(scratch, ignore_errors=True)
        command = ["cp", "-c", "-R", str(target), str(scratch)] if MAC else ["cp", "-a", "--reflink=auto", str(target), str(scratch)]
        done = subprocess.run(command, capture_output=True, text=True)
        if done.returncode:
            shutil.rmtree(scratch, ignore_errors=True)
            die(f"could not copy the prelude: {(done.stdout + done.stderr).strip()}")
        shutil.rmtree(dest, ignore_errors=True)
        scratch.rename(dest)


def configure(service):
    prelude()
    lines = [
        "[dome]",
        f"rust = {toolchain('rust')}",
        f"zig = {toolchain('zig')}",
        f"downloads = {CACHE / 'downloads'}",
        *([f"rust_state = {CACHE / 'rustc'}"] if MAC or unshare() else []),
        f"zig_cache = {CACHE / 'zig'}",
        f"system = {system_fingerprint()}",
    ]
    if service:
        lines.append(f"service = {'cache' if MAC else 'on'}")
    idle = os.environ.get("DOME_DAEMON_IDLE_TIMEOUT")
    if idle or (service and MAC):
        lines += ["", "[buck2]"]
        if idle:
            lines.append(f"daemon_idle_timeout_s = {idle}")
        if service and MAC:
            lines.append("default_allow_cache_upload = true")
    if service:
        lines += [
            "",
            "[buck2_re_client]",
            f"engine_address = {service}",
            f"action_cache_address = {service}",
            f"cas_address = {service}",
            "tls = true",
            f"tls_ca_certs = {CACHE / 'keys' / 'ca.crt'}",
            f"tls_client_cert = {CACHE / 'keys' / 'client.pem'}",
            "instance_name = main",
        ]
    (CACHE / "zig").mkdir(parents=True, exist_ok=True)
    replace(ROOT / ".buckconfig.local", "\n".join(lines) + "\n")

import fcntl
import hashlib
import os
import shutil
import subprocess
import sys
from pathlib import Path

from .settings import CACHE, MAC, ROOT


def die(message):
    print(f"dome: {message}", file=sys.stderr)
    raise SystemExit(2)


def buck2_bin():
    return os.environ.get("DOME_BUCK2") or "buck2"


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


def system_fingerprint():
    if MAC:
        text = subprocess.run(["/usr/bin/clang", "--version"], capture_output=True, text=True).stdout
        text += subprocess.run(["xcrun", "--show-sdk-version"], capture_output=True, text=True).stdout
        return hashlib.sha256(text.encode()).hexdigest()[:16]
    value = os.environ.get("DOME_NIX_SYSTEM")
    if not value:
        die("not running through nix run or nix develop")
    return value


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
    text = "\n".join((
        os.environ.get("DOME_NIX_PRELUDE", ""),
        os.environ.get("DOME_BUCK2") or shutil.which("buck2") or "",
        PRELUDE_PATCH.read_text(),
    ))
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def _expand_prelude(target, key):
    work = target.parent / f".{key}.{os.getpid()}"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    nix_prelude = os.environ.get("DOME_NIX_PRELUDE")
    try:
        expanded = work / "prelude"
        if nix_prelude:
            shutil.copytree(nix_prelude, expanded, symlinks=True)
            for folder, _, files in os.walk(expanded):
                os.chmod(folder, 0o755)
                for name in files:
                    path = Path(folder) / name
                    if not path.is_symlink():
                        os.chmod(path, 0o644)
        else:
            (work / ".buckconfig").write_text("[cells]\nroot = .\nprelude = prelude\n[external_cells]\nprelude = bundled\n")
            done = subprocess.run(["buck2", "expand-external-cell", "prelude"], cwd=work, capture_output=True, text=True)
            if done.returncode:
                die(f"could not expand the bundled prelude: {(done.stdout + done.stderr).strip()}")
        patched = subprocess.run(["patch", "-p1", "-N", "-F0", "-i", str(PRELUDE_PATCH)], cwd=expanded, capture_output=True, text=True)
        if patched.returncode:
            die(f"the prelude patch does not apply to buck2 {nix_prelude or os.environ.get('DOME_BUCK2') or 'buck2'}: {(patched.stdout + patched.stderr).strip()}")
        (expanded / ".dome-prelude").write_text(key + "\n")
        shutil.rmtree(target, ignore_errors=True)
        expanded.rename(target)
    finally:
        if not nix_prelude:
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
        if MAC:
            command = ["/bin/cp", "-c", "-R", str(target), str(scratch)]
        else:
            command = [shutil.which("cp") or "cp", "-a", "--reflink=auto", str(target), str(scratch)]
        done = subprocess.run(command, capture_output=True, text=True)
        if done.returncode:
            shutil.rmtree(scratch, ignore_errors=True)
            die(f"could not copy the prelude: {(done.stdout + done.stderr).strip()}")
        shutil.rmtree(dest, ignore_errors=True)
        scratch.rename(dest)


def nix_config():
    env = os.environ
    lines = [
        "[dome]",
        "nix = 1",
        f"rust = {env['DOME_NIX_RUST']}",
        f"zig = {env['DOME_NIX_ZIG']}",
        f"downloads = {env.get('DOME_NIX_DOWNLOADS') or (CACHE / 'downloads')}",
        *(
            [f"rust_state = {CACHE / 'rustc'}"]
            if not env.get("DOME_NO_RUST_STATE") and (MAC or unshare())
            else []
        ),
        f"zig_cache = {CACHE / 'zig'}",
        f"system = {system_fingerprint()}",
        f"cc = {env['DOME_NIX_CC']}",
        f"cxx = {env['DOME_NIX_CXX']}",
        f"ar = {env['DOME_NIX_AR']}",
        f"as = {env['DOME_NIX_AS']}",
        f"ld = {env['DOME_NIX_LD']}",
        f"nm = {env['DOME_NIX_NM']}",
        f"objcopy = {env['DOME_NIX_OBJCOPY']}",
        f"objdump = {env['DOME_NIX_OBJDUMP']}",
        f"ranlib = {env['DOME_NIX_RANLIB']}",
        f"readelf = {env['DOME_NIX_READELF']}",
        f"strip = {env['DOME_NIX_STRIP']}",
        f"env = {env['DOME_NIX_ENV']}",
        f"wayland_scanner = {env['DOME_NIX_WAYLAND_SCANNER']}",
        f"wayland_protocols = {env['DOME_NIX_WAYLAND_PROTOCOLS']}",
        f"include_paths = {env.get('DOME_NIX_INCLUDES', '')}",
        f"lib_paths = {env.get('DOME_NIX_LIBDIRS', '')}",
        f"sh = {env['DOME_NIX_SH']}",
        f"python = {env['DOME_NIX_PYTHON']}",
        f"tar = {env['DOME_NIX_TAR']}",
        f"zig_target = {env.get('DOME_NIX_ZIG_TARGET', '')}",
        f"zig_build_target = {env.get('DOME_NIX_ZIG_BUILD_TARGET', '')}",
        f"ld_library_path = {env.get('LD_LIBRARY_PATH', '')}",
        f"vk_driver_files = {env.get('DOME_NIX_VK_DRIVER_FILES', '')}",
    ]
    return lines


def gc_root():
    target = os.environ.get("DOME_NIX_GC_ROOT")
    if not target:
        return
    root = CACHE / "gcroots" / "environment"
    root.parent.mkdir(parents=True, exist_ok=True)
    if root.is_symlink() and os.readlink(root) == target:
        return
    nix_store = shutil.which("nix-store")
    if not nix_store:
        return
    if root.is_symlink() or root.is_file():
        root.unlink()
    elif root.exists():
        shutil.rmtree(root)
    subprocess.run(
        [nix_store, "--add-root", str(root), "--realise", target],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
    )


def configure(service):
    if os.environ.get("DOME_NIX") != "1":
        die("run through nix run or nix develop")
    prelude()
    gc_root()
    lines = nix_config()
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

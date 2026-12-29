import os
import shlex
import shutil
import subprocess

from . import pins, remote, setup
from .settings import ROOT


def _folder(copy):
    return f"~/.cache/dome/remote/{copy.name}"


def _probe(place):
    script = 'echo OS:$(uname -s); for t in rsync buck2 podman docker; do command -v "$t" >/dev/null 2>&1 && echo HAVE:$t; done; mkdir -p "$HOME/.cache/dome/remote"'
    done = subprocess.run(["ssh", place.address, script], capture_output=True, text=True)
    if done.returncode:
        setup.die(f"ssh {place.address} failed: {done.stderr.strip()[-600:]}")
    system, tools = None, set()
    for line in done.stdout.splitlines():
        line = line.strip()
        if line.startswith("OS:"):
            system = line[3:]
        elif line.startswith("HAVE:"):
            tools.add(line[5:])
    return system, tools


def is_mac(place):
    return _probe(place)[0] == "Darwin"


def _wants_app(names):
    return any("dome-app" in name or "app:bundle" in name for name in names)


def _check(place, names):
    if place.address.startswith("-"):
        setup.die("ssh host must not start with -")
    if not shutil.which("rsync"):
        setup.die("rsync is not installed here")
    system, tools = _probe(place)
    if not system:
        setup.die(f"could not read the system on {place.address}")
    if "rsync" not in tools:
        setup.die(f"rsync is not installed on {place.address}")
    want = "Darwin" if _wants_app(names) else "Linux"
    if system != want:
        kind = "Mac" if want == "Darwin" else "Linux"
        setup.die(f"dome-app needs a Mac remote" if want == "Darwin" else f"Linux programs need Linux; {place.address} is {system}")
    if "buck2" not in tools and "podman" not in tools and "docker" not in tools:
        setup.die(f"{place.address} has no buck2, podman or docker")
    return tools


def _command(runtime, copy, verb, args, names):
    folder = _folder(copy)
    home = f'"$HOME/.cache/dome/remote/{copy.name}"'
    cache = '"$HOME/.cache/dome/buck2"'
    split = args.index("--") if "--" in args else len(args)
    before, after = args[:split], args[split:]
    parts = ["./dome", verb, *before, *names, *after]
    if runtime:
        parts.insert(2, "--standalone")
        call = shlex.join(parts)
        return (
            f"cd {home} && rm -rf buck-out/bin && mkdir -p {cache} && "
            f"{runtime} run --rm -v {home}:{home} -v {cache}:/root/.cache/dome/buck2 -w {home} {pins.IMAGE} {call}"
        )
    return f"cd {home} && rm -rf buck-out/bin && {shlex.join(parts)}"


def _swap():
    link = ROOT / "target" / "bin"
    goal = "../buck-out/bin"
    if link.is_symlink() and os.readlink(link) == goal:
        return
    link.parent.mkdir(parents=True, exist_ok=True)
    fresh = link.with_name(f".{link.name}.{os.getpid()}")
    fresh.symlink_to(goal)
    os.replace(fresh, link)


def build(place, verb, args, names):
    tools = _check(place, names)
    copy = remote.sync()
    folder = _folder(copy)
    if "buck2" in tools:
        runtime = None
    elif "podman" in tools:
        runtime = "podman"
    else:
        runtime = "docker"
    upload = [
        "rsync", "-a", "--delete",
        "--exclude=/buck-out", "--exclude=/target", "--exclude=/.buckconfig.local",
        f"{copy}/", f"{place.address}:{folder}/",
    ]
    done = subprocess.run(upload)
    if done.returncode:
        return done.returncode
    command = _command(runtime, copy, verb, args, names)
    done = subprocess.run(["ssh", place.address, command])
    if done.returncode:
        return done.returncode
    (ROOT / "buck-out" / "bin").mkdir(parents=True, exist_ok=True)
    pull = ["rsync", "-aL", f"{place.address}:{folder}/target/bin/", f"{ROOT / 'buck-out' / 'bin'}/"]
    done = subprocess.run(pull)
    if done.returncode:
        return done.returncode
    _swap()
    return 0

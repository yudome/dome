import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
    from launcher.main import main as _main

    raise SystemExit(_main(sys.argv[1:]))

from . import affected, cache, host, release, report, service, setup
from .settings import CACHE, MAC, ROOT, memory_total, number

BUILDS = CACHE / "builds"
HISTORY = CACHE / "history"
FIRST_PARTY = ["//daemon/agent/...", "//apps/...", "//assets/...", "//daemon/...", "//desktop/...", "//tools/..."]
LUPA = ["//daemon/agent/crates/agentd:agentd", "//daemon/agent/crates/lupa:lupa-bin", "//daemon/agent/crates/voice:dome-speech", "//daemon/agent/crates/remote:dome-remote"]
NAMES = {"shell": ["//:dome"], "lupa": LUPA}
SCRIPTS = {name: name.replace("-", "_") for name in ("bench", "blame", "dead-code", "doctor", "icons", "link", "lint", "plugin", "vm")}
SCRIPTS["desktop-gate"] = "desktop_check"
FILES = {"desktop/shell:shell": "dome-shell", "daemon/agent/crates/lupa:lupa-bin": "lupa"}
LOST = "without shared results, without joining identical work, and without the common memory budget"
USAGE = """usage: nix run . -- COMMAND

  build [NAME...]    daemon, shell and lupa when no name is given
  test [NAME...]     every test when no name is given
      --release  --changed  --affected  --since REV  --jobs N  --low-memory
      --priority low|high  --standalone
  install [PIECE]    run NAME [ARGS]    sim dome    lint    bench    doctor
  release [--minor|--major|--version X.Y.Z] [--name TEXT] [--notes TEXT] [--draft]
  notes VERSION [--auto]
  watch [NAME...]    profile [NAME...]
  status    workers    resources
  cache stats|verify|gc|clean
  clean [--workspace]
  daemon status|stop|restart
  buck2 ARGS         anything else also goes to buck2 as it is"""


def targets(names):
    found = []
    for name in names:
        if name in NAMES:
            found += NAMES[name]
        elif name.startswith("-") or ":" in name or "/" in name or name.endswith("..."):
            found.append(name)
        else:
            found.append(f"//:{name}")
    return found


class Options:
    def __init__(self, args):
        self.names, self.flags, self.settings, self.after = [], [], [], []
        self.standalone = self.changed = self.release = False
        self.jobs = self.since = None
        args = list(args)
        while args:
            arg = args.pop(0)
            name, equals, value = arg.partition("=")

            def take():
                if equals:
                    return value
                if not args:
                    setup.die(f"{name} needs a value")
                return args.pop(0)

            if arg == "--":
                self.after = args
                break
            if arg == "--release":
                self.release = True
            elif arg in ("--changed", "--affected"):
                self.changed = True
            elif name == "--since":
                self.changed, self.since = True, take()
            elif arg == "--standalone":
                self.standalone = True
            elif arg == "--low-memory":
                self.jobs = 1
            elif name in ("--jobs", "-j"):
                value = take()
                if not value.isdigit() or int(value) < 1:
                    setup.die(f"--jobs must be a whole number above zero, not {value!r}")
                self.jobs = int(value)
            elif name == "--priority":
                value = take()
                if value not in ("low", "normal", "high"):
                    setup.die(f"--priority must be low, normal or high, not {value!r}")
                if value != "normal":
                    self.settings += ["-c", f"dome.priority={value}"]
            elif arg.startswith("-"):
                self.flags.append(arg)
                if arg in ("-c", "--config", "--target-platforms", "-v", "--verbose", "--console", "--event-log", "--build-report", "--exclude-targets"):
                    self.flags.append(take())
            else:
                self.names.append(arg)

    def buck(self):
        found = [*self.settings, *self.flags]
        if self.release:
            found += ["--target-platforms", "//build/platforms:release"]
        if self.changed:
            found.append("--skip-incompatible-targets")
        if self.jobs:
            found += ["--local-only", "-c", "dome.local=on", "-j", str(self.jobs)]
        return found


def prepare(standalone=False):
    if (ROOT / "target" / "execroot").exists() or (ROOT / "cache").is_symlink():
        setup.die("this checkout still holds Bazel's output, which buck2 cannot watch; run: chmod -R u+w target; rm -rf target cache")
    problem = None if standalone else service.start()
    if problem:
        print(f"dome: {problem}; building alone, {LOST}", file=sys.stderr)
    shared = not standalone and not problem
    setup.configure(service.address() if shared else None)
    return shared


def in_slice(argv):
    if not service.systemd():
        return argv
    if any(service.GROUP.glob("dome-build-daemon*.scope")):
        return argv
    service.limit_slice()
    scope = ["systemd-run", "--user", "--scope", "--quiet", "--collect", f"--slice={service.SLICE}", f"--unit=dome-build-daemon-{os.getpid()}"]
    return [*scope, "--property=OOMPolicy=continue", "--", *argv]


def anchor():
    place = CACHE / "anchor"
    info = Path.home() / ".buck" / "buckd" / place.relative_to("/") / "v2" / "buckd.info"
    try:
        os.kill(json.loads(info.read_text())["pid"], 0)
        return
    except (OSError, ValueError, KeyError):
        pass
    with setup.Lock("anchor"):
        for name in (".buckconfig", ".buckconfig.local"):
            setup.replace(place / name, (ROOT / name).read_text())
        subprocess.run(in_slice([setup.buck2_bin(), "server"]), cwd=place, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def buck2(args, capture=False, shared=True):
    if shared and not MAC:
        anchor()
    BUILDS.mkdir(parents=True, exist_ok=True)
    record = BUILDS / str(os.getpid())
    setup.replace(record, json.dumps({"workspace": str(ROOT), "command": args, "started": time.time()}))
    child = subprocess.Popen(in_slice([setup.buck2_bin(), *args]), cwd=ROOT, stdout=subprocess.PIPE if capture else None, text=True)
    before = signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, lambda *_: child.terminate())
    try:
        while True:
            try:
                out, _ = child.communicate(timeout=60)
                break
            except subprocess.TimeoutExpired:
                if shared:
                    (service.HOME / "used").touch()
    finally:
        signal.signal(signal.SIGINT, before)
        signal.signal(signal.SIGTERM, signal.SIG_DFL)
        record.unlink()
    if shared:
        (service.HOME / "used").touch()
    return child.returncode, out


def threads():
    return max(1, min(number("cpus"), memory_total() * number("memory_percent") // 100 // (1500 * 1000**2)))


def edited():
    if not (ROOT / "buck-out" / "bin").exists() or not (ROOT / ".git").exists():
        return False
    return subprocess.run(["git", "diff", "--quiet", "HEAD"], cwd=ROOT).returncode == 1


def attempt(options, command, capture=False, tail=()):
    shared = prepare(options.standalone)
    changed = ROOT / "buck-out" / "changed"
    private = ["--setting", "action_cache.default_allow_upload=false"] if MAC and edited() else []

    def call(alone):
        extra = ["-j", str(threads())] if alone and not options.jobs else []
        return buck2([command[0], *options.buck(), *private, *extra, *command[1:], *tail], capture, not alone)

    for _ in range(3):
        if changed.exists():
            changed.unlink()
        code, out = call(not shared)
        if not changed.exists():
            break
        print("dome: a source file changed during the build; building again", file=sys.stderr)
    if code and shared and not service.alive():
        print(f"dome: the build service stopped; building alone, {LOST}", file=sys.stderr)
        setup.configure(None)
        code, out = call(True)
    elif code == 2 and shared:
        print("dome: a build tool failed, not the code; trying once more from a fresh state", file=sys.stderr)
        subprocess.run([setup.buck2_bin(), "kill"], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        code, out = call(False)
    if command[0] in ("build", "test"):
        with open(HISTORY, "a") as history:
            history.write(json.dumps({"workspace": str(ROOT), "command": command[0], "ended": time.time(), "code": code}) + "\n")
    return code, out


def swap(link, goal):
    if link.is_symlink() and os.readlink(link) == goal:
        return
    link.parent.mkdir(parents=True, exist_ok=True)
    fresh = link.with_name(f".{link.name}.{os.getpid()}")
    fresh.symlink_to(goal)
    os.replace(fresh, link)


def publish(text):
    swap(ROOT / "target" / "bin", "../buck-out/bin")
    ready = host.ready()
    programs = {}
    for paths in json.loads(text or "{}").values():
        for path in filter(None, paths.split("\n")):
            match = re.search(r"/root/[0-9a-f]+/(?:(.+)/)?__([^/]+)__/", path)
            if not match:
                continue
            source = ROOT / path
            package, target = match.group(1) or "", match.group(2)
            name = target if source.name == target.replace("-", "_") else source.name
            link = ROOT / "buck-out" / "bin" / package / FILES.get(f"{package}:{target}", name)
            fitted = ROOT / "buck-out" / "fit" / path
            programs[path] = fitted if ready and host.fit(source, fitted) else source
            swap(link, os.path.relpath(programs[path], link.parent))
    return programs


def selected(options, default):
    if not options.changed:
        return targets(options.names) or default
    prepare(options.standalone)
    found = affected.targets(options.since, default if default != ["//:daemon", "//:dome", *LUPA] else FIRST_PARTY)
    if not found:
        print("dome: nothing affected")
    return found


def build(args):
    options = Options(args)
    chosen = selected(options, ["//:daemon", "//:dome", *LUPA])
    if not chosen:
        return 0
    code, out = attempt(options, ["build", "--show-json-output"], True, chosen)
    if code == 0:
        publish(out)
    return code


def test(args):
    options = Options(args)
    chosen = selected(options, FIRST_PARTY)
    if not chosen:
        return 0
    return attempt(options, ["test"], tail=[*chosen, *(["--", *options.after] if options.after else [])])[0]


def script(name, args):
    env = {**os.environ, "DOME_WORKSPACE": str(ROOT), "BUILD_WORKSPACE_DIRECTORY": str(ROOT)}
    env.setdefault("DOME_LAUNCHER", str(Path(__file__).resolve()))
    return subprocess.run([sys.executable, ROOT / "tools" / f"{name}.py", *args], env=env).returncode


def run(args):
    if not args:
        setup.die("run what?")
    name, rest = args[0], args[1:]
    if name in SCRIPTS:
        return script(SCRIPTS[name], rest[1:] if rest[:1] == ["--"] else rest)
    options = Options(args)
    code, out = attempt(options, ["build", "--show-json-output"], True, targets(options.names[:1]))
    if code:
        return code
    programs = publish(out)
    (path,) = json.loads(out).values()
    program = programs.get(path, ROOT / path)
    os.execv(program, [str(program), *options.names[1:], *options.after])


def install(args):
    return script("install", ["dome" if a == "shell" else a for a in args])


def sim(args):
    if args[:1] != ["dome"]:
        setup.die("usage: nix run .#sim -- dome [ARGS]")
    rest = args[1:]
    return script("sim", rest[1:] if rest[:1] == ["--"] else rest)


def watch(args):
    seen = None
    try:
        while True:
            now = affected.fingerprint()
            if now != seen:
                seen = now
                started = time.monotonic()
                code = build(args)
                print(f"dome: {'built' if code == 0 else 'failed'} in {time.monotonic() - started:.1f} s, waiting for changes", flush=True)
            time.sleep(1)
    except KeyboardInterrupt:
        return 0


def clean(args):
    if args not in ([], ["--workspace"]):
        setup.die("usage: nix run .#clean -- [--workspace]; the shared cache is nix run .#cache -- clean")
    return subprocess.run([setup.buck2_bin(), "clean"], cwd=ROOT).returncode


def daemon(args):
    verb = args[0] if args else ""
    if verb == "status":
        return report.daemon()
    if verb not in ("stop", "restart"):
        setup.die("usage: nix run .#daemon -- status|stop|restart")
    code = subprocess.run([setup.buck2_bin(), "kill"], cwd=ROOT).returncode
    if code or verb == "stop":
        return code
    prepare()
    return buck2(["server"])[0]


COMMANDS = {
    "build": build,
    "test": test,
    "run": run,
    "install": install,
    "sim": sim,
    "release": release.main,
    "notes": release.notes,
    "watch": watch,
    "clean": clean,
    "daemon": daemon,
    "cache": cache.main,
    "status": report.status,
    "workers": report.workers,
    "resources": report.resources,
    **{name: lambda args, name=name: script(SCRIPTS[name], args[1:] if args[:1] == ["--"] else args) for name in ("lint", "bench", "doctor")},
}


def profile(args):
    code = build(args)
    return code or report.profile()


def main(args):
    if not args or args[0] in ("help", "-h", "--help"):
        print(USAGE)
        return 0
    name, rest = args[0], args[1:]
    if name not in ("status", "workers", "resources", "release", "notes") and not shutil.which(setup.buck2_bin()):
        setup.die("buck2 is not on PATH; run through nix run .#build or nix develop")
    if name == "profile":
        return profile(rest)
    if name in COMMANDS:
        return COMMANDS[name](rest)
    raw = rest if name == "buck2" else args
    options = [a for a in raw if a != "--standalone"]
    prepare("--standalone" in raw)
    return buck2(options)[0]

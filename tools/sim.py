#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, buck2, outside_slice, root, target_bin

ROOM = "target/sim/run"
LOG = "target/sim/daemon.log"
PLUGINS = "target/sim/plugins"


def jail_command(repo):
    room = repo / ROOM
    plugins = repo / PLUGINS
    home = Path.home()
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    daemon = repo / "target/bin/daemon/yudaemond-sim"
    return [
        "bwrap", "--die-with-parent", "--unshare-pid", "--unshare-ipc",
        "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc",
        "--tmpfs", "/tmp", "--tmpfs", "/var/tmp", "--tmpfs", "/run",
        "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
        "--overlay-src", str(home), "--tmp-overlay", str(home),
        "--bind", str(room), str(runtime),
        "--bind", str(plugins), str(home / ".local/state/yudae/build"),
        "--unsetenv", "HYPRLAND_INSTANCE_SIGNATURE",
        "--unsetenv", "WAYLAND_DISPLAY",
        "--unsetenv", "DISPLAY",
        "--unsetenv", "DBUS_SESSION_BUS_ADDRESS",
        "--setenv", "XDG_RUNTIME_DIR", str(runtime),
        "--setenv", "DOTFILES_REPO", str(repo),
        "--setenv", "DOME_SIM", "1",
        "dbus-run-session", "--", str(daemon), "run",
    ]


def prepare_jail(repo):
    room = repo / ROOM
    plugins = repo / PLUGINS
    room.mkdir(parents=True, exist_ok=True)
    plugins.mkdir(parents=True, exist_ok=True)
    os.chmod(room, 0o700)
    for sock in room.glob("yudaemond*.sock"):
        sock.unlink()


class Sim:
    def __init__(self, repo):
        self.repo = repo
        self.log_path = repo / LOG
        self.log_path.parent.mkdir(parents=True, exist_ok=True)
        self.shown = 0

    def tail(self):
        text = self.log_path.read_text(errors="replace") if self.log_path.exists() else ""
        if len(text) > self.shown:
            sys.stdout.write(text[self.shown:])
            sys.stdout.flush()
            self.shown = len(text)
        return text

    def wait_listening(self, proc, timeout=180):
        deadline = time.time() + timeout
        while time.time() < deadline:
            text = self.tail()
            if "listening on" in text:
                return
            if proc.poll() is not None:
                self.tail()
                raise SystemExit("the daemon stopped")
            time.sleep(0.05)
        raise SystemExit("the daemon did not start")


def find_pictures(value, small, whole, key=None):
    if isinstance(value, dict):
        for k, v in value.items():
            find_pictures(v, small, whole, k)
    elif isinstance(value, list):
        for v in value:
            find_pictures(v, small, whole, key)
    elif isinstance(value, str) and value.startswith("/") and Path(value).suffix.lower() in (".png", ".jpg", ".jpeg", ".svg", ".webp"):
        (whole if key in ("first", "rest") else small).append(value)


def pictures(host, remote_dir, copies, repo):
    state = None
    for _ in range(10):
        cmd = (
            f"cd {remote_dir} && XDG_RUNTIME_DIR=$PWD/{ROOM} timeout 30 "
            f"target/bin/daemon/yudaemond-sim --json state"
        )
        result = subprocess.run(["ssh", host, cmd], capture_output=True, text=True)
        if result.returncode == 0:
            try:
                state = json.loads(result.stdout)
            except Exception:
                state = None
            if state and state.get("github", {}).get("avatar", "") == "" and state.get("github", {}).get("status", "") == "":
                time.sleep(0.3)
                continue
            if state:
                break
        time.sleep(0.3)
    if not state:
        return
    small, whole = [], []
    find_pictures(state, small, whole)
    copies.mkdir(parents=True, exist_ok=True)
    for limit, paths in (("1m", small), ("100m", whole)):
        unique = sorted(dict.fromkeys(paths))
        if not unique:
            continue
        listing = repo / "target/sim/pictures"
        listing.write_text("\n".join(unique) + "\n")
        subprocess.run(
            ["rsync", "-rtL", f"--max-size={limit}", "--files-from", str(listing), f"{host}:/", str(copies) + "/"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )


def run_shell(shell, args, env, sim, daemon):
    window = subprocess.Popen(outside_slice([shell, *(args or ["sim"])]), env=env)
    try:
        while window.poll() is None:
            sim.tail()
            if daemon is not None and daemon.poll() is not None:
                sim.tail()
                raise SystemExit("the daemon stopped")
            time.sleep(0.1)
        code = window.wait()
        sim.tail()
        if code != 0:
            raise SystemExit("the shell failed")
    finally:
        if window.poll() is None:
            window.kill()
            window.wait()


def remote_home(host):
    result = subprocess.run(["ssh", host, "pwd"], capture_output=True, text=True, check=True)
    return result.stdout.strip()


def simulate(repo, args):
    sim = Sim(repo)
    sim.log_path.write_text("")
    if sys.platform.startswith("linux"):
        bazel(["build", "//daemon:yudaemond-sim", "//lib/yudae:yudae-clock.so", "//desktop/shell:shell"])
        prepare_jail(repo)
        log = open(sim.log_path, "w")
        daemon = subprocess.Popen(outside_slice(jail_command(repo)), stdout=log, stderr=log, stdin=subprocess.DEVNULL)
        try:
            sim.wait_listening(daemon)
            env = os.environ.copy()
            env["SHELL_SOURCE"] = str(repo / ROOM / "yudaemond.sock")
            run_shell(repo / "target/bin/desktop/shell/dome-shell", args, env, sim, daemon)
        finally:
            if daemon.poll() is None:
                daemon.terminate()
                try:
                    daemon.wait(2)
                except subprocess.TimeoutExpired:
                    daemon.kill()
                    daemon.wait()
            log.close()
        return

    host = os.environ.get("DOME_SIM_HOST")
    if not host:
        print("made-up data: the daemon needs Linux, name one with: DOME_SIM_HOST=USER@HOST bazel sim dome")
        bazel(["build", "//desktop/shell:shell"])
        run_shell(repo / "target/bin/desktop/shell/dome-shell", args, os.environ.copy(), sim, None)
        return

    bazel(["build", "//desktop/shell:shell"])
    subprocess.run(["ssh", host, "mkdir -p .cache/dome-sim"], check=True)
    subprocess.run([
        "rsync", "-az",
        "--exclude", "/.git", "--exclude", "/buck-out", "--exclude", "/target", "--exclude", "/.buckconfig.local",
        "--exclude", "/cache", "--exclude", "/.claude",
        "--exclude", "/agent/target",
        str(repo) + "/", f"{host}:.cache/dome-sim/",
    ], check=True)
    home = remote_home(host)
    remote_dir = f"{home}/.cache/dome-sim"
    prep = (
        f"cd {remote_dir} && (git rev-parse --git-dir >/dev/null 2>&1 || git init -q) && "
        f"mkdir -p {ROOM} {PLUGINS} && chmod 700 {ROOM} && rm -f {ROOM}/yudaemond*.sock && "
        f"{'./dome' if buck2() else 'bazel'} build //daemon:yudaemond-sim //lib/yudae:yudae-clock.so"
    )
    subprocess.run(["ssh", host, prep], check=True)
    link = Path(tempfile.mkdtemp(prefix="dome-sim.", dir="/tmp"))
    log = open(sim.log_path, "w")
    local_sock = Path(link) / "daemon.sock"
    remote_sock = f"{remote_dir}/{ROOM}/yudaemond.sock"
    daemon = subprocess.Popen(outside_slice([
        "ssh", "-tt", "-o", "ExitOnForwardFailure=yes",
        "-L", f"{local_sock}:{remote_sock}", host,
        f"cd {remote_dir} && python3 tools/sim.py --jail",
    ]), stdout=log, stderr=log, stdin=subprocess.DEVNULL)
    try:
        sim.wait_listening(daemon)
        copies = repo / "target/sim/copies"
        try:
            pictures(host, remote_dir, copies, repo)
        except Exception:
            print("some pictures could not be copied")
        env = os.environ.copy()
        env["SHELL_SOURCE"] = str(local_sock)
        env["SHELL_FILES"] = str(copies)
        run_shell(repo / "target/bin/desktop/shell/dome-shell", args, env, sim, daemon)
    finally:
        if daemon.poll() is None:
            daemon.terminate()
            try:
                daemon.wait(2)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()
        log.close()
        shutil.rmtree(link, ignore_errors=True)


def main():
    if sys.argv[1:] == ["--jail"]:
        repo = root()
        prepare_jail(repo)
        os.execvp("bwrap", jail_command(repo))
    repo = root()
    args = sys.argv[1:]
    simulate(repo, args)


if __name__ == "__main__":
    main()

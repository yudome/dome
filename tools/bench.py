#!/usr/bin/env python3
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, root, release_bin

RELEASE = ["--config=release"]


def field(text, name):
    match = re.search(r'"' + re.escape(name) + r'":(\d+)', text or "")
    return int(match.group(1)) if match else 0


def main():
    args = sys.argv[1:]
    seconds = "5"
    cold = False
    real = False
    files_arg = None
    rest = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in ("--seconds", "-s") and i + 1 < len(args):
            seconds = args[i + 1]
            i += 2
        elif arg.startswith("--seconds="):
            seconds = arg.split("=", 1)[1]
            i += 1
        elif arg == "--cold":
            cold = True
            i += 1
        elif arg == "--real":
            real = True
            i += 1
        elif arg.startswith("--files="):
            files_arg = arg.split("=", 1)[1]
            i += 1
        elif arg == "--files" and i + 1 < len(args):
            files_arg = args[i + 1]
            i += 2
        else:
            rest.append(arg)
            i += 1
    verb = rest[0] if rest and rest[0] in ("disk", "files", "wallpaper") else None
    if rest and rest[0] == "mem":
        if len(rest) > 2 or (len(rest) > 1 and rest[1] != "host"):
            raise SystemExit("usage: bazel run bench -- mem [host]")
    elif rest and not verb:
        raise SystemExit(f"unknown benchmark: {rest[0]}")
    repo = root()
    bazel(["build", *RELEASE, "//daemon:yudaemond"])
    full = release_bin("daemon", "yudaemond")
    if rest and rest[0] == "mem":
        host = subprocess.run([full, "mem", "check", "--profile", "host"], cwd=repo).returncode
        guest = len(rest) == 1
        if guest:
            bazel(["build", *RELEASE, "--symlink_prefix=target/", "//daemon:yudaemond"])
        vm = 0 if not guest else subprocess.run([full, "vm", "scenario", "mem-budget"], cwd=repo).returncode
        if host != 0 or vm != 0:
            raise SystemExit("mem over budget")
        return
    if verb:
        command = [full, "bench", verb, *rest[1:]]
        if cold:
            command.append("--cold")
        if real:
            command.append("--real")
        if files_arg is not None:
            command.append(f"--files={files_arg}")
        result = subprocess.run(command, cwd=repo)
        if result.returncode:
            raise SystemExit(result.returncode)
        return
    result = subprocess.run([full, "bench", "--json", "--seconds", seconds], cwd=repo, capture_output=True, text=True, check=True)
    full_out = result.stdout
    full_idle = field(full_out, "idleRssKb")
    started = time.monotonic()
    bazel(["build", *RELEASE, "//daemon:yudaemond-headless"])
    cold_ms = int((time.monotonic() - started) * 1000)
    headless = release_bin("daemon", "yudaemond-headless")
    runtime = Path(tempfile.mkdtemp(prefix="ydheadless-", dir="/tmp"))
    env = os.environ.copy()
    env["XDG_RUNTIME_DIR"] = str(runtime)
    proc = subprocess.Popen([str(headless), "run"], cwd=repo, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    socket_path = runtime / "yudaemond.sock"
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and not socket_path.is_file():
        time.sleep(0.02)
    failed = False
    try:
        if not socket_path.is_file():
            print("FAIL headless daemon did not open its socket")
            failed = True
        else:
            probe = subprocess.run(
                [str(full), "bench", "--json", "--seconds", seconds],
                cwd=repo, env=env, capture_output=True, text=True, check=True,
            ).stdout
            listen = field(probe, "listenMs")
            idle = field(probe, "idleRssKb")
            size = headless.stat().st_size
            gates = [
                ("cold build", cold_ms, 20000, "ms"),
                ("headless binary", size, 3 * 1024 * 1024, "B"),
                ("headless start", listen, 10, "ms"),
                ("headless idle rss", idle, 8 * 1024, "kB"),
            ]
            for name, value, budget, unit in gates:
                state = "ok  " if value <= budget else "FAIL"
                if value > budget:
                    failed = True
                print(f"{state} {name:<20} {value:>10} {unit}  budget {budget}")
            spawn = subprocess.run(
                [str(full), "spawn-check", "--seconds", seconds],
                cwd=repo, env=env, capture_output=True, text=True,
            )
            if spawn.returncode == 0:
                print("ok   headless spawns    " + spawn.stdout.strip())
            else:
                failed = True
                print("FAIL headless spawns    " + (spawn.stderr or spawn.stdout).strip())
            print(f"info full daemon idle rss {full_idle} kB (not a gate)")
    finally:
        proc.terminate()
        try:
            proc.wait(2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        shutil.rmtree(runtime, ignore_errors=True)
    if failed:
        print("bench over budget")
        raise SystemExit("bench over budget")
    print("bench within budget")


if __name__ == "__main__":
    main()

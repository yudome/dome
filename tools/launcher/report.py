import json
import os
import subprocess
import time
from pathlib import Path

from . import service, setup
from .settings import CACHE, GB, ROOT, memory_total

GROUP = service.GROUP


def size(value):
    return f"{value / GB:.1f} GB" if value >= GB / 10 else f"{value / 1000**2:.0f} MB"


def active():
    found = []
    folder = CACHE / "builds"
    for file in sorted(folder.iterdir()) if folder.is_dir() else []:
        try:
            os.kill(int(file.name), 0)
            found.append(json.loads(file.read_text()))
        except ProcessLookupError:
            file.unlink()
        except (OSError, ValueError):
            pass
    return found


def _snapshot(workspace):
    done = subprocess.run([setup.buck2_bin(), "status", "--snapshot"], cwd=workspace, capture_output=True, text=True)
    try:
        return json.loads(done.stdout).get("snapshot") or {}
    except ValueError:
        return {}


def running():
    try:
        return len(os.listdir(service.HOME / "work"))
    except OSError:
        return 0


def _processes():
    if GROUP.is_dir():
        pids = [int(p) for file in GROUP.rglob("cgroup.procs") for p in file.read_text().split()]
    else:
        listed = subprocess.run(["pgrep", "-u", str(os.getuid()), "-f", "nativelink|buck2|rustc|zig"], capture_output=True, text=True).stdout
        pids = [int(p) for p in listed.split()]
    if not pids:
        return []
    listed = subprocess.run(["ps", "-o", "pid=,rss=,time=,args=", "-p", ",".join(map(str, pids))], capture_output=True, text=True).stdout
    return [line.split(None, 3) for line in listed.splitlines()]


def workers(_=None):
    rows = _processes()
    if not rows:
        print("nothing is running")
    for pid, rss, used, command in sorted(rows, key=lambda row: -int(row[1])):
        print(f"{pid:>8} {size(int(rss) * 1024):>9} {used:>9}  {command[:110]}")
    return 0


def resources(_=None):
    limit = service.limits()
    print(f"budget     {limit['cpu']} CPUs, {size(limit['memory_kb'] * 1024)} of {size(memory_total())} for compilers")
    if GROUP.is_dir():
        def read(name):
            return (GROUP / name).read_text().strip()

        def shown(value):
            return "no limit" if value == "max" else size(int(value))

        before = int(read("cpu.stat").split()[1])
        time.sleep(0.25)
        cpu = (int(read("cpu.stat").split()[1]) - before) / 250000
        print(f"memory     {shown(read('memory.current'))} now, {shown(read('memory.peak'))} peak, {shown(read('memory.high'))} soft, {shown(read('memory.max'))} hard")
        print(f"swap       {shown(read('memory.swap.current'))} now, {shown(read('memory.swap.max'))} hard")
        print(f"cpu        {cpu:.1f} CPUs in use")
    rows = _processes()
    linkers = sum(1 for row in rows if "ld.lld" in row[3] or "/ld " in row[3])
    waiting = max(0, sum(_queue(b["workspace"]) for b in _one_per_workspace(active())) - running())
    print(f"actions    {running()} running, {waiting} waiting, {linkers} linking")
    return 0


def _one_per_workspace(builds):
    return list({b["workspace"]: b for b in builds}.values())


def _queue(workspace):
    found = _snapshot(workspace)
    ended = found.get("re_executes_finished_successfully", 0) + found.get("re_executes_finished_with_error", 0)
    return max(0, found.get("re_executes_started", 0) - ended)


def status(_=None):
    print(f"service    {'running on ' + service.address() if service.alive() else 'stopped, starts with the next build'}")
    builds = active()
    print(f"builds     {len(builds)} active")
    for build in builds:
        print(f"           {time.time() - build['started']:.0f} s  {build['workspace']}  {' '.join(build['command'])[:90]}")
    resources()
    return 0


def daemon():
    done = subprocess.run([setup.buck2_bin(), "status"], cwd=ROOT, capture_output=True, text=True)
    print(done.stdout.strip() or done.stderr.strip())
    return done.returncode


def recent(count=20):
    try:
        lines = (CACHE / "history").read_text().splitlines()
    except OSError:
        return []
    return [json.loads(line) for line in lines[-count:]]


def ran(workspace):
    done = subprocess.run([setup.buck2_bin(), "log", "what-ran", "--format", "json"], cwd=workspace, capture_output=True, text=True)
    return [json.loads(line) for line in done.stdout.splitlines() if line.startswith("{")]


def reuse():
    executed, reused, joined, seen = 0, 0, 0, set()
    places = {row["workspace"] for row in recent() if Path(row["workspace"], ".buckconfig").is_file()}
    for place in sorted(places):
        for row in ran(place):
            how = row.get("reproducer", {})
            kind = how.get("executor", "").lower()
            digest = how.get("details", {}).get("digest")
            if "cache" in kind:
                reused += 1
            elif digest in seen:
                joined += 1
            else:
                executed += 1
                if digest:
                    seen.add(digest)
    return len(places), executed, reused, joined


def profile():
    trace = ROOT / "buck-out" / "profile.json"
    for verb in (["summary"], ["slowest-path"], ["critical-path"]):
        print(f"\n{verb[0]}", flush=True)
        subprocess.run([setup.buck2_bin(), "log", *verb], cwd=ROOT)
    done = subprocess.run([setup.buck2_bin(), "log", "chrome-trace", "--trace-path", str(trace)], cwd=ROOT)
    print(f"\ntrace: {trace}")
    return done.returncode

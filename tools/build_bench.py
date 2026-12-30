#!/usr/bin/env python3
import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

HOME = Path(os.environ.get("DOME_BENCH") or Path.home() / "dome-bench") / "compare"
USER = Path(f"/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service")
DEV = ["//:daemon", "//daemon/agent/crates/client:client"]
FULL = ["//:daemon", "//:dome", "//:lupa"]
EDITS = {
    "zig-leaf": ("daemon/src/lib/text/calc.zig", "const probe_{} = 1;", "//:daemon"),
    "zig-main": ("daemon/src/main.zig", "const probe_{} = 1;", "//:daemon"),
    "rust-shell": ("desktop/shell/src/wall.rs", "const _PROBE_{}: u8 = 1;", "//:dome"),
    "rust-kit": ("desktop/kit/src/theme.rs", "const _PROBE_{}: u8 = 1;", "//:dome"),
    "rust-agent": ("daemon/agent/crates/client/src/lib.rs", "const _PROBE_{}: u8 = 1;", "//daemon/agent/crates/client:client"),
    "c-file": ("daemon/src/c/loud.c", "static int probe_{} __attribute__((unused));", "//:daemon"),
    "c-header": ("daemon/src/c/loud.h", "struct probe_{};", "//:daemon"),
    "generated": ("daemon/src/c/clockshim.c", "static int probe_{} __attribute__((unused));", "//tools:yudae-clock.so"),
}
INFRA = ("buck2d", "(buck2-forkserver)", "/usr/bin/nativelink", "/bin/sh")


class Checkout:
    kept = [".git", "buck-out", ".buckconfig.local", ".dome-prelude"]
    group = USER / "dome.slice" / "dome-build.slice"

    def __init__(self, name, source, port):
        self.name = name
        self.home = HOME / name
        self.source = Path(source).resolve()
        self.service = f"dome-build-service-{port}"
        self.env = {**os.environ, "XDG_CACHE_HOME": str(self.home / "cache"), "DOME_BUILD_PORT": str(port), "DOME_BUILD_LOG": "info"}
        self.state = self.home / "cache" / "dome" / "buck2"
        self.state.mkdir(parents=True, exist_ok=True)

    def place(self, i):
        return self.home / f"ws{i}"

    def fresh(self, i):
        place = self.place(i)
        if (place / "buck-out").exists():
            subprocess.run(["buck2", "kill"], cwd=place, env=self.env, capture_output=True)
            shutil.rmtree(place / "buck-out")
        subprocess.run(["rsync", "-a", "--delete", *(f"--exclude=/{x}" for x in self.kept), f"{self.source}/", f"{place}/"], check=True)
        subprocess.run(["git", "init", "-q"], cwd=place, check=True)
        subprocess.run(["git", "add", "-A"], cwd=place, check=True)
        subprocess.run(["git", "-c", "user.name=dome", "-c", "user.email=dome@localhost", "commit", "-qm", "bench"], cwd=place, check=True)

    def build(self, i, targets):
        started = time.monotonic()
        done = subprocess.run(["nix", "run", ".", "--", "build", *targets], cwd=self.place(i), env=self.env, capture_output=True, text=True)
        text = done.stdout + done.stderr
        return time.monotonic() - started, done.returncode, self.count(text), text

    def stop(self, i):
        subprocess.run(["buck2", "kill"], cwd=self.place(i), env=self.env, capture_output=True)
        if (self.state / "anchor").exists():
            subprocess.run(["buck2", "kill"], cwd=self.state / "anchor", env=self.env, capture_output=True)

    def stop_service(self):
        subprocess.run(["systemctl", "--user", "stop", self.service], capture_output=True)

    def empty(self):
        self.stop_service()
        for name in ("service", "zig", "rustc"):
            subprocess.run(["rm", "-rf", self.state / name])

    def count(self, text):
        found = re.findall(r"Commands: \d+ \(cached: (\d+), remote: (\d+), local: (\d+)\)", text)
        if not found:
            return {"run": 0, "reused": 0}
        cached, remote, local = map(int, found[-1])
        return {"run": remote + local, "reused": cached}

    def executed(self):
        try:
            return (self.state / "service" / "log").read_text(errors="replace").count("Executing command")
        except OSError:
            return 0


class Meter:
    def __init__(self, group):
        self.group, self.over = group, threading.Event()
        self.peak = {"memory": 0, "all": 0, "infra": 0}

    def stat(self, name, key):
        try:
            text = (self.group / name).read_text()
        except OSError:
            return 0
        if key is None:
            return int(text)
        if name == "io.stat":
            return sum(int(n) for n in re.findall(key + r"=(\d+)", text))
        return int(re.search(rf"^{key} (\d+)", text, re.M).group(1))

    def used(self):
        return sum(self.stat("memory.stat", key) for key in ("anon", "shmem", "kernel")) + self.stat("memory.swap.current", None)

    def infra(self):
        total = 0
        for file in self.group.rglob("cgroup.procs") if self.group.is_dir() else []:
            try:
                pids = file.read_text().split()
            except OSError:
                continue
            for pid in pids:
                try:
                    if Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").startswith(INFRA):
                        rollup = Path(f"/proc/{pid}/smaps_rollup").read_text()
                        total += 1024 * sum(int(re.search(rf"^{key}:\s+(\d+)", rollup, re.M).group(1)) for key in ("Pss_Anon", "SwapPss"))
                except (OSError, AttributeError):
                    pass
        return total

    def watch(self):
        ticks = 0
        while not self.over.wait(0.2):
            self.peak["memory"] = max(self.peak["memory"], self.used())
            self.peak["all"] = max(self.peak["all"], self.stat("memory.current", None))
            if ticks % 5 == 0:
                self.peak["infra"] = max(self.peak["infra"], self.infra())
            ticks += 1

    def __enter__(self):
        self.before = {"cpu": self.stat("cpu.stat", "usage_usec"), "read": self.stat("io.stat", "rbytes"), "write": self.stat("io.stat", "wbytes"), "kills": self.stat("memory.events", "oom_kill")}
        self.thread = threading.Thread(target=self.watch)
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.over.set()
        self.thread.join()
        self.peak["memory"] = max(self.peak["memory"], self.used())
        self.peak["infra"] = max(self.peak["infra"], self.infra())
        after = {"cpu": self.stat("cpu.stat", "usage_usec"), "read": self.stat("io.stat", "rbytes"), "write": self.stat("io.stat", "wbytes"), "kills": self.stat("memory.events", "oom_kill")}
        self.spent = {key: after[key] - self.before[key] for key in after}


class Bench:
    def __init__(self, tools, out):
        self.tools, self.out = tools, out
        self.token = int(time.time())

    def edit(self, tool, i, name):
        file, text, target = EDITS[name]
        self.token += 1
        with open(tool.place(i) / file, "a") as f:
            f.write(text.format(self.token) + "\n")
        return [target]

    def measure(self, tool, scenario, rep, jobs):
        load = os.getloadavg()[0]
        before = tool.executed()
        results = [None] * len(jobs)
        gate = threading.Barrier(len(jobs) + 1)

        def one(k, i, targets):
            gate.wait()
            results[k] = tool.build(i, targets)

        threads = [threading.Thread(target=one, args=(k, *job)) for k, job in enumerate(jobs)]
        for thread in threads:
            thread.start()
        with Meter(tool.group) as meter:
            gate.wait()
            started = time.monotonic()
            for thread in threads:
                thread.join()
            total = time.monotonic() - started
        ran = sum(r[2]["run"] for r in results)
        row = {
            "tool": tool.name, "scenario": scenario, "agents": len(jobs), "rep": rep, "total": round(total, 3),
            "builds": [round(r[0], 3) for r in results], "codes": [r[1] for r in results],
            "asked": ran + sum(r[2]["reused"] for r in results), "run": max(0, tool.executed() - before),
            "peak": meter.peak["memory"], "peak_all": meter.peak["all"], "infra": meter.peak["infra"], **meter.spent, "load": round(load, 2),
        }
        if any(row["codes"]):
            row["error"] = next(r[3] for r in results if r[1])[-1500:]
        self.write(row)
        return row

    def write(self, row):
        with open(self.out, "a") as f:
            f.write(json.dumps(row) + "\n")
        print(json.dumps({k: v for k, v in row.items() if k != "error"}), flush=True)

    def cold(self, tool, scenario, rep, n, targets):
        for i in range(1, n + 1):
            tool.fresh(i)
        tool.stop(1)
        tool.empty()
        self.measure(tool, scenario, rep, [(i, targets) for i in range(1, n + 1)])

    def order(self, rep):
        return self.tools if rep % 2 else self.tools[::-1]

    def finish(self, tool, n=8):
        for i in range(1, n + 1):
            if tool.place(i).exists():
                tool.stop(i)
        tool.stop_service()

    def single(self, reps):
        for rep in range(1, reps + 1):
            for tool in self.order(rep):
                self.cold(tool, "cold", rep, 1, FULL)
                tool.build(1, FULL)
                self.measure(tool, "no-change", rep, [(1, FULL)])
                for name in EDITS:
                    if name == "generated":
                        tool.build(1, [EDITS[name][2]])
                    if name == "rust-agent":
                        tool.build(1, [EDITS[name][2]])
                    self.measure(tool, f"edit {name}", rep, [(1, self.edit(tool, 1, name))])
                time.sleep(5)
                meter = Meter(tool.group)
                self.write({"tool": tool.name, "scenario": "idle", "agents": 1, "rep": rep, "peak": meter.used(), "infra": meter.infra()})
                tool.fresh(2)
                self.measure(tool, "fresh workspace", rep, [(2, FULL)])
                tool.stop(2)
                tool.stop(1)
                tool.stop_service()
                self.measure(tool, "service start", rep, [(1, FULL)])
                self.finish(tool)

    def many(self, reps, counts):
        for n in counts:
            for rep in range(1, reps + 1):
                for tool in self.order(rep):
                    self.cold(tool, "identical cold", rep, n, DEV)
                    if n == 4:
                        self.four(tool, rep)
                    time.sleep(5)
                    meter = Meter(tool.group)
                    self.write({"tool": tool.name, "scenario": "idle after identical builds", "agents": n, "rep": rep, "peak": meter.used(), "infra": meter.infra()})
                    self.finish(tool)

    def four(self, tool, rep):
        self.measure(tool, "identical no-change", rep, [(i, DEV) for i in range(1, 5)])
        for scenario, names in (
            ("different Rust edits", ["rust-agent"] * 4),
            ("different Zig edits", ["zig-leaf"] * 4),
            ("mixed edits", ["rust-agent", "zig-leaf", "zig-main", "c-file"]),
            ("same dependency, different edits", ["c-header"] * 4),
        ):
            self.measure(tool, scenario, rep, [(i, self.edit(tool, i, name)) for i, name in enumerate(names, 1)])
        self.measure(tool, "full build beside edits", rep, [(1, ["//:dome"]), *((i, self.edit(tool, i, name)) for i, name in ((2, "zig-leaf"), (3, "rust-agent"), (4, "zig-main")))])
        for i in range(1, 5):
            tool.fresh(i)
        self.measure(tool, "identical warm, fresh workspaces", rep, [(i, DEV) for i in range(1, 5)])


def table(path):
    rows = [json.loads(line) for line in open(path)]
    keys = list(dict.fromkeys((r["scenario"], r["agents"]) for r in rows))

    def values(tool, key, field):
        return [field(r) for r in rows if r["tool"] == tool and (r["scenario"], r["agents"]) == key and not any(r.get("codes", []))]

    def shown(found, digits):
        return f"{statistics.median(found):.{digits}f} ({min(found):.{digits}f}–{max(found):.{digits}f})" if found else "–"

    measures = [
        ("total s", lambda r: r.get("total", 0), 2),
        ("mean build s", lambda r: statistics.mean(r.get("builds") or [0]), 2),
        ("peak RAM MB", lambda r: r["peak"] / 1e6, 0),
        ("infra RAM MB", lambda r: r["infra"] / 1e6, 0),
        ("CPU s", lambda r: r.get("cpu", 0) / 1e6, 1),
        ("written MB", lambda r: r.get("write", 0) / 1e6, 0),
        ("actions run", lambda r: r.get("run", 0), 0),
    ]
    print("| workload | agents | measure | old | new | change | samples |\n|---|---:|---|---:|---:|---:|---:|")
    for key in keys:
        for name, field, digits in measures:
            if key[0] == "idle" and "RAM" not in name:
                continue
            old, new = values("old", key, field), values("new", key, field)
            change = "–"
            if old and new and statistics.median(old):
                change = f"{100 * (statistics.median(new) / statistics.median(old) - 1):+.0f} %"
            print(f"| {key[0]} | {key[1]} | {name} | {shown(old, digits)} | {shown(new, digits)} | {change} | {len(old)}/{len(new)} |")
    failed = [r for r in rows if any(r.get("codes", []))]
    for r in failed:
        print(f"\nfailed: {r['tool']} {r['scenario']} {r['agents']} rep {r['rep']}: {r['codes']}")


def main():
    parser = argparse.ArgumentParser(prog="build_bench.py")
    parser.add_argument("--old", help="a checkout to compare with")
    parser.add_argument("--new", help="the checkout to measure")
    parser.add_argument("--agents", default="1,2,4,6,8")
    parser.add_argument("--reps", type=int, default=5)
    parser.add_argument("--only", choices=["single", "many", "cold"])
    parser.add_argument("--out", default=str(HOME / "results.jsonl"))
    parser.add_argument("--table", action="store_true")
    args = parser.parse_args()
    if args.table:
        return table(args.out)
    tools = [Checkout(name, source, port) for name, source, port in (("old", args.old, 48200), ("new", args.new, 48202)) if source]
    if not tools:
        sys.exit("name a checkout with --new, --old or both")
    bench = Bench(tools, args.out)
    try:
        if args.only == "cold":
            for rep in range(1, args.reps + 1):
                for tool in bench.order(rep):
                    bench.cold(tool, "cold", rep, 1, FULL)
                    bench.cold(tool, "small cold", rep, 1, DEV)
                    bench.finish(tool)
            return
        if args.only != "many":
            bench.single(args.reps)
        if args.only != "single":
            bench.many(args.reps, [int(n) for n in args.agents.split(",")])
    finally:
        for tool in tools:
            bench.finish(tool)


if __name__ == "__main__":
    main()

const std = @import("std");
const vercmp = @import("core/vercmp.zig");
const alpmdb = @import("core/alpmdb.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;
const eql = std.mem.eql;

const Kind = enum { cmd, install, uninstall };
const Timing = struct { group: []const u8, label: []const u8, ms: f64, rssKb: f64 = 0, cpuMs: f64 = 0, ok: bool = true, cachedMs: f64 = 0, kind: Kind = .cmd };
const Check = struct { label: []const u8, pacman: u64, malta: u64 };

const Row = struct {
    at: i64 = 0,
    installed: u64 = 0,
    extraDbBytes: u64 = 0,
    runs: u64 = 0,
    timings: []const Timing = &.{},
    net: []const Timing = &.{},
    checks: []const Check = &.{},
    vercmpPairs: u64 = 0,
    vercmpMismatches: u64 = 0,
    vercmpNs: f64 = 0,
    indexLoadP50Us: f64 = 0,
    indexLoadP99Us: f64 = 0,
    accuracy: bool = false,
};

const conf =
    \\[options]
    \\Architecture = auto
    \\SigLevel = Never
    \\[core]
    \\Server = file:///nonexistent
    \\[extra]
    \\Server = file:///nonexistent
    \\
;

const env = [_][]const u8{ "MALTA_DBPATH=/tmp/db", "MALTA_PACMAN_CONF=/tmp/bench.conf", "MALTA_NO_FLATPAK=1", "MALTA_CACHE_DIR=/tmp/mcache", "MALTA_STATE_DIR=/tmp/mstate", "NO_COLOR=1" };
const pacman = [_][]const u8{ "pacman", "--config", "/tmp/bench.conf", "--dbpath", "/tmp/db", "--color", "never" };
const repos = [_][]const u8{ "core", "extra" };

const Mode = enum { text, json, md };

pub fn main(init: std.process.Init) !u8 {
    const io = init.io;
    const arena = init.arena.allocator();
    const args = try init.minimal.args.toSlice(arena);
    var mode: Mode = .text;
    var inside = false;
    var net = false;
    var only_fixture = false;
    var from: ?[]const u8 = null;
    var only: ?[]const u8 = null;
    var runs: usize = 15;
    var malta: []const u8 = "zig-out/bin/mt";
    for (args[1..]) |a| {
        if (eql(u8, a, "--json")) {
            mode = .json;
        } else if (eql(u8, a, "--md")) {
            mode = .md;
        } else if (eql(u8, a, "--inside")) {
            inside = true;
        } else if (eql(u8, a, "--net")) {
            net = true;
        } else if (eql(u8, a, "--fixture")) {
            only_fixture = true;
        } else if (std.mem.startsWith(u8, a, "--from=")) {
            from = a["--from=".len..];
        } else if (std.mem.startsWith(u8, a, "--only=")) {
            only = a["--only=".len..];
        } else if (std.mem.startsWith(u8, a, "--runs=")) {
            runs = try std.fmt.parseInt(usize, a["--runs=".len..], 10);
        } else if (!eql(u8, a, "--offline")) malta = a;
    }
    if (from) |p| {
        const body = try Io.Dir.cwd().readFileAlloc(io, p, arena, .unlimited);
        return render(io, arena, try std.json.parseFromSliceLeaky(Row, arena, body, .{ .ignore_unknown_fields = true }), mode);
    }
    if (inside) return measure(io, arena, runs, net, only);

    const db = init.environ_map.get("MALTA_BENCH_DB") orelse "bench/db";
    Io.Dir.cwd().access(io, try std.fmt.allocPrint(arena, "{s}/sync/extra.db", .{db}), .{}) catch try fixture(io, arena, db);
    if (only_fixture) return 0;

    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(arena, &.{ "docker", "run", "--rm" });
    if (net) try argv.append(arena, "--privileged");
    for (env) |e| try argv.appendSlice(arena, &.{ "-e", e });
    const mounts = [_][2][]const u8{
        .{ try std.process.executablePathAlloc(io, arena), "/bench" },
        .{ try Io.Dir.cwd().realPathFileAlloc(io, db, arena), "/db" },
        .{ try Io.Dir.cwd().realPathFileAlloc(io, malta, arena), "/malta" },
    };
    for (mounts) |m| try argv.appendSlice(arena, &.{ "-v", try std.fmt.allocPrint(arena, "{s}:{s}:ro", .{ m[0], m[1] }) });
    try argv.appendSlice(arena, &.{ "archlinux:latest", "/bench", "--inside", try std.fmt.allocPrint(arena, "--runs={d}", .{runs}), if (net) "--net" else "--offline" });
    const res = try std.process.run(arena, io, .{ .argv = argv.items });
    std.debug.print("{s}", .{res.stderr});
    if (res.term != .exited or res.term.exited != 0) return 1;
    const row = try std.json.parseFromSliceLeaky(Row, arena, res.stdout, .{});
    _ = try render(io, arena, row, mode);

    try Io.Dir.cwd().createDirPath(io, "bench");
    const history = Io.Dir.cwd().readFileAlloc(io, "bench/results.jsonl", arena, .unlimited) catch "";
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = "bench/results.jsonl", .data = try std.fmt.allocPrint(arena, "{s}{f}\n", .{ history, std.json.fmt(row, .{}) }) });
    if (row.accuracy and init.environ_map.get("MALTA_BENCH_NO_SPEED_GATE") != null) return 0;
    return gate(io, arena, row);
}

fn render(io: Io, arena: Allocator, row: Row, mode: Mode) !u8 {
    var buf: [8192]u8 = undefined;
    var out = Io.File.stdout().writer(io, &buf);
    switch (mode) {
        .json => try out.interface.print("{f}\n", .{std.json.fmt(row, .{})}),
        .text => try table(&out.interface, row),
        .md => try markdown(io, arena, &out.interface, row),
    }
    try out.interface.flush();
    return 0;
}

fn table(w: *Io.Writer, row: Row) !void {
    try w.print("db: {d} installed, {d:.1}MB extra.db, median of {d} runs\n", .{ row.installed, @as(f64, @floatFromInt(row.extraDbBytes)) / 1e6, row.runs });
    var group: []const u8 = "";
    for ([_][]const Timing{ row.timings, row.net }) |ts| for (ts) |t| {
        if (!eql(u8, group, t.group)) try w.print("## {s}\n", .{t.group});
        group = t.group;
        try w.print("{s:<48} {d:>9.1} ms {d:>7.1} MB {d:>9.1} ms cpu", .{ t.label, t.ms, t.rssKb / 1024, t.cpuMs });
        if (t.cachedMs > 0) try w.print(" {d:>9.1} ms cached", .{t.cachedMs});
        try w.print("{s}\n", .{if (t.ok) "" else "  FAILED"});
    };
    try w.print("\n", .{});
    for (row.checks) |c| try w.print("sanity: {s:<20} pacman={d} malta={d}\n", .{ c.label, c.pacman, c.malta });
    try w.print("vercmp: {d} pairs, {d} differ from pacman, {d:.1} ns/op\n", .{ row.vercmpPairs, row.vercmpMismatches, row.vercmpNs });
    try w.print("index load: p50 {d:.0}us  p99 {d:.0}us\n", .{ row.indexLoadP50Us, row.indexLoadP99Us });
    try w.print("malta total: {d:.1} ms\n", .{maltaMs(row)});
}

fn markdown(io: Io, arena: Allocator, w: *Io.Writer, row: Row) !void {
    var info = std.mem.tokenizeScalar(u8, proc(io, arena, "/proc/cpuinfo"), '\n');
    const model = while (info.next()) |l| {
        if (std.mem.startsWith(u8, l, "model name")) break std.mem.trim(u8, l[std.mem.findScalar(u8, l, ':').? + 1 ..], " ");
    } else "unknown CPU";
    try w.print("### malta vs pacman\n\nLinux {s} · {s} × {d} · {d} installed · {d:.1} MB extra.db · median of {d} runs\n\n", .{ std.mem.trim(u8, proc(io, arena, "/proc/sys/kernel/osrelease"), "\n"), model, std.Thread.getCpuCount() catch 0, row.installed, @as(f64, @floatFromInt(row.extraDbBytes)) / 1e6, row.runs });
    if (row.timings.len > 0) try timingTable(w, row.timings);
    var ni: usize = 0;
    while (ni < row.net.len and row.net[ni].kind == .cmd) ni += 1;
    var nu = ni;
    while (nu < row.net.len and row.net[nu].kind == .install) nu += 1;
    if (ni > 0) {
        try w.print("\n### With the network: real repos, AUR and Flathub\n\nMedian of 5 runs. mt searches its local AUR and Flathub indexes, which it refreshes in the background at most once an hour. Faster is against the first command in each group.\n\n", .{});
        try timingTable(w, row.net[0..ni]);
    }
    if (nu > ni) {
        try w.print("\n### Installs: download and install time\n\nMedian of 3 runs each. Download + install starts with nothing cached; install only runs again with the package already downloaded (and, for the AUR, already built). Download is the difference. Faster compares download + install.\n\n| Test | Command | Download + install | Install only | Download | Peak RAM | Faster |\n|:--|:--|--:|--:|--:|--:|--:|\n", .{});
        var group: []const u8 = "";
        var base: f64 = 0;
        for (row.net[ni..nu]) |t| {
            const first = !eql(u8, group, t.group);
            if (first) base = t.ms;
            group = t.group;
            try w.print("| {s} | {s} | {d:.0} ms | {d:.0} ms | {d:.0} ms | {d:.1} MB | ", .{ if (first) t.group else "", t.label, t.ms, t.cachedMs, @max(0, t.ms - t.cachedMs), t.rssKb / 1024 });
            if (!t.ok) try w.print("failed |\n", .{}) else if (first) try w.print("|\n", .{}) else try w.print("{d:.1}x |\n", .{base / t.ms});
        }
    }
    if (nu < row.net.len) {
        try w.print("\n### Uninstalls\n\nMedian of 3 runs each. Every run installs the package again with the stock tool first, then times the uninstall. Faster is against the first command in each group.\n\n", .{});
        try timingTable(w, row.net[nu..]);
    }
    if (row.checks.len > 0) {
        try w.print("\n| Sanity check | pacman | malta | |\n|:--|--:|--:|:-:|\n", .{});
        for (row.checks) |c| try w.print("| {s} | {d} | {d} | {s} |\n", .{ c.label, c.pacman, c.malta, if (c.pacman == c.malta) "ok" else "**differs**" });
    }
    if (row.vercmpPairs > 0) try w.print("\n- vercmp: {d} pairs, {d} differ from pacman, {d:.1} ns/op\n- index load: p50 {d:.0} us, p99 {d:.0} us\n- malta total: {d:.1} ms\n", .{ row.vercmpPairs, row.vercmpMismatches, row.vercmpNs, row.indexLoadP50Us, row.indexLoadP99Us, maltaMs(row) });
}

fn timingTable(w: *Io.Writer, ts: []const Timing) !void {
    try w.print("| Test | Command | Wall | Peak RAM | CPU | Faster |\n|:--|:--|--:|--:|--:|--:|\n", .{});
    var group: []const u8 = "";
    var base: f64 = 0;
    for (ts) |t| {
        const first = !eql(u8, group, t.group);
        if (first) base = t.ms;
        try w.print("| {s} | {s} | {d:.1} ms | {d:.1} MB | {d:.1} ms | ", .{ if (first) t.group else "", t.label, t.ms, t.rssKb / 1024, t.cpuMs });
        if (!t.ok) try w.print("failed |\n", .{}) else if (first) try w.print("|\n", .{}) else try w.print("{d:.1}x |\n", .{base / t.ms});
        group = t.group;
    }
}

fn proc(io: Io, arena: Allocator, path: []const u8) []const u8 {
    const f = Io.Dir.cwd().openFile(io, path, .{}) catch return "";
    defer f.close(io);
    var r = f.readerStreaming(io, &.{});
    return r.interface.allocRemaining(arena, .unlimited) catch "";
}

fn gate(io: Io, arena: Allocator, row: Row) !u8 {
    if (!row.accuracy) {
        std.debug.print("bench: pacman and malta disagree\n", .{});
        return 1;
    }
    const path = "bench/baseline.json";
    const body = Io.Dir.cwd().readFileAlloc(io, path, arena, .unlimited) catch {
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = path, .data = try std.fmt.allocPrint(arena, "{f}\n", .{std.json.fmt(row, .{ .whitespace = .indent_2 })}) });
        std.debug.print("bench: seeded {s}\n", .{path});
        return 0;
    };
    const base = try std.json.parseFromSliceLeaky(Row, arena, body, .{ .ignore_unknown_fields = true });
    const now = maltaMs(row);
    const was = maltaMs(base);
    if (now * 0.8 <= was) return 0;
    std.debug.print("bench: malta total {d:.1}ms is under 80% of the baseline speed ({d:.1}ms)\n", .{ now, was });
    return 1;
}

fn maltaMs(row: Row) f64 {
    var sum: f64 = 0;
    for (row.timings) |t| sum += if (std.mem.startsWith(u8, t.label, "mt ")) t.ms else 0;
    return sum;
}

fn wanted(only: ?[]const u8, group: []const u8, label: []const u8) bool {
    const o = only orelse return true;
    return std.mem.find(u8, group, o) != null or std.mem.find(u8, label, o) != null;
}

fn measure(io: Io, arena: Allocator, runs: usize, net: bool, only: ?[]const u8) !u8 {
    _ = try std.process.run(arena, io, .{ .argv = &.{ "cp", "-r", "/db", "/tmp/db" } });
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = "/tmp/bench.conf", .data = conf });

    var names: std.ArrayList([]const u8) = .empty;
    var dir = try Io.Dir.cwd().openDir(io, "/tmp/db/local", .{ .iterate = true });
    var it = dir.iterate();
    while (try it.next(io)) |e| if (e.kind == .directory) try names.append(arena, try arena.dupe(u8, e.name));
    std.mem.sort([]const u8, names.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);
    var pkg = names.items[6];
    for (0..2) |_| pkg = pkg[0 .. std.mem.findScalarLast(u8, pkg, '-') orelse pkg.len];

    const P = pacman;
    const Case = struct { []const u8, []const u8, bool, []const []const u8 };
    const cases = [_]Case{
        .{ "search (two terms)", "pacman -Ss audio codec", false, &(P ++ .{ "-Ss", "audio", "codec" }) },
        .{ "search (two terms)", "mt search --repo (first run)", true, &.{ "/malta", "search", "--repo", "audio", "codec" } },
        .{ "search (two terms)", "mt search --repo", false, &.{ "/malta", "search", "--repo", "audio", "codec" } },
        .{ "search (one common term)", "pacman -Ss python", false, &(P ++ .{ "-Ss", "python" }) },
        .{ "search (one common term)", "mt search --repo python", false, &.{ "/malta", "search", "--repo", "python" } },
        .{ "info", try std.fmt.allocPrint(arena, "pacman -Si {s}", .{pkg}), false, &(P ++ .{ "-Si", pkg }) },
        .{ "info", "mt info (first run)", true, &.{ "/malta", "info", pkg } },
        .{ "info", "mt info", false, &.{ "/malta", "info", pkg } },
        .{ "list explicitly installed", "pacman -Qe", false, &(P ++ .{"-Qe"}) },
        .{ "list explicitly installed", "mt list (first run)", true, &.{ "/malta", "list" } },
        .{ "list explicitly installed", "mt list", false, &.{ "/malta", "list" } },
        .{ "list everything", "pacman -Q", false, &(P ++ .{"-Q"}) },
        .{ "list everything", "mt list --all", false, &.{ "/malta", "list", "--all" } },
        .{ "pending updates (no network)", "pacman -Qu", false, &(P ++ .{"-Qu"}) },
        .{ "pending updates (no network)", "mt update --check (first run)", true, &.{ "/malta", "update", "--check" } },
        .{ "pending updates (no network)", "mt update --check", false, &.{ "/malta", "update", "--check" } },
    };
    var sel: std.ArrayList(Case) = .empty;
    for (cases) |c| if (wanted(only, c[0], c[1])) try sel.append(arena, c);
    const timings = try arena.alloc(Timing, sel.items.len);
    const ms = try arena.alloc(f64, runs);
    const kb = try arena.alloc(f64, runs);
    const cpu = try arena.alloc(f64, runs);
    for (sel.items, timings) |c, *t| {
        _ = try quiet(io, c[3]);
        for (ms, kb, cpu) |*m, *k, *u| {
            if (c[2]) Io.Dir.cwd().deleteTree(io, "/tmp/mcache") catch {};
            _ = try timed(io, c[3], m, k, u);
        }
        t.* = .{ .group = c[0], .label = c[1], .ms = median(ms), .rssKb = median(kb), .cpuMs = median(cpu) };
    }

    var checks_buf: [3]Check = undefined;
    var checks: []const Check = &.{};
    var pairs: u64 = 0;
    var mismatches: u64 = 0;
    var ns: [21]f64 = undefined;
    var loads: [200]f64 = undefined;
    var accurate = true;
    if (only == null) {
        checks_buf = .{
            .{ .label = "pending updates", .pacman = try count(io, arena, &(P ++ .{"-Qu"}), .any), .malta = try count(io, arena, &.{ "/malta", "update", "--check" }, .arrow) },
            .{ .label = "explicit installs", .pacman = try count(io, arena, &(P ++ .{"-Qe"}), .any), .malta = try count(io, arena, &.{ "/malta", "list", "--names" }, .any) },
            .{ .label = "search audio codec", .pacman = try count(io, arena, &(P ++ .{ "-Ss", "audio", "codec" }), .unindented), .malta = try count(io, arena, &.{ "/malta", "search", "--repo", "audio", "codec" }, .repo_line) },
        };
        checks = &checks_buf;

        for (vercmp.vectors) |v| {
            mismatches += @intFromBool(!try agrees(io, arena, v.a, v.b)) + @intFromBool(!try agrees(io, arena, v.b, v.a));
            pairs += 2;
        }
        var prng = std.Random.DefaultPrng.init(42);
        const r = prng.random();
        const chars = "0123456789abcxyz.._+~-:";
        for (0..3000) |_| {
            var a: [12]u8 = undefined;
            var b: [12]u8 = undefined;
            const la = r.intRangeAtMost(usize, 1, a.len);
            const lb = r.intRangeAtMost(usize, 1, b.len);
            for (a[0..la]) |*c| c.* = chars[r.uintLessThan(usize, chars.len)];
            for (b[0..lb]) |*c| c.* = chars[r.uintLessThan(usize, chars.len)];
            if (r.boolean()) @memcpy(b[0 .. @min(la, lb) / 2], a[0 .. @min(la, lb) / 2]);
            mismatches += @intFromBool(!try agrees(io, arena, a[0..la], b[0..lb]));
            pairs += 1;
        }

        var scratch = std.heap.ArenaAllocator.init(std.heap.page_allocator);
        const sync = try alpmdb.loadSyncIndex(io, arena, "/tmp/db", &repos, "/tmp/bcache/sync.idx");
        _ = try alpmdb.loadLocalIndex(io, arena, "/tmp/db", "/tmp/bcache/local.idx");
        for (&loads) |*s| {
            _ = scratch.reset(.retain_capacity);
            const start = Io.Timestamp.now(io, .awake);
            _ = try alpmdb.loadSyncIndex(io, scratch.allocator(), "/tmp/db", &repos, "/tmp/bcache/sync.idx");
            _ = try alpmdb.loadLocalIndex(io, scratch.allocator(), "/tmp/db", "/tmp/bcache/local.idx");
            s.* = @as(f64, @floatFromInt(start.untilNow(io, .awake).toNanoseconds())) / 1e3;
        }
        std.mem.sort(f64, &loads, {}, std.sort.asc(f64));

        var versions: std.ArrayList([]const u8) = .empty;
        var lines = sync.lines();
        while (lines.next()) |l| if (alpmdb.parseLine(l)) |p| try versions.append(arena, p.version);
        for (&ns) |*s| {
            var sum: i64 = 0;
            const start = Io.Timestamp.now(io, .awake);
            for (0..20) |_| for (versions.items[1..], versions.items[0 .. versions.items.len - 1]) |a, b| {
                sum += vercmp.vercmp(a, b);
            };
            std.mem.doNotOptimizeAway(sum);
            s.* = @as(f64, @floatFromInt(start.untilNow(io, .awake).toNanoseconds())) / @as(f64, @floatFromInt(20 * (versions.items.len - 1)));
        }

        accurate = mismatches == 0;
        for (checks) |c| accurate = accurate and c.pacman == c.malta;
    }
    const row: Row = .{
        .at = Io.Timestamp.now(io, .real).toMilliseconds(),
        .installed = names.items.len,
        .extraDbBytes = (try Io.Dir.cwd().statFile(io, "/tmp/db/sync/extra.db", .{})).size,
        .runs = runs,
        .timings = timings,
        .checks = checks,
        .vercmpPairs = pairs,
        .vercmpMismatches = mismatches,
        .vercmpNs = if (only == null) std.mem.min(f64, &ns) else 0,
        .indexLoadP50Us = if (only == null) loads[loads.len / 2] else 0,
        .indexLoadP99Us = if (only == null) loads[loads.len * 99 / 100] else 0,
        .accuracy = accurate,
        .net = if (net) try measureNet(io, arena, only) else &.{},
    };
    var buf: [8192]u8 = undefined;
    var out = Io.File.stdout().writer(io, &buf);
    try out.interface.print("{f}\n", .{std.json.fmt(row, .{})});
    try out.interface.flush();
    return 0;
}

fn timed(io: Io, argv: []const []const u8, m: *f64, k: *f64, u: *f64) !bool {
    const start = Io.Timestamp.now(io, .awake);
    var child = try std.process.spawn(io, .{ .argv = argv, .stdout = .ignore, .stderr = .ignore, .request_resource_usage_statistics = true });
    const term = try child.wait(io);
    m.* = @as(f64, @floatFromInt(start.untilNow(io, .awake).toNanoseconds())) / 1e6;
    const ru = child.resource_usage_statistics.rusage.?;
    k.* = @floatFromInt(ru.maxrss);
    u.* = @as(f64, @floatFromInt(ru.utime.sec + ru.stime.sec)) * 1e3 + @as(f64, @floatFromInt(ru.utime.usec + ru.stime.usec)) / 1e3;
    return term == .exited and term.exited == 0;
}

const as_user = [_][]const u8{ "runuser", "-u", "b", "--", "env", "-i", "HOME=/home/b", "USER=b", "PATH=/usr/local/bin:/usr/bin", "MALTA_FLATPAK_USER=1", "MALTA_NO_TUI=1", "NO_COLOR=1" };
const aur_pkg = "aurutils";
const flatpak_app = "com.github.tchx84.Flatseal";

fn setup(io: Io, arena: Allocator, cwd: ?[]const u8, argv: []const []const u8) !void {
    const res = try std.process.run(arena, io, .{ .argv = argv, .cwd = if (cwd) |c| .{ .path = c } else .inherit });
    if (res.term == .exited and res.term.exited == 0) return;
    std.debug.print("bench: {s} failed\n{s}{s}", .{ try std.mem.join(arena, " ", argv), res.stdout, res.stderr });
    return error.SetupFailed;
}

fn installed(io: Io, arena: Allocator, p: []const u8) !bool {
    const res = try std.process.run(arena, io, .{ .argv = if (eql(u8, p, flatpak_app)) &(as_user ++ .{ "flatpak", "info", "--user", p }) else &.{ "pacman", "-Q", p } });
    return res.term == .exited and res.term.exited == 0;
}

fn measureNet(io: Io, arena: Allocator, only: ?[]const u8) ![]const Timing {
    const U = as_user;
    const Case = struct { []const u8, []const u8, ?[]const u8, Wipe, []const []const u8 };
    const repo = "install from the repos (tree)";
    const aur = "install from the AUR (" ++ aur_pkg ++ ")";
    const fp = "install from Flathub (Flatseal)";
    const cases = [_]Case{
        .{ "search the repos", "pacman -Ss firefox", null, .none, &(U ++ .{ "pacman", "-Ss", "firefox" }) },
        .{ "search the repos", "mt search --repo firefox", null, .none, &(U ++ .{ "mt", "search", "--repo", "firefox" }) },
        .{ "search the AUR", "paru -Ssa firefox", null, .none, &(U ++ .{ "paru", "-Ssa", "firefox" }) },
        .{ "search the AUR", "yay -Ssa firefox", null, .none, &(U ++ .{ "yay", "-Ssa", "firefox" }) },
        .{ "search the AUR", "mt search --aur firefox", null, .none, &(U ++ .{ "mt", "search", "--aur", "firefox" }) },
        .{ "search Flathub", "flatpak search firefox", null, .none, &(U ++ .{ "flatpak", "search", "firefox" }) },
        .{ "search Flathub", "mt search --flatpak firefox", null, .none, &(U ++ .{ "mt", "search", "--flatpak", "firefox" }) },
        .{ "search everything", "paru -Ss firefox", null, .none, &(U ++ .{ "paru", "-Ss", "firefox" }) },
        .{ "search everything", "yay -Ss firefox", null, .none, &(U ++ .{ "yay", "-Ss", "firefox" }) },
        .{ "search everything", "mt search firefox (repos, AUR and Flathub)", null, .none, &(U ++ .{ "mt", "search", "firefox" }) },
        .{ repo, "sudo pacman -S tree", "tree", .repo, &(U ++ .{ "sudo", "pacman", "-S", "--noconfirm", "tree" }) },
        .{ repo, "paru -S tree", "tree", .repo, &(U ++ .{ "paru", "-S", "--noconfirm", "tree" }) },
        .{ repo, "yay -S tree", "tree", .repo, &(U ++ .{ "yay", "-S", "--noconfirm", "tree" }) },
        .{ repo, "mt install tree", "tree", .repo, &(U ++ .{ "mt", "-y", "install", "tree" }) },
        .{ aur, "paru -Sa " ++ aur_pkg, aur_pkg, .aur, &(U ++ .{ "paru", "-Sa", "--noconfirm", "--skipreview", aur_pkg }) },
        .{ aur, "yay -Sa " ++ aur_pkg, aur_pkg, .aur, &(U ++ .{ "yay", "-Sa", "--noconfirm", "--answerdiff", "None", "--answerclean", "None", aur_pkg }) },
        .{ aur, "mt install " ++ aur_pkg, aur_pkg, .aur, &(U ++ .{ "mt", "-y", "install", "--aur", "--skip-review", aur_pkg }) },
        .{ fp, "flatpak install Flatseal", flatpak_app, .flatpak, &(U ++ .{ "flatpak", "install", "--user", "-y", "flathub", flatpak_app }) },
        .{ fp, "mt install Flatseal", flatpak_app, .flatpak, &(U ++ .{ "mt", "-y", "install", "--flatpak", flatpak_app }) },
    };
    const Un = struct { []const u8, []const u8, []const u8, []const []const u8, []const []const u8 };
    const uninstalls = [_]Un{
        .{ "uninstall from the repos (tree)", "sudo pacman -R tree", "tree", &(U ++ .{ "sudo", "pacman", "-S", "--noconfirm", "tree" }), &(U ++ .{ "sudo", "pacman", "-R", "--noconfirm", "tree" }) },
        .{ "uninstall from the repos (tree)", "paru -R tree", "tree", &(U ++ .{ "sudo", "pacman", "-S", "--noconfirm", "tree" }), &(U ++ .{ "paru", "-R", "--noconfirm", "tree" }) },
        .{ "uninstall from the repos (tree)", "mt uninstall tree", "tree", &(U ++ .{ "sudo", "pacman", "-S", "--noconfirm", "tree" }), &(U ++ .{ "mt", "-y", "uninstall", "tree" }) },
        .{ "uninstall from Flathub (Flatseal)", "flatpak uninstall Flatseal", flatpak_app, &(U ++ .{ "flatpak", "install", "--user", "-y", "flathub", flatpak_app }), &(U ++ .{ "flatpak", "uninstall", "--user", "-y", flatpak_app }) },
        .{ "uninstall from Flathub (Flatseal)", "mt uninstall Flatseal", flatpak_app, &(U ++ .{ "flatpak", "install", "--user", "-y", "flathub", flatpak_app }), &(U ++ .{ "mt", "-y", "uninstall", flatpak_app }) },
    };
    var sel: std.ArrayList(Case) = .empty;
    for (cases) |c| if (wanted(only, c[0], c[1])) try sel.append(arena, c);
    var un_sel: std.ArrayList(Un) = .empty;
    for (uninstalls) |c| if (wanted(only, c[0], c[1])) try un_sel.append(arena, c);

    var need_paru = false;
    var need_yay = false;
    var need_flatpak = false;
    var need_aur = false;
    for (sel.items) |c| {
        need_paru = need_paru or std.mem.find(u8, c[1], "paru") != null;
        need_yay = need_yay or std.mem.find(u8, c[1], "yay") != null;
        need_flatpak = need_flatpak or std.mem.find(u8, c[0], "Flathub") != null or std.mem.find(u8, c[1], "flatpak") != null or std.mem.find(u8, c[1], "Flatseal") != null;
        need_aur = need_aur or std.mem.find(u8, c[0], "AUR") != null or std.mem.find(u8, c[1], "aur") != null;
    }
    for (un_sel.items) |c| {
        need_paru = need_paru or std.mem.find(u8, c[1], "paru") != null;
        need_yay = need_yay or std.mem.find(u8, c[1], "yay") != null;
        need_flatpak = need_flatpak or std.mem.find(u8, c[0], "Flathub") != null or std.mem.find(u8, c[1], "flatpak") != null or std.mem.find(u8, c[1], "Flatseal") != null;
        need_aur = need_aur or std.mem.find(u8, c[0], "AUR") != null or std.mem.find(u8, c[1], "aur") != null;
    }

    try setup(io, arena, null, &.{ "pacman-key", "--init" });
    try setup(io, arena, null, &.{ "pacman-key", "--populate" });
    try setup(io, arena, null, &.{ "pacman", "-Syu", "--noconfirm", "--needed", "base-devel", "git", "sudo", "flatpak" });
    try setup(io, arena, null, &.{ "useradd", "-m", "b" });
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = "/etc/sudoers.d/b", .data = "b ALL=(ALL) NOPASSWD: ALL\n" });
    try setup(io, arena, null, &.{ "ln", "-s", "/malta", "/usr/local/bin/mt" });
    if (need_paru or need_yay) {
        for ([_][]const u8{ "paru-bin", "yay-bin" }) |p| {
            if (!(if (eql(u8, p, "paru-bin")) need_paru else need_yay)) continue;
            try setup(io, arena, "/home/b", &(U ++ .{ "git", "clone", "-q", try std.fmt.allocPrint(arena, "https://aur.archlinux.org/{s}.git", .{p}) }));
            try setup(io, arena, try std.fmt.allocPrint(arena, "/home/b/{s}", .{p}), &(U ++ .{ "makepkg", "-si", "--noconfirm" }));
        }
    }
    if (need_flatpak) {
        try setup(io, arena, null, &(U ++ .{ "flatpak", "remote-add", "--user", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo" }));
        try setup(io, arena, null, &(U ++ .{ "flatpak", "update", "--user", "--appstream" }));
        try setup(io, arena, null, &(U ++ .{ "flatpak", "install", "--user", "-y", "flathub", flatpak_app }));
        try setup(io, arena, null, &(U ++ .{ "flatpak", "uninstall", "--user", "-y", flatpak_app }));
    }
    if (need_aur) try setup(io, arena, null, &(U ++ .{ "mt", "refresh-aur-index" }));

    const out = try arena.alloc(Timing, sel.items.len + un_sel.items.len);
    const installs = out[0..sel.items.len];
    for (sel.items, installs) |c, *t| {
        const n: usize = if (c[2] == null) 5 else 3;
        const ms = try arena.alloc(f64, n);
        const kb = try arena.alloc(f64, n);
        const cpu = try arena.alloc(f64, n);
        var ok = true;
        if (c[2] == null) _ = try quiet(io, c[4]);
        for ([_]bool{ true, false }) |cold| {
            for (ms, kb, cpu) |*m, *k, *u| {
                if (c[2]) |p| _ = try quiet(io, &(U ++ .{ "mt", "-y", "uninstall", p }));
                if (cold) try wipe(io, c[3]);
                ok = try timed(io, c[4], m, k, u) and ok;
                if (c[2]) |p| ok = ok and try installed(io, arena, p);
            }
            if (cold) {
                t.* = .{ .group = c[0], .label = c[1], .ms = median(ms), .rssKb = median(kb), .cpuMs = median(cpu), .kind = if (c[2] == null) .cmd else .install };
            } else t.cachedMs = median(ms);
            if (c[2] == null) break;
        }
        t.ok = ok;
        if (ok) continue;
        if (c[2]) |p| _ = try quiet(io, &(U ++ .{ "mt", "-y", "uninstall", p }));
        const res = try std.process.run(arena, io, .{ .argv = c[4] });
        std.debug.print("bench: {s} failed\n{s}{s}\n", .{ c[1], res.stdout, res.stderr });
    }
    for (un_sel.items, out[sel.items.len..]) |c, *t| {
        const n = 3;
        const ms = try arena.alloc(f64, n);
        const kb = try arena.alloc(f64, n);
        const cpu = try arena.alloc(f64, n);
        var ok = true;
        for (ms, kb, cpu) |*m, *k, *u| {
            _ = try quiet(io, c[3]);
            ok = try timed(io, c[4], m, k, u) and ok;
            ok = ok and !(try installed(io, arena, c[2]));
        }
        t.* = .{ .group = c[0], .label = c[1], .ms = median(ms), .rssKb = median(kb), .cpuMs = median(cpu), .kind = .uninstall };
        t.ok = ok;
        if (!ok) std.debug.print("bench: {s} failed\n", .{c[1]});
    }
    return out;
}

const Wipe = enum { none, repo, aur, flatpak };

fn wipe(io: Io, what: Wipe) !void {
    switch (what) {
        .none => {},
        .repo => _ = try quiet(io, &.{ "sh", "-c", "rm -f /var/cache/pacman/pkg/tree-*" }),
        .aur => {
            for ([_][]const u8{ "/home/b/.cache/paru", "/home/b/.cache/yay", "/home/b/.cache/malta/aur", "/home/b/.cache/malta/pkg" }) |d| Io.Dir.cwd().deleteTree(io, d) catch {};
            _ = try quiet(io, &.{ "sh", "-c", "rm -f /var/cache/pacman/pkg/*" });
        },
        .flatpak => {
            const repo = "/home/b/.local/share/flatpak/repo";
            for ([_][]const u8{ "flathub:app/" ++ flatpak_app ++ "/x86_64/stable", "app/" ++ flatpak_app ++ "/x86_64/stable" }) |ref| _ = quiet(io, &(as_user ++ .{ "ostree", "--repo=" ++ repo, "refs", "--delete", ref })) catch {};
            _ = quiet(io, &(as_user ++ .{ "ostree", "--repo=" ++ repo, "prune", "--refs-only" })) catch {};
        },
    }
}

fn median(s: []f64) f64 {
    std.mem.sort(f64, s, {}, std.sort.asc(f64));
    return s[(s.len - 1) / 2];
}

fn quiet(io: Io, argv: []const []const u8) !std.posix.rusage {
    var child = try std.process.spawn(io, .{ .argv = argv, .stdout = .ignore, .stderr = .ignore, .request_resource_usage_statistics = true });
    _ = try child.wait(io);
    return child.resource_usage_statistics.rusage.?;
}

fn count(io: Io, arena: Allocator, argv: []const []const u8, comptime keep: enum { any, arrow, unindented, repo_line }) !u64 {
    const res = try std.process.run(arena, io, .{ .argv = argv });
    var n: u64 = 0;
    var it = std.mem.tokenizeScalar(u8, res.stdout, '\n');
    while (it.next()) |l| n += @intFromBool(switch (keep) {
        .any => true,
        .arrow => std.mem.find(u8, l, "->") != null,
        .unindented => l[0] != ' ',
        .repo_line => std.ascii.isLower(l[0]) and std.mem.findScalar(u8, l, '/') != null,
    });
    return n;
}

fn agrees(io: Io, arena: Allocator, a: []const u8, b: []const u8) !bool {
    const res = try std.process.run(arena, io, .{ .argv = &.{ "vercmp", a, b } });
    const want = std.fmt.parseInt(i8, std.mem.trim(u8, res.stdout, " \n"), 10) catch return false;
    return want == vercmp.vercmp(a, b);
}

const words = [_][]const u8{ "audio", "video", "lib", "python", "rust", "go", "qt", "gtk", "kde", "gnome", "font", "theme", "tool", "cli", "server", "client", "network", "crypto", "image", "codec", "data", "git", "docker", "kernel", "firmware", "shell", "editor", "browser", "game", "emulator", "sdk", "plugin", "daemon" };
const Pkg = struct { name: []const u8, version: []const u8, desc: []const u8, deps: []const u8 };

fn fixture(io: Io, arena: Allocator, db: []const u8) !void {
    std.debug.print("bench: generating {s}\n", .{db});
    var prng = std.Random.DefaultPrng.init(42);
    const r = prng.random();
    var all: std.ArrayList(Pkg) = .empty;
    try Io.Dir.cwd().createDirPath(io, try std.fmt.allocPrint(arena, "{s}/sync", .{db}));
    for ([_]struct { []const u8, usize, usize }{ .{ "core", 280, 0 }, .{ "extra", 14500, 1000 } }) |repo| {
        var tar: Io.Writer.Allocating = .init(arena);
        var tw: std.tar.Writer = .{ .underlying_writer = &tar.writer };
        for (repo[2]..repo[2] + repo[1]) |i| {
            const window = all.items[all.items.len -| 400..];
            var name: Io.Writer.Allocating = .init(arena);
            for (0..r.intRangeAtMost(usize, 1, 3)) |_| try name.writer.print("{s}-", .{words[r.uintLessThan(usize, words.len)]});
            try name.writer.print("{d}", .{i});
            const n = name.written();
            const ver = try std.fmt.allocPrint(arena, "{d}.{d}.{d}-{d}", .{ r.uintAtMost(u8, 30), r.uintAtMost(u8, 20), r.uintAtMost(u8, 9), r.intRangeAtMost(u8, 1, 4) });
            var deps: Io.Writer.Allocating = .init(arena);
            if (window.len > 0) for (0..r.uintAtMost(usize, 8)) |_| try deps.writer.print("{s}\n", .{window[r.uintLessThan(usize, window.len)].name});
            var desc: Io.Writer.Allocating = .init(arena);
            for (0..r.intRangeAtMost(usize, 4, 14)) |k| try desc.writer.print("{s}{s}", .{ if (k > 0) " " else "", words[r.uintLessThan(usize, words.len)] });
            desc.written()[0] = std.ascii.toUpper(desc.written()[0]);
            const other = if (window.len > 0) window[r.uintLessThan(usize, window.len)].name else n;
            var sig: [566]u8 = undefined;
            r.bytes(&sig);
            var sig64: [std.base64.standard.Encoder.calcSize(sig.len)]u8 = undefined;
            var sha: [32]u8 = undefined;
            std.crypto.hash.sha2.Sha256.hash(n, &sha, .{});
            var body: Io.Writer.Allocating = .init(arena);
            try body.writer.print("%FILENAME%\n{s}-{s}-x86_64.pkg.tar.zst\n\n%NAME%\n{s}\n\n%BASE%\n{s}\n\n%VERSION%\n{s}\n\n%DESC%\n{s}\n\n%CSIZE%\n{d}\n\n%ISIZE%\n{d}\n\n%SHA256SUM%\n{x}\n\n%PGPSIG%\n{s}\n\n%URL%\nhttps://example.org/{s}\n\n%LICENSE%\nMIT\n\n%ARCH%\nx86_64\n\n%BUILDDATE%\n{d}\n\n%PACKAGER%\nBench Packager <bench@example.org>\n\n", .{
                n,                                         ver,                                        n,    n,                                                ver, desc.written(),
                r.intRangeAtMost(u32, 10_000, 90_000_000), r.intRangeAtMost(u32, 30_000, 300_000_000), &sha, std.base64.standard.Encoder.encode(&sig64, &sig), n,   1_700_000_000 + i,
            });
            if (deps.written().len > 0) try body.writer.print("%DEPENDS%\n{s}\n", .{deps.written()});
            if (r.float(f32) < 0.3) try body.writer.print("%MAKEDEPENDS%\n{s}\n\n", .{other});
            if (r.float(f32) < 0.2) try body.writer.print("%OPTDEPENDS%\n{s}: optional support\n\n", .{other});
            if (r.float(f32) < 0.15) try body.writer.print("%PROVIDES%\n{s}-virtual-{d}\n\n", .{ n[0 .. std.mem.findScalar(u8, n, '-') orelse n.len], i });
            const entry = try std.fmt.allocPrint(arena, "{s}-{s}", .{ n, ver });
            try tw.writeDir(entry, .{ .mode = 0o755, .mtime = 1_700_000_000 });
            try tw.writeFileBytes(try std.fmt.allocPrint(arena, "{s}/desc", .{entry}), body.written(), .{ .mtime = 1_700_000_000 });
            try all.append(arena, .{ .name = n, .version = ver, .desc = desc.written(), .deps = deps.written() });
        }
        try tar.writer.splatByteAll(0, 1024);
        var gz: Io.Writer.Allocating = try .initCapacity(arena, 1 << 20);
        var window: [std.compress.flate.max_window_len]u8 = undefined;
        var z = try std.compress.flate.Compress.init(&gz.writer, &window, .gzip, .default);
        try z.writer.writeAll(tar.written());
        try z.finish();
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(arena, "{s}/sync/{s}.db", .{ db, repo[0] }), .data = gz.written() });
    }

    const order = try arena.alloc(usize, all.items.len);
    for (order, 0..) |*o, k| o.* = k;
    r.shuffle(usize, order);
    try Io.Dir.cwd().createDirPath(io, try std.fmt.allocPrint(arena, "{s}/local", .{db}));
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(arena, "{s}/local/ALPM_DB_VERSION", .{db}), .data = "9\n" });
    for (order[0..1400], 0..) |o, idx| {
        const p = all.items[o];
        const d = try std.fmt.allocPrint(arena, "{s}/local/{s}-{s}", .{ db, p.name, if (idx % 20 == 0) "0.0.1-1" else p.version });
        try Io.Dir.cwd().createDirPath(io, d);
        const desc = try std.fmt.allocPrint(arena, "%NAME%\n{s}\n\n%VERSION%\n{s}\n\n%BASE%\n{s}\n\n%DESC%\n{s}\n\n%URL%\nhttps://example.org/{s}\n\n%ARCH%\nx86_64\n\n%BUILDDATE%\n1700000000\n\n%INSTALLDATE%\n1700000000\n\n%PACKAGER%\nBench\n\n%SIZE%\n12345\n\n%LICENSE%\nMIT\n\n%VALIDATION%\npgp\n\n{s}{s}{s}{s}", .{
            p.name,                                      if (idx % 20 == 0) "0.0.1-1" else p.version, p.name, p.desc,                           p.name,
            if (idx % 3 == 0) "" else "%REASON%\n1\n\n", if (p.deps.len > 0) "%DEPENDS%\n" else "",   p.deps, if (p.deps.len > 0) "\n" else "",
        });
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(arena, "{s}/desc", .{d}), .data = desc });
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(arena, "{s}/files", .{d}), .data = try std.fmt.allocPrint(arena, "%FILES%\nusr/\nusr/bin/\nusr/bin/{s}\n\n", .{p.name}) });
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(arena, "{s}/mtree", .{d}), .data = "" });
    }
}

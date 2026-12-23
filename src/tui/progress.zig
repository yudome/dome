const std = @import("std");
const Io = std.Io;
const ctxmod = @import("../ctx.zig");
const Ctx = ctxmod.Ctx;
const ui = @import("../ui/mod.zig");
const eta = @import("../core/eta.zig");
const mirrors = @import("../core/mirrors.zig");
const screen = @import("screen.zig");
const bar = @import("primitives/bar.zig");
const spinner = @import("primitives/spinner.zig");

pub const Progress = struct {
    ctx: *const Ctx,
    title: []const u8,
    total: usize,
    done: usize = 0,
    label: []const u8 = "",
    log_path: []const u8 = "",
    live: bool = false,
    auto: bool = false,
    area: usize = 0,
    frame: usize = 0,
    dls: []Dl = &.{},
    log_off: u64 = 0,
    pkgs: []const u8 = "",
    pending: []const u8 = "",
    g_est: eta.Estimator = .{},
    g_got: u64 = 0,
    g_total: u64 = 0,
    anim: f64 = 0,
    manual_steps: bool = false,
    quiet: bool = false,

    pub fn begin(ctx: *const Ctx, title: []const u8, total: usize) Progress {
        var p: Progress = .{ .ctx = ctx, .title = title, .total = total };
        if (ctx.dry_run or !screen.screenAvailable(ctx)) return p;
        p.live = true;
        p.log_path = ctx.path("{s}/build.log", .{ctx.cache_dir}) catch "";
        Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir) catch {};
        Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = p.log_path, .data = "" }) catch {};
        return p;
    }

    pub fn end(self: *Progress) void {
        if (self.live) self.clearArea();
        self.live = false;
    }

    pub fn step(self: *Progress, comptime fmt: []const u8, args: anytype) void {
        self.label = std.fmt.allocPrint(self.ctx.arena, fmt, args) catch "";
        if (!self.live) {
            ui.info("[{d}/{d}] {s}", .{ self.done + 1, self.total, self.label });
            return;
        }
        self.draw() catch {};
    }

    pub fn note(self: *Progress, comptime fmt: []const u8, args: anytype) void {
        if (!self.live) return;
        self.label = std.fmt.allocPrint(self.ctx.arena, fmt, args) catch "";
        self.draw() catch {};
    }

    pub fn finishStep(self: *Progress) void {
        self.done += 1;
        if (self.live) self.draw() catch {};
    }

    pub fn fail(self: *Progress) void {
        if (!self.live) return;
        self.end();
        ui.err("{s} failed. Last lines of {s}:", .{ self.label, self.log_path });
        const log = Io.Dir.cwd().readFileAlloc(self.ctx.io, self.log_path, self.ctx.arena, .limited(64 << 20)) catch return;
        ui.writeStderrAll(tail(log, 25));
    }

    pub fn tick(self: *Progress) void {
        if (self.live) self.draw() catch {};
    }

    pub fn downloading(self: *Progress, dls: []Dl, fetching: usize) void {
        if (!self.live) return;
        self.g_est = .{};
        self.g_got = 0;
        self.g_total = 0;
        for (dls) |d| {
            self.g_total += d.size;
            self.g_got += @min(mirrors.bytesOnDisk(self.ctx.io, d.path), d.size);
        }
        if (fetching > 0)
            self.say("\x1b[34m▸\x1b[0m", "Downloading {d} package{s}...", .{ fetching, if (fetching == 1) "" else "s" })
        else
            self.say("\x1b[34m▸\x1b[0m", "{d} package{s} already downloaded", .{ dls.len, if (dls.len == 1) "" else "s" });
        self.dls = dls;
        self.draw() catch {};
    }

    pub fn downloaded(self: *Progress, ok: bool) void {
        if (!self.live) return;
        if (ok) {
            self.frame = std.math.maxInt(usize);
            self.draw() catch {};
            self.area = 0;
        } else self.clearArea();
        self.dls = &.{};
        self.g_est = .{};
        self.g_got = 0;
        self.g_total = 0;
        self.frame = 0;
    }

    pub fn runPacman(self: *Progress, argv: []const []const u8) !void {
        if (!self.live) return self.ctx.runIn(try self.ctx.rootArgv(argv), null);
        const a = try self.ctx.arena.alloc([]const u8, argv.len + 1);
        a[0] = argv[0];
        a[1] = "--noprogressbar";
        @memcpy(a[2..], argv[1..]);
        self.auto = true;
        defer self.auto = false;
        self.log_off = 0;
        self.pkgs = "";
        self.pending = "";
        self.total = 0;
        self.label = pacmanLabel(argv);
        try self.run(try self.ctx.rootArgv(a), null);
        self.scan();
        self.flush();
    }

    pub fn runQuiet(self: *Progress, argv: []const []const u8) !void {
        if (!self.live) return self.ctx.runIn(argv, null);
        self.auto = true;
        self.quiet = true;
        defer {
            self.auto = false;
            self.quiet = false;
        }
        self.log_off = 0;
        try self.run(argv, null);
    }

    pub fn run(self: *Progress, argv: []const []const u8, cwd: ?[]const u8) !void {
        if (!self.live) return self.ctx.runIn(argv, cwd);
        const io = self.ctx.io;
        const log = try Io.Dir.cwd().createFile(io, self.log_path, .{});
        defer log.close(io);
        log.writeStreamingAll(io, std.fmt.allocPrint(self.ctx.arena, "$ {s}\n", .{std.mem.join(self.ctx.arena, " ", argv) catch ""}) catch "") catch {};

        var child = std.process.spawn(io, .{
            .argv = argv,
            .cwd = if (cwd) |d| .{ .path = d } else .inherit,
            .stdin = .ignore,
            .stdout = .{ .file = log },
            .stderr = .{ .file = log },
        }) catch return error.SpawnFailed;

        var waiter: Waiter = .{ .io = io, .child = &child };
        const t = std.Thread.spawn(.{}, Waiter.work, .{&waiter}) catch {
            waiter.work();
            return if (waiter.code == 0) {} else error.CommandFailed;
        };
        while (!waiter.finished.load(.acquire)) {
            self.draw() catch {};
            Io.sleep(io, .fromMilliseconds(50), .awake) catch {};
        }
        t.join();
        if (waiter.code != 0) return error.CommandFailed;
    }

    fn clearArea(self: *Progress) void {
        if (self.area == 0) return;
        var b: [32]u8 = undefined;
        ui.writeStderrAll(std.fmt.bufPrint(&b, "\x1b[{d}A\r\x1b[J", .{self.area}) catch "");
        self.area = 0;
    }

    fn say(self: *Progress, glyph: []const u8, comptime fmt: []const u8, args: anytype) void {
        self.clearArea();
        var buf: [512]u8 = undefined;
        const s = std.fmt.bufPrint(&buf, fmt, args) catch return;
        var line: [600]u8 = undefined;
        ui.writeStderrAll(std.fmt.bufPrint(&line, "  {s} {s}\n", .{ glyph, s[0..@min(s.len, termWidth() -| 5)] }) catch return);
    }

    fn observe(self: *Progress, finished: bool) void {
        const now = Io.Timestamp.now(self.ctx.io, .awake).toMilliseconds();
        var got_sum: u64 = 0;
        for (self.dls) |*d| {
            if (d.announced) {
                got_sum += d.size;
                continue;
            }
            d.got = if (finished) d.size else @min(mirrors.bytesOnDisk(self.ctx.io, d.path), d.size);
            got_sum += d.got;
            if (finished or (d.size > 0 and d.got >= d.size)) {
                d.announced = true;
                var sb: [32]u8 = undefined;
                self.say("\x1b[32m✓\x1b[0m", "{s} {s}", .{ d.name, ui.size(&sb, d.size) });
                continue;
            }
            if (d.got > 0) {
                if (d.start == 0) d.start = now;
                const ms = now - d.start;
                if (ms > 0) d.rate = d.got * 1000 / @as(u64, @intCast(ms));
            }
            d.est.sample(d.got, now);
        }
        self.g_got = got_sum;
        self.g_est.sample(got_sum, now);
    }

    fn draw(self: *Progress) !void {
        if (!self.live) return;
        if (self.auto) {
            if (self.quiet) self.track() else self.scan();
        }
        const finished = self.frame == std.math.maxInt(usize);
        if (!finished) self.frame += 1;
        const glyph = if (finished) spinner.done else spinner.frame(self.frame);
        const width = termWidth() -| 1;
        var out: Io.Writer.Allocating = .init(self.ctx.gpa);
        defer out.deinit();
        const w = &out.writer;
        if (self.dls.len > 0) self.observe(finished);
        if (self.area > 0) try w.print("\x1b[{d}A", .{self.area});
        var rows: usize = 0;
        if (self.dls.len > 0) {
            var pad: usize = 0;
            for (self.dls) |d| pad = @max(pad, d.name.len);
            pad = @min(pad, width / 3);
            const bw = std.math.clamp(width -| (pad + 45), 4, 36);
            const header: usize = @intFromBool(!finished and self.g_total > 0);
            const label: usize = @intFromBool(self.label.len > 0 and (self.dls.len == 0 or self.auto));
            var slots = (ui.termHeight() -| 3) -| header -| label -| 1;
            var queued: usize = 0;
            if (header > 0) {
                var tb: [32]u8 = undefined;
                var eb: [16]u8 = undefined;
                const pct = @min(self.g_got * 100 / self.g_total, 100);
                try w.print("\r\x1b[2K  {s}\x1b[0m {d} package{s} \x1b[2m· {d}% · {s} · ETA ", .{
                    glyph, self.dls.len, if (self.dls.len == 1) "" else "s", pct, ui.size(&tb, self.g_total),
                });
                if (self.g_est.remaining(self.g_got, self.g_total)) |ms| {
                    try w.writeAll(eta.format(&eb, ms));
                } else if (self.g_got >= self.g_total) {
                    try w.writeAll("finishing");
                } else if (!self.g_est.moving) {
                    try w.print("~{s}", .{eta.format(&eb, eta.guess(self.g_total - self.g_got))});
                } else try w.writeAll("--");
                try w.writeAll("\x1b[0m\n");
                rows += 1;
            }
            for (self.dls) |*d| {
                if (d.announced) continue;
                if (slots == 0) {
                    queued += 1;
                    continue;
                }
                slots -= 1;
                const name = d.name[0..@min(d.name.len, pad)];
                try w.print("\r\x1b[2K  \x1b[34m{s}\x1b[0m {s}", .{ glyph, name });
                try w.splatByteAll(' ', pad - name.len + 1);
                const target = if (d.size == 0) 0 else @as(f64, @floatFromInt(d.got)) / @as(f64, @floatFromInt(d.size));
                try bar.draw(w, .{ .width = bw, .ratio = approach(&d.shown, target) });
                var a: [32]u8 = undefined;
                var b: [32]u8 = undefined;
                var r: [32]u8 = undefined;
                try w.print("\x1b[0m {d: >3}% \x1b[2m({s}/{s}", .{ if (d.size == 0) 0 else d.got * 100 / d.size, ui.size(&a, d.got), ui.size(&b, d.size) });
                if (d.rate > 0) try w.print(" | {s}/s", .{ui.size(&r, d.rate)});
                var e: [16]u8 = undefined;
                if (d.est.remaining(d.got, d.size)) |ms| try w.print(" | ETA {s}", .{eta.format(&e, ms)});
                try w.writeAll(")\x1b[0m\n");
                rows += 1;
            }
            if (queued > 0) {
                try w.print("\r\x1b[2K  \x1b[2m+{d} queued\x1b[0m\n", .{queued});
                rows += 1;
            }
        }
        if (self.label.len > 0 and (self.dls.len == 0 or self.auto)) {
            var sb: [24]u8 = undefined;
            const shown = @min(self.done, self.total);
            const count = if (self.total > 0) std.fmt.bufPrint(&sb, " {d}/{d}", .{ shown, self.total }) catch "" else "";
            const room = width -| (4 + count.len);
            const bar_w = if (self.total > 0 and room >= 16) std.math.clamp(room / 2, 6, 32) else 0;
            const label_room = @max(room -| (if (bar_w > 0) bar_w + 1 else 3), 1);
            const l = self.label[0..@min(self.label.len, label_room)];
            try w.print("\r\x1b[2K  \x1b[94m{s}\x1b[0m {c}{s}", .{ glyph, std.ascii.toUpper(l[0]), l[1..] });
            if (bar_w > 0) {
                try w.writeAll(" ");
                const target = @as(f64, @floatFromInt(shown)) / @as(f64, @floatFromInt(self.total));
                try bar.draw(w, .{ .width = bar_w, .ratio = approach(&self.anim, target) });
                try w.writeAll(count);
            } else try w.writeAll("...");
            try w.writeAll("\n");
            rows += 1;
        }
        try w.writeAll("\r\x1b[J");
        self.area = rows;
        ui.writeStderrAll(out.written());
    }

    fn scan(self: *Progress) void {
        var buf: [16 * 1024]u8 = undefined;
        const io = self.ctx.io;
        const f = Io.Dir.cwd().openFile(io, self.log_path, .{}) catch return;
        defer f.close(io);
        while (true) {
            const n = f.readPositionalAll(io, &buf, self.log_off) catch return;
            const chunk = buf[0..n];
            const last = std.mem.findScalarLast(u8, chunk, '\n') orelse {
                if (n < buf.len) return;
                self.log_off += n;
                continue;
            };
            var it = std.mem.splitScalar(u8, chunk[0..last], '\n');
            while (it.next()) |raw| self.parseLine(raw);
            self.log_off += last + 1;
            if (n < buf.len) return;
        }
    }

    fn track(self: *Progress) void {
        var buf: [16 * 1024]u8 = undefined;
        const io = self.ctx.io;
        const f = Io.Dir.cwd().openFile(io, self.log_path, .{}) catch return;
        defer f.close(io);
        while (true) {
            const n = f.readPositionalAll(io, &buf, self.log_off) catch return;
            if (n == 0) return;
            self.log_off += n;
            const l = lastLine(buf[0..n]);
            if (l.len > 0) self.label = self.ctx.arena.dupe(u8, l) catch return;
            if (n < buf.len) return;
        }
    }

    fn parseLine(self: *Progress, raw: []const u8) void {
        var l = std.mem.trimEnd(u8, if (std.mem.findScalarLast(u8, raw, '\r')) |i| raw[i + 1 ..] else raw, " \r");
        if (std.mem.startsWith(u8, l, "Packages (") or std.mem.startsWith(u8, l, "Package (")) {
            self.pkgs = self.ctx.arena.dupe(u8, l) catch "";
            const open = std.mem.findScalar(u8, l, '(') orelse return;
            const n = std.mem.trim(u8, std.mem.sliceTo(l[open + 1 ..], ')'), " ");
            self.total = std.fmt.parseInt(usize, n, 10) catch self.total;
            return;
        }
        for (phases) |ph| {
            if (std.mem.startsWith(u8, l, ph.line)) {
                self.label = ph.label;
                return;
            }
        }
        if (std.mem.startsWith(u8, l, "downloading ")) {
            const name = std.mem.trimEnd(u8, l["downloading ".len..], ". ");
            self.label = std.fmt.allocPrint(self.ctx.arena, "downloading {s}", .{name}) catch l;
            return;
        }
        if (counterOf(l)) |c| {
            l = c.rest;
            self.total = c.total;
            if (verbOf(l) == null) {
                if (l.len > 0) self.label = self.ctx.arena.dupe(u8, std.mem.trimEnd(u8, l, ". ")) catch l;
                return;
            }
        }
        if (std.mem.startsWith(u8, l, ":: Running post-transaction hooks")) {
            self.flush();
            self.label = "running hooks";
            return;
        }
        const v = verbOf(l) orelse return;
        self.flush();
        self.pending = self.ctx.arena.dupe(u8, std.mem.trimEnd(u8, l, ". ")) catch return;
        self.label = std.fmt.allocPrint(self.ctx.arena, "{s} {s}", .{ v.shown, self.pending[v.pacman.len..] }) catch self.pending;
    }

    fn flush(self: *Progress) void {
        if (self.pending.len == 0) return;
        defer self.pending = "";
        const v = verbOf(self.pending) orelse return;
        const name = self.pending[v.pacman.len..];
        const ver = if (std.mem.eql(u8, v.past, "uninstalled")) "" else versionOf(self.pkgs, name);
        if (!self.manual_steps) self.done += 1;
        self.say("\x1b[32m✓\x1b[0m", "{s}{s}{s} {s}", .{ name, if (ver.len > 0) " " else "", ver, v.past });
    }
};

pub const Dl = struct { name: []const u8, path: []const u8, size: u64, start: i64 = 0, rate: u64 = 0, est: eta.Estimator = .{}, shown: f64 = 0, got: u64 = 0, announced: bool = false };

fn pacmanLabel(argv: []const []const u8) []const u8 {
    var l: []const u8 = "working";
    for (argv) |x| {
        if (std.mem.startsWith(u8, x, "-Sy")) return "syncing repos";
        if (std.mem.startsWith(u8, x, "-U")) {
            l = "verifying packages";
        } else if (std.mem.startsWith(u8, x, "-S")) l = "installing packages";
    }
    return l;
}

const Phase = struct { line: []const u8, label: []const u8 };

const phases = [_]Phase{
    .{ .line = ":: Synchronizing package databases...", .label = "syncing repos" },
    .{ .line = ":: Starting full system upgrade...", .label = "starting full system upgrade" },
    .{ .line = ":: Retrieving packages...", .label = "downloading packages" },
    .{ .line = ":: Processing package changes...", .label = "processing package changes" },
    .{ .line = "checking keyring...", .label = "checking keyring" },
    .{ .line = "checking package integrity...", .label = "checking package integrity" },
    .{ .line = "loading package files...", .label = "loading package files" },
    .{ .line = "checking for file conflicts...", .label = "checking for file conflicts" },
    .{ .line = "checking available disk space...", .label = "checking available disk space" },
};

fn lastLine(s: []const u8) []const u8 {
    var out: []const u8 = "";
    var it = std.mem.splitAny(u8, s, "\n\r");
    while (it.next()) |raw| {
        const t = std.mem.trim(u8, raw, " \t");
        if (t.len > 0) out = t;
    }
    return out;
}

test pacmanLabel {
    try std.testing.expectEqualStrings("syncing repos", pacmanLabel(&.{ "pacman", "-Syu", "--noconfirm" }));
    try std.testing.expectEqualStrings("syncing repos", pacmanLabel(&.{ "pacman", "-Sy" }));
    try std.testing.expectEqualStrings("verifying packages", pacmanLabel(&.{ "pacman", "-U", "foo.pkg.tar.zst" }));
    try std.testing.expectEqualStrings("installing packages", pacmanLabel(&.{ "pacman", "-Su", "--noconfirm" }));
    try std.testing.expectEqualStrings("working", pacmanLabel(&.{ "pacman", "-Q" }));
}

test lastLine {
    try std.testing.expectEqualStrings("b", lastLine("a\nb\n"));
    try std.testing.expectEqualStrings("c", lastLine("a\n  \nc"));
    try std.testing.expectEqualStrings("x", lastLine("\r\nx\r \n"));
    try std.testing.expectEqualStrings("a", lastLine("a\r\n"));
    try std.testing.expectEqualStrings("", lastLine(" \n\r\t "));
}

test "parse line" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    var c: Ctx = undefined;
    c.arena = arena.allocator();
    var p: Progress = .{ .ctx = &c, .title = "", .total = 0 };

    p.parseLine("Packages (4) a-1 b-2 c-3 d-4");
    try std.testing.expectEqual(@as(usize, 4), p.total);
    try std.testing.expectEqualStrings("Packages (4) a-1 b-2 c-3 d-4", p.pkgs);

    p.parseLine(":: Retrieving packages...");
    try std.testing.expectEqualStrings("downloading packages", p.label);

    p.parseLine("downloading firefox-141.0-1-x86_64.pkg.tar.zst...");
    try std.testing.expectEqualStrings("downloading firefox-141.0-1-x86_64.pkg.tar.zst", p.label);
    try std.testing.expectEqualStrings("", p.pending);
    try std.testing.expectEqual(@as(usize, 0), p.done);

    p.parseLine("checking for file conflicts...");
    try std.testing.expectEqualStrings("checking for file conflicts", p.label);

    p.parseLine("(2/7) upgrading foo");
    try std.testing.expectEqual(@as(usize, 7), p.total);
    try std.testing.expectEqualStrings("upgrading foo", p.label);
}

fn approach(shown: *f64, target: f64) f64 {
    const d = target - shown.*;
    if (@abs(d) < 0.004) {
        shown.* = target;
        return target;
    }
    shown.* += d * 0.5;
    return shown.*;
}

test approach {
    var v: f64 = 0;
    try std.testing.expect(approach(&v, 1) > 0 and v < 1);
    var i: usize = 0;
    while (i < 20) : (i += 1) _ = approach(&v, 1);
    try std.testing.expectEqual(@as(f64, 1), v);
    try std.testing.expectEqual(@as(f64, 1), approach(&v, 1));
    try std.testing.expect(approach(&v, 0) < 1);
}

const Verb = struct { pacman: []const u8, shown: []const u8, past: []const u8 };

const verbs = [_]Verb{
    .{ .pacman = "installing ", .shown = "installing", .past = "installed" },
    .{ .pacman = "upgrading ", .shown = "upgrading", .past = "upgraded" },
    .{ .pacman = "reinstalling ", .shown = "reinstalling", .past = "reinstalled" },
    .{ .pacman = "downgrading ", .shown = "downgrading", .past = "downgraded" },
    .{ .pacman = "removing ", .shown = "uninstalling", .past = "uninstalled" },
};

const Counter = struct { current: usize, total: usize, rest: []const u8 };

fn counterOf(l: []const u8) ?Counter {
    if (l.len < 5 or l[0] != '(') return null;
    const close = std.mem.findScalar(u8, l, ')') orelse return null;
    const body = l[1..close];
    const slash = std.mem.findScalar(u8, body, '/') orelse return null;
    const current = std.fmt.parseInt(usize, std.mem.trim(u8, body[0..slash], " "), 10) catch return null;
    const total = std.fmt.parseInt(usize, std.mem.trim(u8, body[slash + 1 ..], " "), 10) catch return null;
    return .{ .current = current, .total = total, .rest = std.mem.trimStart(u8, l[close + 1 ..], " ") };
}

fn verbOf(l: []const u8) ?Verb {
    for (verbs) |v| if (std.mem.startsWith(u8, l, v.pacman) and l.len > v.pacman.len) return v;
    return null;
}

fn versionOf(pkgs: []const u8, name: []const u8) []const u8 {
    const close = std.mem.findScalar(u8, pkgs, ')') orelse return "";
    var it = std.mem.tokenizeScalar(u8, pkgs[close + 1 ..], ' ');
    while (it.next()) |t| {
        if (t.len <= name.len + 1 or !std.mem.startsWith(u8, t, name) or t[name.len] != '-') continue;
        const ver = t[name.len + 1 ..];
        if (std.mem.countScalar(u8, ver, '-') == 1) return ver;
    }
    return "";
}

test versionOf {
    const pkgs = "Packages (3) libfoo-bar-1.0-1  libfoo-2:3.1-2  hello-2.0-1";
    try std.testing.expectEqualStrings("2.0-1", versionOf(pkgs, "hello"));
    try std.testing.expectEqualStrings("2:3.1-2", versionOf(pkgs, "libfoo"));
    try std.testing.expectEqualStrings("1.0-1", versionOf(pkgs, "libfoo-bar"));
    try std.testing.expectEqualStrings("", versionOf(pkgs, "nope"));
    try std.testing.expectEqualStrings("", versionOf("", "hello"));
    try std.testing.expectEqualStrings("2.0-1", versionOf("Package (1) hello-2.0-1", "hello"));
    try std.testing.expectEqualStrings("uninstalled", verbOf("removing hello...").?.past);
    try std.testing.expect(verbOf("checking dependencies...") == null);
}

const Waiter = struct {
    io: Io,
    child: *std.process.Child,
    code: u8 = 255,
    finished: std.atomic.Value(bool) = .init(false),

    fn work(self: *Waiter) void {
        if (self.child.wait(self.io)) |term| self.code = ctxmod.exitCode(term) else |_| {}
        self.finished.store(true, .release);
    }
};

fn termWidth() usize {
    return ui.termWidth();
}

pub fn tail(s: []const u8, n: usize) []const u8 {
    var t = std.mem.trimEnd(u8, s, "\n\r ");
    var count: usize = 0;
    var i = t.len;
    while (i > 0) : (i -= 1) {
        if (t[i - 1] == '\n') {
            count += 1;
            if (count == n) break;
        }
    }
    t = t[i..];
    return t;
}

test counterOf {
    const c = counterOf("(3/7) installing firefox") orelse return error.TestUnexpectedResult;
    try std.testing.expectEqual(@as(usize, 3), c.current);
    try std.testing.expectEqual(@as(usize, 7), c.total);
    try std.testing.expectEqualStrings("installing firefox", c.rest);
    try std.testing.expectEqualStrings("installed", verbOf(c.rest).?.past);
    try std.testing.expectEqual(@as(usize, 2), counterOf("(2/133)  removing foo").?.current);
    try std.testing.expect(counterOf("checking dependencies...") == null);
    try std.testing.expect(counterOf("(1/2)") != null);
}

test tail {
    try std.testing.expectEqualStrings("b\nc", tail("a\nb\nc\n", 2));
    try std.testing.expectEqualStrings("a\nb\nc", tail("a\nb\nc", 5));
}

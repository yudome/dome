const std = @import("std");
const Io = std.Io;
const vaxis = @import("vaxis");
const ctxmod = @import("ctx.zig");
const Ctx = ctxmod.Ctx;
const ui = @import("ui.zig");

const Event = union(enum) {
    key_press: vaxis.Key,
    winsize: vaxis.Winsize,
};

pub fn available(ctx: *const Ctx) bool {
    return !ctx.yes and screenAvailable(ctx);
}

pub fn screenAvailable(ctx: *const Ctx) bool {
    if (ctx.dry_run or ctx.env.get("MALTA_NO_TUI") != null) return false;
    if (std.mem.eql(u8, ctx.env.get("TERM") orelse "dumb", "dumb")) return false;
    return ui.stdinIsInteractive() and ui.stdoutIsInteractive();
}

const Screen = struct {
    buf: [4096]u8 = undefined,
    tty: vaxis.Tty = undefined,
    vx: vaxis.Vaxis = undefined,
    loop: vaxis.Loop(Event) = undefined,
    gpa: std.mem.Allocator = undefined,

    fn open(self: *Screen, ctx: *const Ctx) !void {
        self.gpa = ctx.gpa;
        self.tty = try vaxis.Tty.init(ctx.io, &self.buf);
        errdefer self.tty.deinit();
        self.vx = try vaxis.init(ctx.io, ctx.gpa, @constCast(ctx.env), .{});
        self.loop = .init(ctx.io, &self.tty, &self.vx);
        try self.loop.start();
        try self.vx.enterAltScreen(self.tty.writer());
        try self.vx.queryTerminal(self.tty.writer(), .fromMilliseconds(250));
    }

    fn close(self: *Screen) void {
        self.loop.stop();
        self.vx.deinit(self.gpa, self.tty.writer());
        self.tty.deinit();
    }

    fn handle(self: *Screen, ev: Event) !void {
        if (ev == .winsize) try self.vx.resize(self.gpa, self.tty.writer(), ev.winsize);
    }

    fn render(self: *Screen) !void {
        try self.vx.render(self.tty.writer());
    }
};

const accent: vaxis.Style = .{ .fg = .{ .index = 4 }, .bold = true };
const faint: vaxis.Style = .{ .dim = true };

fn text(win: vaxis.Window, row: u16, col: u16, s: []const u8, style: vaxis.Style) u16 {
    const r = win.printSegment(.{ .text = s, .style = style }, .{ .row_offset = row, .col_offset = col, .wrap = .none });
    return r.col;
}

pub const Item = struct {
    label: []const u8,
    tag: []const u8 = "",
    detail: []const u8 = "",
    on: bool = false,
};

pub const Answer = enum { confirmed, cancelled };

pub fn pick(ctx: *const Ctx, title: []const u8, action: []const u8, items: []Item) !Answer {
    var s: Screen = .{};
    try s.open(ctx);
    defer s.close();

    var cursor: usize = 0;
    var top: usize = 0;
    while (true) {
        const win = s.vx.window();
        win.clear();
        win.hideCursor();
        if (win.height < 4 or win.width < 20) {
            try s.render();
            const ev = try s.loop.nextEvent();
            try s.handle(ev);
            if (ev == .key_press and (ev.key_press.matches('c', .{ .ctrl = true }) or ev.key_press.matches('q', .{}))) return null;
            continue;
        }
        const h: usize = win.height;
        const list_h = if (h > 4) h - 4 else 1;
        if (cursor < top) top = cursor;
        if (cursor >= top + list_h) top = cursor + 1 - list_h;

        const c = text(win, 0, 1, title, accent);
        if (multi) {
            var chosen: usize = 0;
            for (items) |it| chosen += @intFromBool(it.on);
            var head_buf: [128]u8 = undefined;
            const head = std.fmt.bufPrint(&head_buf, "  {d} of {d} selected", .{ chosen, items.len }) catch "";
            _ = text(win, 0, c, head, faint);
        }

        var row: u16 = 2;
        var i = top;
        while (i < items.len and row < h - 2) : ({
            i += 1;
            row += 1;
        }) {
            const it = items[i];
            const sel = i == cursor;
            const base: vaxis.Style = if (sel) .{ .reverse = true } else .{};
            if (sel) win.child(.{ .y_off = row, .height = 1 }).fill(.{ .style = base });
            var col = text(win, row, 1, if (multi) (if (it.on) "[x] " else "[ ] ") else "", base);
            if (it.tag.len > 0) {
                var st = base;
                st.fg = .{ .index = ui.sourceStyle(it.tag).ansi() };
                col = text(win, row, col, it.tag, st);
                col = text(win, row, col, " ", base);
            }
            var lb = base;
            lb.bold = true;
            col = text(win, row, col, it.label, lb);
            if (it.detail.len > 0) {
                var dt = base;
                dt.dim = !sel;
                col = text(win, row, col, "  ", base);
                _ = text(win, row, col, it.detail, dt);
            }
        }
        var help_buf: [160]u8 = undefined;
        const help = if (multi)
            std.fmt.bufPrint(&help_buf, "space select · a all · enter {s} · q cancel", .{action}) catch ""
        else
            "j/k move · enter open · q quit";
        _ = text(win, @intCast(h - 1), 1, help, faint);
        try s.render();

        const ev = try s.loop.nextEvent();
        try s.handle(ev);
        if (ev != .key_press) continue;
        const k = ev.key_press;
        const page = @max(list_h, 1);
        if (k.matches('c', .{ .ctrl = true }) or k.matches('q', .{}) or k.matches(vaxis.Key.escape, .{})) {
            return null;
        } else if (k.matches(vaxis.Key.enter, .{})) {
            return cursor;
        } else if (k.matches(vaxis.Key.down, .{}) or k.matches('j', .{})) {
            if (cursor + 1 < items.len) cursor += 1;
        } else if (k.matches(vaxis.Key.up, .{}) or k.matches('k', .{})) {
            cursor -|= 1;
        } else if (k.matches(vaxis.Key.page_down, .{})) {
            cursor = @min(cursor + page, items.len -| 1);
        } else if (k.matches(vaxis.Key.page_up, .{})) {
            cursor -|= page;
        } else if (k.matches(vaxis.Key.home, .{}) or k.matches('g', .{})) {
            cursor = 0;
        } else if (k.matches(vaxis.Key.end, .{}) or k.matches('G', .{})) {
            cursor = items.len -| 1;
        } else if (multi and k.matches(vaxis.Key.space, .{})) {
            if (items.len > 0) items[cursor].on = !items[cursor].on;
            if (cursor + 1 < items.len) cursor += 1;
        } else if (multi and k.matches('a', .{})) {
            var all = true;
            for (items) |it| all = all and it.on;
            for (items) |*it| it.on = !all;
        }
    }
}

pub const Progress = struct {
    ctx: *const Ctx,
    title: []const u8,
    total: usize,
    done: usize = 0,
    label: []const u8 = "",
    log_path: []const u8 = "",
    screen: ?*Screen = null,
    auto: bool = false,

    pub fn begin(ctx: *const Ctx, title: []const u8, total: usize) Progress {
        var p: Progress = .{ .ctx = ctx, .title = title, .total = total };
        if (!screenAvailable(ctx)) return p;
        const s = ctx.arena.create(Screen) catch return p;
        s.* = .{};
        s.open(ctx) catch return p;
        p.screen = s;
        p.log_path = ctx.path("{s}/build.log", .{ctx.cache_dir}) catch "";
        Io.Dir.cwd().createDirPath(ctx.io, ctx.cache_dir) catch {};
        Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = p.log_path, .data = "" }) catch {};
        return p;
    }

    pub fn end(self: *Progress) void {
        if (self.screen) |s| s.close();
        self.screen = null;
    }

    pub fn step(self: *Progress, comptime fmt: []const u8, args: anytype) void {
        self.label = std.fmt.allocPrint(self.ctx.arena, fmt, args) catch "";
        if (self.screen == null) {
            ui.info("[{d}/{d}] {s}", .{ self.done + 1, self.total, self.label });
            return;
        }
        self.draw() catch {};
    }

    pub fn note(self: *Progress, comptime fmt: []const u8, args: anytype) void {
        if (self.screen == null) return;
        self.label = std.fmt.allocPrint(self.ctx.arena, fmt, args) catch "";
        self.draw() catch {};
    }

    pub fn finishStep(self: *Progress) void {
        self.done += 1;
        if (self.screen != null) self.draw() catch {};
    }

    pub fn fail(self: *Progress) void {
        if (self.screen == null) return;
        self.end();
        ui.err("{s} failed. Last lines of {s}:", .{ self.label, self.log_path });
        const log = Io.Dir.cwd().readFileAlloc(self.ctx.io, self.log_path, self.ctx.arena, .limited(64 << 20)) catch return;
        ui.writeStderrAll(tail(log, 25));
    }

    pub fn tick(self: *Progress) void {
        if (self.screen != null) self.draw() catch {};
    }

    pub fn runPacman(self: *Progress, argv: []const []const u8) !void {
        if (self.screen == null) return self.ctx.runIn(try self.ctx.rootArgv(argv), null);
        const a = try self.ctx.arena.alloc([]const u8, argv.len + 1);
        a[0] = argv[0];
        a[1] = "--noprogressbar";
        @memcpy(a[2..], argv[1..]);
        self.done = 0;
        self.total = 0;
        self.auto = true;
        defer self.auto = false;
        try self.run(try self.ctx.rootArgv(a), null);
    }

    pub fn run(self: *Progress, argv: []const []const u8, cwd: ?[]const u8) !void {
        const s = self.screen orelse return self.ctx.runIn(argv, cwd);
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
            while (try s.loop.tryEvent()) |ev| {
                try s.handle(ev);
                if (ev == .key_press and ev.key_press.matches('c', .{ .ctrl = true })) {
                    if (child.id) |pid| std.posix.kill(pid, std.posix.SIG.INT) catch {};
                }
            }
            self.draw() catch {};
            Io.sleep(io, .fromMilliseconds(80), .awake) catch {};
        }
        t.join();
        if (waiter.code != 0) return error.CommandFailed;
    }

    fn draw(self: *Progress) !void {
        const s = self.screen orelse return;
        if (self.auto) self.scan();
        const win = s.vx.window();
        win.clear();
        win.hideCursor();
        if (win.height < 6 or win.width < 20) return s.render();
        _ = text(win, 0, 1, self.title, accent);

        const w: usize = if (win.width > 30) @min(win.width - 20, 60) else 10;
        const filled = if (self.total == 0) 0 else w * @min(self.done, self.total) / self.total;
        var bar: std.ArrayList(u8) = .empty;
        for (0..w) |i| bar.appendSlice(self.ctx.arena, if (i < filled) "█" else "░") catch {};
        const col = text(win, 2, 1, bar.items, .{ .fg = .{ .index = 2 } });
        if (self.total > 0) {
            var cnt_buf: [64]u8 = undefined;
            _ = text(win, 2, col + 1, std.fmt.bufPrint(&cnt_buf, "{d} of {d}", .{ @min(self.done, self.total), self.total }) catch "", .{});
        }
        _ = text(win, 3, 1, "▸ ", accent);
        _ = text(win, 3, 3, self.label, .{ .bold = true });

        if (win.height > 7) {
            const room: usize = win.height - 7;
            var log_buf: [16 * 1024]u8 = undefined;
            const log = readTail(self.ctx, self.log_path, &log_buf);
            const lines = tail(log, room);
            var it = std.mem.splitScalar(u8, lines, '\n');
            var row: u16 = 5;
            var clean_buf: [16 * 1024]u8 = undefined;
            var used: usize = 0;
            while (it.next()) |l| : (row += 1) {
                if (row >= win.height - 1) break;
                const c = clean(clean_buf[used..], l);
                used += c.len;
                _ = text(win, row, 3, c, faint);
            }
        }
        _ = text(win, win.height - 1, 1, "ctrl-c stop", faint);
        try s.render();
    }

    fn scan(self: *Progress) void {
        var buf: [16 * 1024]u8 = undefined;
        const r = parsePacman(readTail(self.ctx, self.log_path, &buf));
        if (r.total > 0) self.total = r.total;
        self.done = if (self.total > 0) @min(r.done, self.total) else r.done;
        if (r.label.len > 0 and !std.mem.eql(u8, r.label, self.label)) self.label = self.ctx.arena.dupe(u8, r.label) catch self.label;
    }
};

const Parsed = struct { total: usize = 0, done: usize = 0, label: []const u8 = "" };

fn parsePacman(log: []const u8) Parsed {
    var r: Parsed = .{};
    var it = std.mem.splitScalar(u8, log, '\n');
    while (it.next()) |raw| {
        const l = std.mem.trimEnd(u8, if (std.mem.findScalarLast(u8, raw, '\r')) |i| raw[i + 1 ..] else raw, " \r");
        if (std.mem.startsWith(u8, l, "Packages (")) {
            if (std.mem.findScalar(u8, l, ')')) |close| r.total = std.fmt.parseInt(usize, l["Packages (".len..close], 10) catch r.total;
            continue;
        }
        if (!isPkgLine(l)) continue;
        r.done += 1;
        r.label = std.mem.trimEnd(u8, if (std.mem.endsWith(u8, l, "...")) l[0 .. l.len - 3] else l, " ");
    }
    return r;
}

test parsePacman {
    const install_log =
        \\$ sudo pacman -U --noprogressbar --needed --noconfirm hello.pkg.tar.zst
        \\checking dependencies...
        \\resolving dependencies...
        \\looking for conflicting packages...
        \\
        \\Packages (2) libdep-1.0-1  hello-2.0-1
        \\
        \\Total Installed Size:  0.20 MiB
        \\
        \\:: Proceed with installation? [Y/n]
        \\:: Processing package changes...
        \\installing libdep...
        \\installing hello...
        \\:: Running post-transaction hooks...
        \\(1/2) Arming ConditionNeedsUpdate...
        \\(2/2) Reloading system bus configuration...
    ;
    const r = parsePacman(install_log);
    try std.testing.expectEqual(@as(usize, 2), r.total);
    try std.testing.expectEqual(@as(usize, 2), r.done);
    try std.testing.expectEqualStrings("installing hello", r.label);

    const remove_log =
        \\Packages (1) hello-2.0-1
        \\
        \\:: Processing package changes...
        \\removing hello...
    ;
    const q = parsePacman(remove_log);
    try std.testing.expectEqual(@as(usize, 1), q.total);
    try std.testing.expectEqual(@as(usize, 1), q.done);
    try std.testing.expectEqualStrings("removing hello", q.label);
    try std.testing.expectEqual(@as(usize, 0), parsePacman("").done);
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

fn readTail(ctx: *const Ctx, path: []const u8, buf: []u8) []const u8 {
    const io = ctx.io;
    const f = Io.Dir.cwd().openFile(io, path, .{}) catch return "";
    defer f.close(io);
    const size = (f.stat(io) catch return "").size;
    const start = size -| buf.len;
    const n = f.readPositionalAll(io, buf[0..@intCast(size - start)], start) catch return "";
    return buf[0..n];
}

fn isPkgLine(l: []const u8) bool {
    const verbs = [_][]const u8{ "installing ", "upgrading ", "reinstalling ", "downgrading ", "removing " };
    for (verbs) |v| if (std.mem.startsWith(u8, l, v)) return true;
    return false;
}

fn clean(buf: []u8, line: []const u8) []const u8 {
    const l = if (std.mem.findScalarLast(u8, std.mem.trimEnd(u8, line, "\r"), '\r')) |i| line[i + 1 ..] else line;
    var n: usize = 0;
    var i: usize = 0;
    while (i < l.len) : (i += 1) {
        const c = l[i];
        if (c == 0x1b) {
            i += 1;
            if (i < l.len and l[i] == '[') {
                i += 1;
                while (i < l.len and (l[i] < 0x40 or l[i] > 0x7e)) i += 1;
            }
            continue;
        }
        if (c < 0x20 and c != '\t') continue;
        if (n == buf.len) break;
        buf[n] = c;
        n += 1;
    }
    return buf[0..n];
}

test clean {
    var buf: [64]u8 = undefined;
    try std.testing.expectEqualStrings("ok done", clean(&buf, "\x1b[1;32mok\x1b[0m done"));
    try std.testing.expectEqualStrings("100%", clean(&buf, " 10%\r 50%\r100%"));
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

test tail {
    try std.testing.expectEqualStrings("b\nc", tail("a\nb\nc\n", 2));
    try std.testing.expectEqualStrings("a\nb\nc", tail("a\nb\nc", 5));
}

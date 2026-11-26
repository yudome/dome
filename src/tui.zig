const std = @import("std");
const Io = std.Io;
const vaxis = @import("vaxis");
const ctxmod = @import("ctx.zig");
const Ctx = ctxmod.Ctx;
const ui = @import("ui.zig");
const eta = @import("core/eta.zig");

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
        try self.loop.installResizeHandler();
        errdefer self.loop.uninstallResizeHandler();
        try self.loop.start();
        try self.vx.enterAltScreen(self.tty.writer());
        try self.vx.queryTerminal(self.tty.writer(), .fromMilliseconds(250));
    }

    fn close(self: *Screen) void {
        self.loop.uninstallResizeHandler();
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

pub const Session = struct {
    s: Screen,
    ctx: *const Ctx,
    live: bool = false,

    pub fn open(self: *Session, ctx: *const Ctx) !void {
        self.* = .{ .s = .{}, .ctx = ctx };
        try self.s.open(ctx);
        self.live = true;
    }

    pub fn close(self: *Session) void {
        if (!self.live) return;
        self.live = false;
        self.s.close();
    }

    pub fn pick(self: *Session, title: []const u8, action: []const u8, items: []Item) !Answer {
        return if (try select(&self.s, title, action, items, true) != null) .confirmed else .cancelled;
    }

    pub fn paint(self: *Session, b: *Browser) !void {
        try b.draw(&self.s);
    }

    pub fn browse(self: *Session, b: *Browser) !Action {
        const gpa = self.s.gpa;
        var idle: ?usize = null;
        while (true) {
            try b.draw(&self.s);
            const ev = if (idle) |*n| blk: {
                if (try self.s.loop.tryEvent()) |e| break :blk e;
                Io.sleep(self.ctx.io, .fromMilliseconds(30), .awake) catch {};
                n.* += 1;
                if (n.* < 8) continue;
                idle = null;
                if (b.tabs[b.tab].remote) return .{ .query = std.mem.trim(u8, b.query.items, " ") };
                continue;
            } else try self.s.loop.nextEvent();
            try self.s.handle(ev);
            if (ev != .key_press) continue;
            const k = ev.key_press;
            const t = &b.tabs[b.tab];
            const n = b.view.items.len;
            if (k.matches('c', .{ .ctrl = true })) return .quit;
            b.status = "";
            if (k.matches(vaxis.Key.tab, .{})) {
                setTab(b, (b.tab + 1) % b.tabs.len);
            } else if (k.matches(vaxis.Key.tab, .{ .shift = true })) {
                setTab(b, (b.tab + b.tabs.len - 1) % b.tabs.len);
            } else if (k.matches(vaxis.Key.down, .{})) {
                if (t.cursor + 1 < n) t.cursor += 1;
            } else if (k.matches(vaxis.Key.up, .{})) {
                t.cursor -|= 1;
            } else if (k.matches(vaxis.Key.page_down, .{})) {
                t.cursor = @min(t.cursor + self.pageSize(), n -| 1);
            } else if (k.matches(vaxis.Key.page_up, .{})) {
                t.cursor -|= self.pageSize();
            } else if (b.typing) {
                if (k.matches(vaxis.Key.escape, .{})) {
                    b.typing = false;
                    if (!t.remote) b.query.clearRetainingCapacity();
                } else if (k.matches(vaxis.Key.enter, .{})) {
                    b.typing = false;
                    if (t.remote and idle != null) {
                        idle = null;
                        return .{ .query = std.mem.trim(u8, b.query.items, " ") };
                    }
                } else if (k.matches(vaxis.Key.backspace, .{})) {
                    if (b.query.items.len > 0) _ = b.query.pop();
                    t.cursor = 0;
                    if (t.remote) idle = 0;
                } else if (!(k.mods.ctrl or k.mods.alt or k.mods.super)) {
                    if (k.text) |txt| for (txt) |ch| {
                        if (ch >= 0x20 and ch < 0x7f and b.query.items.len < 96) try b.query.append(gpa, ch);
                    };
                    t.cursor = 0;
                    if (t.remote) idle = 0;
                }
            } else if (k.matches('q', .{})) {
                return .quit;
            } else if (k.matches(vaxis.Key.escape, .{})) {
                if (b.query.items.len == 0) return .quit;
                b.query.clearRetainingCapacity();
            } else if (k.matches('/', .{})) {
                b.typing = true;
            } else if (k.matches(vaxis.Key.right, .{}) or k.matches('l', .{})) {
                setTab(b, (b.tab + 1) % b.tabs.len);
            } else if (k.matches(vaxis.Key.left, .{}) or k.matches('h', .{})) {
                setTab(b, (b.tab + b.tabs.len - 1) % b.tabs.len);
            } else if (k.text != null and k.text.?.len == 1 and k.text.?[0] >= '1' and k.text.?[0] < '1' + b.tabs.len) {
                setTab(b, k.text.?[0] - '1');
            } else if (k.matches('j', .{})) {
                if (t.cursor + 1 < n) t.cursor += 1;
            } else if (k.matches('k', .{})) {
                t.cursor -|= 1;
            } else if (k.matches(vaxis.Key.home, .{}) or k.matches('g', .{})) {
                t.cursor = 0;
            } else if (k.matches(vaxis.Key.end, .{}) or k.matches('G', .{})) {
                t.cursor = n -| 1;
            } else if (k.matches(vaxis.Key.space, .{})) {
                if (n > 0) {
                    const it = &t.items[b.view.items[t.cursor]];
                    it.on = !it.on;
                    if (t.cursor + 1 < n) t.cursor += 1;
                }
            } else if (k.matches('a', .{})) {
                var all = true;
                for (b.view.items) |i| all = all and t.items[i].on;
                for (b.view.items) |i| t.items[i].on = !all;
            } else if (k.matches(vaxis.Key.enter, .{})) {
                if (n == 0) {
                    if (t.remote) b.typing = true;
                    continue;
                }
                if (Browser.selected(t) == 0) t.items[b.view.items[t.cursor]].on = true;
                return .{ .act = b.tab };
            }
        }
    }

    fn pageSize(self: *Session) usize {
        return @max(@as(usize, self.s.vx.window().height) -| 4, 1);
    }
};

pub const Tab = struct {
    name: []const u8,
    action: []const u8,
    empty: []const u8,
    remote: bool = false,
    items: []Item = &.{},
    cursor: usize = 0,
    top: usize = 0,
};

pub const Action = union(enum) { quit, query: []const u8, act: usize };

pub const Browser = struct {
    tabs: []Tab,
    tab: usize = 0,
    query: std.ArrayList(u8) = .empty,
    typing: bool = false,
    status: []const u8 = "",
    view: std.ArrayList(usize) = .empty,

    fn filter(b: *Browser, gpa: std.mem.Allocator) !void {
        const t = &b.tabs[b.tab];
        b.view.clearRetainingCapacity();
        const q = std.mem.trim(u8, b.query.items, " ");
        for (t.items, 0..) |it, i| {
            if (t.remote or q.len == 0 or std.ascii.findIgnoreCase(it.label, q) != null or std.ascii.findIgnoreCase(it.detail, q) != null)
                try b.view.append(gpa, i);
        }
        if (t.cursor >= b.view.items.len) t.cursor = b.view.items.len -| 1;
    }

    fn selected(t: *const Tab) usize {
        var n: usize = 0;
        for (t.items) |it| n += @intFromBool(it.on);
        return n;
    }

    fn draw(b: *Browser, s: *Screen) !void {
        const gpa = s.gpa;
        try b.filter(gpa);
        const win = s.vx.window();
        win.clear();
        win.hideCursor();
        const w = win.width;
        const h = win.height;
        if (w < 24 or h < 7) {
            _ = text(win, 0, 0, "window too small", faint);
            return s.render();
        }
        const t = &b.tabs[b.tab];

        var col = text(win, 0, 1, "malta", accent);
        col += 2;
        var tab_buf: [64]u8 = undefined;
        const level: u8 = blk: {
            for ([_]u8{ 0, 1, 2 }) |lv| {
                var need: usize = col;
                for (b.tabs) |tb| need += tabLabel(&tab_buf, tb, lv).len + 3;
                if (need <= w) break :blk lv;
            }
            break :blk 2;
        };
        var label_bufs: [8][64]u8 = undefined;
        for (b.tabs, 0..) |tb, i| {
            const on = i == b.tab;
            const st: vaxis.Style = if (on) .{ .fg = .{ .index = 4 }, .reverse = true, .bold = true } else faint;
            col = text(win, 0, col, " ", st);
            col = text(win, 0, col, tabLabel(&label_bufs[i % 8], tb, level), st);
            col = text(win, 0, col, " ", st);
            col += 1;
        }

        col = text(win, 1, 1, if (t.remote) "search " else "filter ", if (b.typing) accent else faint);
        col = text(win, 1, col, "› ", accent);
        if (b.query.items.len == 0 and !b.typing) {
            _ = text(win, 1, col, if (t.remote) "press / and type a package name" else "press / to filter", faint);
        } else {
            const bar = win.child(.{ .x_off = col, .y_off = 1, .width = w -| col -| 1, .height = 1 });
            const qw = bar.gwidth(b.query.items);
            const start: usize = if (qw + 1 > bar.width) b.query.items.len - (bar.width -| 1) else 0;
            const end = text(bar, 0, 0, b.query.items[@min(start, b.query.items.len)..], .{});
            if (b.typing) win.showCursor(col + end, 1);
        }
        var rule: std.ArrayList(u8) = .empty;
        defer rule.deinit(gpa);
        for (0..w) |_| try rule.appendSlice(gpa, "─");
        _ = text(win, 2, 0, rule.items, faint);

        const list_top: u16 = 3;
        const list_h: usize = h - list_top - 1;
        const view = b.view.items;
        if (t.cursor < t.top) t.top = t.cursor;
        if (t.cursor >= t.top + list_h) t.top = t.cursor + 1 - list_h;
        if (t.top + list_h > view.len) t.top = view.len -| list_h;

        if (view.len == 0) {
            const msg = if (t.items.len == 0) t.empty else "nothing matches the filter";
            _ = text(win, list_top + 1, 3, msg, faint);
        }

        var name_w: u16 = 0;
        var tag_w: u16 = 0;
        for (view) |i| {
            name_w = @max(name_w, win.gwidth(t.items[i].label));
            tag_w = @max(tag_w, win.gwidth(t.items[i].tag));
        }
        const room: u16 = w -| 6;
        const show_tag = w >= 48 and tag_w > 0;
        const show_detail = w >= 40;
        name_w = if (show_detail) @min(name_w, @max(room * 2 / 5, 12)) else room;
        if (show_tag) tag_w = @min(tag_w, 16);

        for (view[t.top..@min(view.len, t.top + list_h)], 0..) |idx, r| {
            const it = t.items[idx];
            const row: u16 = list_top + @as(u16, @intCast(r));
            const sel = t.top + r == t.cursor;
            const base: vaxis.Style = if (sel) .{ .reverse = true } else .{};
            const line = win.child(.{ .y_off = row, .height = 1 });
            if (sel) line.fill(.{ .style = base });
            var c = text(line, 0, 1, if (it.on) "● " else "○ ", if (it.on) .{ .fg = .{ .index = 2 }, .reverse = sel } else base);
            var lb = base;
            lb.bold = true;
            _ = text(line.child(.{ .x_off = c, .width = name_w }), 0, 0, it.label, lb);
            c += name_w + 2;
            if (show_tag) {
                var st = base;
                st.fg = .{ .index = ui.sourceStyle(it.tag).ansi() };
                _ = text(line.child(.{ .x_off = c, .width = tag_w }), 0, 0, it.tag, st);
                c += tag_w + 2;
            }
            if (show_detail and c < w) {
                var dt = base;
                dt.dim = !sel;
                _ = text(line.child(.{ .x_off = c, .width = w - c - 1 }), 0, 0, it.detail, dt);
            }
        }

        var foot_buf: [256]u8 = undefined;
        var pos_buf: [64]u8 = undefined;
        const n_sel = selected(t);
        const pos = if (n_sel > 0)
            std.fmt.bufPrint(&pos_buf, "{d} selected · {d}/{d}", .{ n_sel, @min(t.cursor + 1, view.len), view.len }) catch ""
        else
            std.fmt.bufPrint(&pos_buf, "{d}/{d}", .{ @min(t.cursor + 1, view.len), view.len }) catch "";
        const pos_w: u16 = @intCast(pos.len + 1);
        const left = if (b.status.len > 0) b.status else help(&foot_buf, b, t, w -| pos_w -| 3);
        _ = text(win.child(.{ .x_off = 1, .y_off = h - 1, .width = w -| pos_w -| 2, .height = 1 }), 0, 0, left, if (b.status.len > 0) .{ .fg = .{ .index = 3 } } else faint);
        if (w > pos_w + 20) _ = text(win, h - 1, w - pos_w, pos, faint);
        try s.render();
    }

    fn help(buf: []u8, b: *const Browser, t: *const Tab, room: usize) []const u8 {
        if (b.typing) return if (t.remote) "enter search · esc back" else "enter done · esc clear";
        const opts = [_][]const u8{
            "↑↓ move · space select · a all · enter {s} · / {s} · tab switch · q quit",
            "space select · enter {s} · / {s} · tab switch · q quit",
            "enter {s} · / {s} · q quit",
        };
        const what = if (t.remote) "search" else "filter";
        inline for (opts) |o| {
            const s = std.fmt.bufPrint(buf, o, .{ t.action, what }) catch "";
            if (std.unicode.utf8CountCodepoints(s) catch s.len <= room) return s;
        }
        return std.fmt.bufPrint(buf, "enter {s} · q quit", .{t.action}) catch "";
    }

    fn tabLabel(buf: []u8, t: Tab, level: u8) []const u8 {
        return switch (level) {
            0 => if (t.remote and t.items.len == 0) t.name else std.fmt.bufPrint(buf, "{s} {d}", .{ t.name, t.items.len }) catch t.name,
            1 => t.name,
            else => t.name[0..@min(t.name.len, 3)],
        };
    }
};

fn setTab(b: *Browser, i: usize) void {
    b.tab = i;
    b.status = "";
}

pub fn pick(ctx: *const Ctx, title: []const u8, action: []const u8, items: []Item) !Answer {
    var s: Session = undefined;
    try s.open(ctx);
    defer s.close();
    return s.pick(title, action, items);
}

fn select(s: *Screen, title: []const u8, action: []const u8, items: []Item, multi: bool) !?usize {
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

    pub fn begin(ctx: *const Ctx, title: []const u8, total: usize) Progress {
        var p: Progress = .{ .ctx = ctx, .title = title, .total = total };
        if (!screenAvailable(ctx)) return p;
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
            self.g_got += @min(fileSize(self.ctx, d.path), d.size);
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
        self.label = "preparing";
        for (argv) |x| if (std.mem.eql(u8, x, "-U") or std.mem.eql(u8, x, "-S")) {
            self.label = "verifying packages";
        };
        try self.run(try self.ctx.rootArgv(a), null);
        self.scan();
        self.flush();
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
            Io.sleep(io, .fromMilliseconds(80), .awake) catch {};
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

    fn draw(self: *Progress) !void {
        if (!self.live) return;
        if (self.auto) self.scan();
        const finished = self.frame == std.math.maxInt(usize);
        if (!finished) self.frame += 1;
        const glyph = if (finished) "\x1b[32m✓\x1b[0m" else spinner[self.frame % spinner.len];
        const width = termWidth() -| 1;
        var out: Io.Writer.Allocating = .init(self.ctx.gpa);
        defer out.deinit();
        const w = &out.writer;
        if (self.area > 0) try w.print("\x1b[{d}A", .{self.area});
        var rows: usize = 0;
        if (self.dls.len > 0) {
            const now = Io.Timestamp.now(self.ctx.io, .awake).toMilliseconds();
            var pad: usize = 0;
            for (self.dls) |d| pad = @max(pad, d.name.len);
            pad = @min(pad, width / 3);
            const bw = std.math.clamp(width -| (pad + 45), 4, 30);
            if (!finished and self.g_total > 0) {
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
            var got_sum: u64 = 0;
            for (self.dls) |*d| {
                const got = if (finished) d.size else @min(fileSize(self.ctx, d.path), d.size);
                got_sum += got;
                const done = finished or (d.size > 0 and got >= d.size);
                if (!done) {
                    if (got > 0) {
                        if (d.start == 0) d.start = now;
                        const ms = now - d.start;
                        if (ms > 0) d.rate = got * 1000 / @as(u64, @intCast(ms));
                    }
                    d.est.sample(got, now);
                }
                const name = d.name[0..@min(d.name.len, pad)];
                try w.print("\r\x1b[2K  {s}{s}\x1b[0m {s}", .{ if (done) "\x1b[32m" else "\x1b[34m", if (done) "✓" else glyph, name });
                try w.splatByteAll(' ', pad - name.len + 1);
                const filled = if (d.size == 0) 0 else bw * got / d.size;
                try w.writeAll("\x1b[94m");
                for (0..filled) |_| try w.writeAll("━");
                try w.writeAll("\x1b[0m\x1b[37m");
                for (filled..bw) |_| try w.writeAll("━");
                var a: [32]u8 = undefined;
                var b: [32]u8 = undefined;
                var r: [32]u8 = undefined;
                try w.print("\x1b[0m {d: >3}% \x1b[2m({s}/{s}", .{ if (d.size == 0) 0 else got * 100 / d.size, ui.size(&a, got), ui.size(&b, d.size) });
                if (d.rate > 0) try w.print(" | {s}/s", .{ui.size(&r, d.rate)});
                var e: [16]u8 = undefined;
                if (!done) if (d.est.remaining(got, d.size)) |ms|
                    try w.print(" | ETA {s}", .{eta.format(&e, ms)});
                try w.writeAll(")\x1b[0m\n");
                rows += 1;
            }
            self.g_got = got_sum;
            self.g_est.sample(got_sum, now);
        }
        if (self.label.len > 0 and (self.dls.len == 0 or self.auto)) {
            const l = self.label[0..@min(self.label.len, width -| 8)];
            try w.print("\r\x1b[2K  \x1b[94m{s}\x1b[0m {c}{s}...\n", .{ glyph, std.ascii.toUpper(l[0]), l[1..] });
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

    fn parseLine(self: *Progress, raw: []const u8) void {
        const l = std.mem.trimEnd(u8, if (std.mem.findScalarLast(u8, raw, '\r')) |i| raw[i + 1 ..] else raw, " \r");
        if (std.mem.startsWith(u8, l, "Packages (")) {
            self.pkgs = self.ctx.arena.dupe(u8, l) catch "";
            return;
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
        self.say("\x1b[32m✓\x1b[0m", "{s}{s}{s} {s}", .{ name, if (ver.len > 0) " " else "", ver, v.past });
    }
};

pub const Dl = struct { name: []const u8, path: []const u8, size: u64, start: i64 = 0, rate: u64 = 0, est: eta.Estimator = .{} };

const spinner = [_][]const u8{ "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" };

const Verb = struct { pacman: []const u8, shown: []const u8, past: []const u8 };

const verbs = [_]Verb{
    .{ .pacman = "installing ", .shown = "installing", .past = "installed" },
    .{ .pacman = "upgrading ", .shown = "upgrading", .past = "upgraded" },
    .{ .pacman = "reinstalling ", .shown = "reinstalling", .past = "reinstalled" },
    .{ .pacman = "downgrading ", .shown = "downgrading", .past = "downgraded" },
    .{ .pacman = "removing ", .shown = "uninstalling", .past = "uninstalled" },
};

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
    try std.testing.expectEqualStrings("uninstalled", verbOf("removing hello...").?.past);
    try std.testing.expect(verbOf("checking dependencies...") == null);
}

fn fileSize(ctx: *const Ctx, path: []const u8) u64 {
    const f = Io.Dir.cwd().openFile(ctx.io, path, .{}) catch return 0;
    defer f.close(ctx.io);
    return (f.stat(ctx.io) catch return 0).size;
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
    var ws: std.posix.winsize = undefined;
    if (std.posix.system.ioctl(std.posix.STDERR_FILENO, std.posix.T.IOCGWINSZ, @intFromPtr(&ws)) != 0 or ws.col == 0) return 80;
    return ws.col;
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

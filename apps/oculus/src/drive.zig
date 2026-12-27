const std = @import("std");
const c = @import("c");
const main = @import("main.zig");
const Io = std.Io;

const Cmd = enum { open, drop, wait, move, down, up, click, dbl, drag, leave, key, resize, shot, state, expect, waitfor, mark, nowplaying, cache, quit };

pub const Driver = struct {
    app: *main.App,
    out: *Io.Writer,
    environ: *std.process.Environ.Map,
    failures: usize = 0,

    fn say(self: *Driver, comptime fmt: []const u8, args: anytype) void {
        self.out.print(fmt ++ "\n", args) catch {};
        self.out.flush() catch {};
    }

    fn expand(self: *Driver, word: []const u8, buf: []u8) []const u8 {
        var w: Io.Writer = .fixed(buf);
        var i: usize = 0;
        while (i < word.len) {
            if (word[i] == '$') {
                var j = i + 1;
                const braced = j < word.len and word[j] == '{';
                if (braced) j += 1;
                const start = j;
                while (j < word.len and (std.ascii.isAlphanumeric(word[j]) or word[j] == '_')) j += 1;
                w.writeAll(self.environ.get(word[start..j]) orelse "") catch {};
                if (braced and j < word.len) j += 1;
                i = j;
                continue;
            }
            w.writeByte(word[i]) catch {};
            i += 1;
        }
        return w.buffered();
    }

    fn push(self: *Driver, ev: *c.SDL_Event) void {
        _ = self;
        _ = c.SDL_PushEvent(ev);
    }

    fn mouse(self: *Driver, kind: u32, x: f32, y: f32, clicks: u8) void {
        var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
        ev.type = kind;
        const id = c.SDL_GetWindowID(self.app.window);
        if (kind == c.SDL_EVENT_MOUSE_MOTION) {
            ev.motion.windowID = id;
            ev.motion.x = x;
            ev.motion.y = y;
        } else {
            ev.button.windowID = id;
            ev.button.button = c.SDL_BUTTON_LEFT;
            ev.button.down = kind == c.SDL_EVENT_MOUSE_BUTTON_DOWN;
            ev.button.clicks = clicks;
            ev.button.x = x;
            ev.button.y = y;
        }
        self.push(&ev);
        self.app.pump(0);
    }

    fn key(self: *Driver, spec: []const u8) void {
        var mods: u16 = 0;
        var name = spec;
        while (std.mem.findScalar(u8, name, '+')) |i| {
            if (i == 0) break;
            const m = name[0..i];
            if (std.ascii.eqlIgnoreCase(m, "cmd")) mods |= c.SDL_KMOD_GUI;
            if (std.ascii.eqlIgnoreCase(m, "ctrl")) mods |= c.SDL_KMOD_CTRL;
            if (std.ascii.eqlIgnoreCase(m, "shift")) mods |= c.SDL_KMOD_SHIFT;
            name = name[i + 1 ..];
        }
        if (std.ascii.eqlIgnoreCase(name, "esc")) name = "Escape";
        var buf: [64]u8 = undefined;
        const z = std.mem.printSentinel(&buf, "{s}", .{name}, 0) catch return;
        const k = c.SDL_GetKeyFromName(z.ptr);
        if (k == c.SDLK_UNKNOWN) return self.fail("unknown key {s}", .{name});
        var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
        ev.type = c.SDL_EVENT_KEY_DOWN;
        ev.key.windowID = c.SDL_GetWindowID(self.app.window);
        ev.key.key = k;
        ev.key.mod = mods;
        ev.key.down = true;
        self.push(&ev);
        ev.type = c.SDL_EVENT_KEY_UP;
        ev.key.down = false;
        self.push(&ev);
        self.app.pump(0);
    }

    fn fail(self: *Driver, comptime fmt: []const u8, args: anytype) void {
        self.failures += 1;
        self.say("FAIL " ++ fmt, args);
    }

    fn wait(self: *Driver, ms: u64) void {
        const end = c.SDL_GetTicks() + ms;
        while (!self.app.quit) {
            const t = c.SDL_GetTicks();
            if (t >= end) break;
            self.app.pump(@intCast(end - t));
        }
    }

    fn check(self: *Driver, cond: []const u8, buf: []u8) ?bool {
        const ops = "<>=~";
        const at = std.mem.findAny(u8, cond, ops) orelse return null;
        const k = cond[0..at];
        const op = cond[at];
        const want = cond[at + 1 ..];
        const got = self.app.stateValue(k, buf) orelse return null;
        const g = std.fmt.parseFloat(f64, got) catch return op == '=' and std.mem.eql(u8, got, want);
        const w = std.fmt.parseFloat(f64, want) catch return op == '=' and std.mem.eql(u8, got, want);
        if (op == '=') return g == w;
        return switch (op) {
            '<' => g < w,
            '>' => g > w,
            else => @abs(g - w) <= @max(0.02 * @abs(w), 0.01),
        };
    }

    fn expect(self: *Driver, conds: []const []const u8, timeout: u64) void {
        const end = c.SDL_GetTicks() + timeout;
        var buf: [512]u8 = undefined;
        while (true) {
            var all = true;
            var bad: []const u8 = "";
            for (conds) |cond| {
                const ok = self.check(cond, &buf) orelse {
                    self.fail("bad condition {s}", .{cond});
                    return;
                };
                if (!ok) {
                    all = false;
                    bad = cond;
                    break;
                }
            }
            if (all) {
                self.say("ok {s}", .{conds[0]});
                return;
            }
            const t = c.SDL_GetTicks();
            if (t >= end or self.app.quit) {
                const k = bad[0 .. std.mem.findAny(u8, bad, "<>=~") orelse bad.len];
                self.fail("{s} (got {s}={s})", .{ bad, k, self.app.stateValue(k, &buf) orelse "?" });
                return;
            }
            self.app.pump(@intCast(@min(end - t, 20)));
        }
    }

    fn shot(self: *Driver, file: []const u8) void {
        const app = self.app;
        app.dirty = true;
        app.pump(0);
        var w: c_int = 0;
        var h: c_int = 0;
        _ = c.SDL_GetWindowSizeInPixels(app.window, &w, &h);
        const px = app.gpa.alloc(u8, @intCast(w * h * 4)) catch return;
        defer app.gpa.free(px);
        c.glBindFramebuffer(c.GL_READ_FRAMEBUFFER, app.r.target);
        c.glPixelStorei(c.GL_PACK_ALIGNMENT, 1);
        c.glReadPixels(0, 0, w, h, c.GL_RGBA, c.GL_UNSIGNED_BYTE, px.ptr);
        if (std.fs.path.dirname(file)) |d| Io.Dir.cwd().createDirPath(app.io, d) catch {};
        var name: [1024]u8 = undefined;
        const z = std.mem.printSentinel(&name, "{s}", .{file}, 0) catch return;
        const surface = c.SDL_CreateSurfaceFrom(w, h, c.SDL_PIXELFORMAT_XBGR8888, px.ptr, w * 4) orelse return self.fail("shot {s}", .{file});
        defer c.SDL_DestroySurface(surface);
        if (!c.SDL_FlipSurface(surface, c.SDL_FLIP_VERTICAL) or !c.SDL_SavePNG(surface, z.ptr)) return self.fail("shot {s}: {s}", .{ file, c.SDL_GetError() });
        self.say("shot {s} {d}x{d}", .{ file, w, h });
    }

    fn line(self: *Driver, text: []const u8) void {
        const trimmed = std.mem.trim(u8, text, " \t\r");
        if (trimmed.len == 0 or trimmed[0] == '#') return;
        var words: [16][]const u8 = undefined;
        var bufs: [16][1024]u8 = undefined;
        var n: usize = 0;
        var it = std.mem.tokenizeAny(u8, trimmed, " \t");
        while (it.next()) |w| {
            if (n == words.len) break;
            words[n] = self.expand(w, &bufs[n]);
            n += 1;
        }
        var expanded: [16][]const u8 = undefined;
        var xy: [16][32]u8 = undefined;
        var m: usize = 0;
        for (words[0..n], 0..) |w, i| {
            if (i > 0 and w.len > 1 and w[0] == '@' and m + 2 <= expanded.len) {
                const pt = self.app.point(w[1..]) orelse return self.fail("no target {s}", .{w});
                expanded[m] = std.mem.print(&xy[m], "{d}", .{pt[0]}) catch return;
                expanded[m + 1] = std.mem.print(&xy[m + 1], "{d}", .{pt[1]}) catch return;
                m += 2;
            } else if (m < expanded.len) {
                expanded[m] = w;
                m += 1;
            }
        }
        @memcpy(words[0..m], expanded[0..m]);
        n = m;
        const cmd = std.meta.stringToEnum(Cmd, words[0]) orelse return self.fail("unknown command: {s}", .{trimmed});
        const args = words[1..n];
        const want: usize = switch (cmd) {
            .leave, .state, .mark, .nowplaying, .quit => 0,
            .open, .drop, .wait, .key, .shot, .cache, .expect => 1,
            .move, .down, .up, .click, .dbl, .resize, .waitfor => 2,
            .drag => 4,
        };
        const at_least = cmd == .expect or cmd == .waitfor;
        if (args.len < want or (!at_least and args.len != want)) return self.fail("bad arguments: {s}", .{trimmed});
        var v: [4]f32 = @splat(0);
        for (args[0..@min(args.len, 4)], 0..) |a, k| v[k] = std.fmt.parseFloat(f32, a) catch 0;
        switch (cmd) {
            .open => self.app.open(args[0]),
            .drop => {
                var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
                ev.type = c.SDL_EVENT_DROP_FILE;
                ev.drop.windowID = c.SDL_GetWindowID(self.app.window);
                ev.drop.data = c.SDL_strdup((std.mem.printSentinel(&bufs[15], "{s}", .{args[0]}, 0) catch return).ptr);
                self.push(&ev);
                self.app.pump(0);
            },
            .wait => self.wait(@intFromFloat(v[0])),
            .move => self.mouse(c.SDL_EVENT_MOUSE_MOTION, v[0], v[1], 0),
            .down => self.mouse(c.SDL_EVENT_MOUSE_BUTTON_DOWN, v[0], v[1], 1),
            .up => self.mouse(c.SDL_EVENT_MOUSE_BUTTON_UP, v[0], v[1], 1),
            .click => {
                self.mouse(c.SDL_EVENT_MOUSE_MOTION, v[0], v[1], 0);
                self.press(v[0], v[1], 1);
            },
            .dbl => {
                self.press(v[0], v[1], 1);
                self.press(v[0], v[1], 2);
            },
            .drag => {
                self.mouse(c.SDL_EVENT_MOUSE_MOTION, v[0], v[1], 0);
                self.mouse(c.SDL_EVENT_MOUSE_BUTTON_DOWN, v[0], v[1], 1);
                for (1..9) |k| {
                    const f: f32 = @as(f32, @floatFromInt(k)) / 8;
                    self.mouse(c.SDL_EVENT_MOUSE_MOTION, v[0] + (v[2] - v[0]) * f, v[1] + (v[3] - v[1]) * f, 0);
                }
                self.mouse(c.SDL_EVENT_MOUSE_BUTTON_UP, v[2], v[3], 1);
            },
            .leave => {
                var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
                ev.type = c.SDL_EVENT_WINDOW_MOUSE_LEAVE;
                ev.window.windowID = c.SDL_GetWindowID(self.app.window);
                self.push(&ev);
                self.app.pump(0);
            },
            .key => self.key(args[0]),
            .resize => {
                _ = c.SDL_SetWindowSize(self.app.window, @intFromFloat(v[0]), @intFromFloat(v[1]));
                _ = c.SDL_SyncWindow(self.app.window);
                self.app.pump(0);
            },
            .shot => self.shot(args[0]),
            .state => {
                var buf: [2048]u8 = undefined;
                self.say("state {s}", .{self.app.stateLine(&buf)});
            },
            .expect => self.expect(args, 0),
            .waitfor => self.expect(args[0 .. args.len - 1], @intFromFloat(std.fmt.parseFloat(f32, args[args.len - 1]) catch 0)),
            .mark => self.app.mark(),
            .nowplaying => {
                var buf: [512]u8 = undefined;
                self.say("nowplaying {s}", .{self.app.nowPlaying(&buf)});
            },
            .cache => self.app.useCache(args[0]),
            .quit => self.app.quit = true,
        }
    }

    fn press(self: *Driver, x: f32, y: f32, clicks: u8) void {
        self.mouse(c.SDL_EVENT_MOUSE_BUTTON_DOWN, x, y, clicks);
        self.mouse(c.SDL_EVENT_MOUSE_BUTTON_UP, x, y, clicks);
    }

    pub fn run(self: *Driver, script: []const u8) void {
        var lines = std.mem.splitScalar(u8, script, '\n');
        var no: usize = 0;
        while (lines.next()) |l| {
            no += 1;
            if (self.app.quit) {
                const rest = std.mem.trim(u8, l, " \t\r");
                if (rest.len > 0 and rest[0] != '#' and !std.mem.eql(u8, rest, "quit")) self.fail("app quit before line {d}: {s}", .{ no, rest });
                break;
            }
            self.line(l);
        }
        self.say("{s} {d} failure(s)", .{ if (self.failures == 0) "done" else "FAILED", self.failures });
    }
};

const std = @import("std");
const builtin = @import("builtin");
const c = @import("c");
const gl = @import("gl.zig");
const player = @import("player.zig");
const Text = @import("ui/text.zig").Text;
const pill = @import("ui/pill.zig");
const popover = @import("ui/popover.zig");
const dropzone = @import("ui/dropzone.zig");
const resume_cache = @import("resume.zig");
const playlist = @import("playlist.zig");
const thumbs = @import("thumbs.zig");
const command = @import("nowplaying/command.zig");
const macwin = @import("window_macos.zig");
const drive = @import("drive.zig");

const macos = builtin.os.tag == .macos;
const nowplaying = if (macos) @import("nowplaying/macos.zig") else @import("nowplaying/mpris.zig");
const Io = std.Io;

const idle_ms = 2000;
const top_inset: f32 = if (macos) macwin.top_inset else 0;
const fade_in_ms: f32 = 140;
const fade_out_ms: f32 = 320;
const fade_out_slow_ms: f32 = 900;

pub const Size = struct { w: i32, h: i32 };

pub fn fitWindow(vw: f64, vh: f64, max_w: f64, max_h: f64, min_w: f64) Size {
    if (vw <= 0 or vh <= 0 or max_w <= 0 or max_h <= 0) return .{ .w = 640, .h = 360 };
    const s = @min(1.0, @min(max_w / vw, max_h / vh));
    var w = vw * s;
    var h = vh * s;
    if (w < min_w) {
        const k = @min(min_w / w, max_h / h);
        w *= k;
        h *= k;
    }
    return .{ .w = @intFromFloat(@round(w)), .h = @intFromFloat(@round(h)) };
}

pub fn coverSide(max_w: f64, max_h: f64) i32 {
    return @intFromFloat(@round(std.math.clamp(@min(max_w, max_h), 240, 480)));
}

const Shape = enum { none, drop, pill, cover, video };

const Drag = enum { none, scrub, volume };

var ev_open: u32 = 0;
var ev_fullscreen: u32 = 0;

const media_pattern = blk: {
    var s: []const u8 = "";
    for (playlist.video_exts ++ playlist.audio_exts, 0..) |e, i| s = s ++ (if (i == 0) "" else ";") ++ e;
    break :blk s;
};
const filters = [_]c.SDL_DialogFileFilter{.{ .name = "Media", .pattern = media_pattern.ptr }};

pub const App = struct {
    gpa: std.mem.Allocator,
    io: Io,
    window: *c.SDL_Window,
    gl_ctx: c.SDL_GLContext,
    r: gl.Renderer,
    text: Text,
    mp: player.Player,
    thumbs: thumbs.Thumbs,
    cache: resume_cache.Cache,
    cache_buf: [4096]u8 = undefined,
    cache_path: ?[]const u8 = null,
    path_buf: [4096:0]u8 = @splat(0),
    path_len: usize = 0,
    file_size: u64 = 0,
    has_file: bool = false,
    shape: Shape = .none,
    shown: bool = false,
    applied_w: i64 = 0,
    applied_h: i64 = 0,
    drop_at: u64 = 0,
    mouse_x: f32 = -1,
    mouse_in: bool = false,
    last_motion: u64 = 0,
    alpha: f32 = 0,
    hover: pill.Hit = .none,
    pressed: pill.Hit = .none,
    drag: Drag = .none,
    drag_time: f64 = 0,
    hold_dir: f64 = 0,
    hold_start: u64 = 0,
    hold_last: u64 = 0,
    hold_fired: bool = false,
    hold_pos: f64 = 0,
    pop: popover.Kind = .none,
    pop_hover: ?usize = null,
    dropping: bool = false,
    fullscreen: bool = false,
    dirty: bool = true,
    last_tick: u64 = 0,
    thumb_tex: c.GLuint = 0,
    thumb_bucket: i64 = -1,
    thumbs_for: u32 = 0,
    cursor_hidden: bool = false,
    ui_sig: u64 = 0,
    np_sig: u64 = 0,
    last_click: u64 = 0,
    exe_buf: [4096:0]u8 = undefined,
    exe: ?[*:0]const u8 = null,
    driving: bool = false,
    titlebar: f32 = top_inset,
    live: bool = false,
    live_w: c_int = 0,
    live_at: u64 = 0,
    live_h: c_int = 0,
    draws: u64 = 0,
    events: u64 = 0,
    mark_draws: u64 = 0,
    mark_events: u64 = 0,
    offscreen: gl.Target = .{},
    out: ?*Io.Writer = null,
    quit: bool = false,

    pub fn now() u64 {
        return c.SDL_GetTicks();
    }

    fn path(self: *const App) [:0]const u8 {
        return self.path_buf[0..self.path_len :0];
    }

    fn floating(self: *const App) bool {
        return self.shape == .video or self.shape == .cover;
    }

    fn winSize(self: *const App) [2]f32 {
        var w: c_int = 0;
        var h: c_int = 0;
        _ = c.SDL_GetWindowSize(self.window, &w, &h);
        return .{ @floatFromInt(w), @floatFromInt(h) };
    }

    fn inset(self: *const App) f32 {
        return if (self.fullscreen) 0 else self.titlebar;
    }

    fn layout(self: *App) pill.Layout {
        const s = self.winSize();
        return pill.layout(&self.text, s[0], s[1], self.floating(), self.inset(), self.mp.sub_count > 0, self.mp.duration, self.shape == .pill);
    }

    fn popLayout(self: *App, l: *const pill.Layout) popover.Layout {
        const anchor = if (self.pop == .subs) (l.subs orelse l.more) else l.more;
        return popover.layout(&self.text, self.pop, anchor, l.body, self.winSize()[0], .{
            .subs = self.mp.subs[0..self.mp.sub_count],
            .sid = self.mp.sid,
            .speed = self.mp.speed,
            .looping = self.mp.looping,
        });
    }

    fn pillTarget(self: *const App) bool {
        if (self.shape == .drop or self.shape == .none) return true;
        if (self.pop != .none or self.drag != .none or self.hold_dir != 0) return true;
        if (!self.mouse_in) return false;
        if (self.hover != .none) return true;
        return now() -| self.last_motion < idle_ms;
    }

    fn interactive(self: *App, x: f32, y: f32) bool {
        if (self.shape == .none) return false;
        if (self.shape == .drop) return y >= self.inset();
        if (self.pop != .none) {
            const l = self.layout();
            if (self.popLayout(&l).box.contains(x, y)) return true;
        }
        if (self.alpha < 0.05) return false;
        const l = self.layout();
        const h = l.hit(x, y);
        return h != .none and h != .body;
    }

    fn init(self: *App, gpa: std.mem.Allocator, io: Io, environ: *std.process.Environ.Map, driving: bool) !void {
        if (macos) macwin.early();
        _ = c.SDL_SetAppMetadata("Oculus", "0.1.0", "app.oculus");
        _ = c.SDL_SetHint(c.SDL_HINT_MOUSE_FOCUS_CLICKTHROUGH, "1");
        _ = c.SDL_SetHint(c.SDL_HINT_VIDEO_WAYLAND_ALLOW_LIBDECOR, "0");
        if (!c.SDL_Init(c.SDL_INIT_VIDEO)) return sdlError("SDL_Init");
        for ([_][2]c_int{ .{ c.SDL_GL_CONTEXT_MAJOR_VERSION, 3 }, .{ c.SDL_GL_CONTEXT_MINOR_VERSION, 3 }, .{ c.SDL_GL_CONTEXT_PROFILE_MASK, c.SDL_GL_CONTEXT_PROFILE_CORE }, .{ c.SDL_GL_CONTEXT_FLAGS, c.SDL_GL_CONTEXT_FORWARD_COMPATIBLE_FLAG }, .{ c.SDL_GL_DEPTH_SIZE, 0 } }) |a| _ = c.SDL_GL_SetAttribute(@intCast(a[0]), a[1]);
        const flags = c.SDL_WINDOW_OPENGL | c.SDL_WINDOW_HIGH_PIXEL_DENSITY | c.SDL_WINDOW_HIDDEN;
        const window = c.SDL_CreateWindow("Oculus", @intFromFloat(dropzone.width), @intFromFloat(dropzone.height + top_inset), flags) orelse return sdlError("SDL_CreateWindow");
        const ctx = c.SDL_GL_CreateContext(window) orelse return sdlError("SDL_GL_CreateContext");
        _ = c.SDL_GL_MakeCurrent(window, ctx);
        _ = c.SDL_GL_SetSwapInterval(1);
        self.* = .{
            .gpa = gpa,
            .io = io,
            .window = window,
            .gl_ctx = ctx,
            .r = try gl.Renderer.init(),
            .text = try Text.init(gpa),
            .mp = try player.Player.init(),
            .thumbs = .{ .gpa = gpa, .io = io },
            .cache = resume_cache.Cache.init(gpa),
            .driving = driving,
        };
        try self.mp.initRender(window);
        self.thumbs.start();
        ev_open = c.SDL_RegisterEvents(2);
        ev_fullscreen = ev_open + 1;
        if (!driving) self.cache_path = resume_cache.path(&self.cache_buf, environ.get("HOME"), environ.get("XDG_CACHE_HOME"));
        if (self.cache_path) |p| resume_cache.load(&self.cache, io, p);
        if (std.process.executablePath(io, &self.exe_buf)) |n| {
            self.exe_buf[n] = 0;
            self.exe = self.exe_buf[0..n :0];
        } else |_| {}
        if (macos) {
            macwin.setup(window);
            if (!driving) macwin.presentInit(window);
            self.titlebar = macwin.titlebarHeight(window);
            if (!driving) macwin.trackMouse(window);
            _ = c.SDL_AddEventWatch(watch, self);
        } else if (!driving) {
            _ = c.SDL_SetWindowHitTest(window, hitTest, self);
        }
        if (!driving) nowplaying.init();
        self.last_tick = now();
    }

    fn deinit(self: *App) void {
        self.saveResume();
        if (!self.driving) nowplaying.deinit();
        self.thumbs.deinit();
        self.text.deinit();
        self.mp.deinit();
        self.cache.deinit();
        _ = c.SDL_GL_DestroyContext(self.gl_ctx);
        c.SDL_DestroyWindow(self.window);
        c.SDL_Quit();
    }

    pub fn mark(self: *App) void {
        self.mark_draws = self.draws;
        self.mark_events = self.events;
    }

    pub fn nowPlaying(self: *App, buf: []u8) []const u8 {
        nowplaying.init();
        self.np_sig = 0;
        self.updateNowPlaying(true);
        return nowplaying.readback(buf);
    }

    pub fn useCache(self: *App, file: []const u8) void {
        if (file.len > self.cache_buf.len) return;
        @memcpy(self.cache_buf[0..file.len], file);
        self.cache_path = self.cache_buf[0..file.len];
        self.cache.entries.clearRetainingCapacity();
        resume_cache.load(&self.cache, self.io, self.cache_path.?);
    }

    fn saveResume(self: *App) void {
        if (!self.has_file or self.mp.duration <= 0) return;
        const k = resume_cache.key(self.path(), self.file_size);
        if (resume_cache.worthKeeping(self.mp.time, self.mp.duration)) self.cache.put(k, self.mp.time) else self.cache.remove(k);
        if (self.cache_path) |p| resume_cache.save(&self.cache, self.io, p);
    }

    fn note(self: *App, comptime fmt: []const u8, args: anytype) void {
        const out = self.out orelse return;
        out.print(fmt ++ "\n", args) catch {};
        out.flush() catch {};
    }

    pub fn open(self: *App, raw: []const u8) void {
        var buf: [4096]u8 = undefined;
        const n = Io.Dir.cwd().realPathFile(self.io, raw, &buf) catch {
            std.log.err("cannot open {s}", .{raw});
            return;
        };
        const st = Io.Dir.cwd().statFile(self.io, buf[0..n], .{}) catch return;
        if (st.kind == .directory) return;
        self.saveResume();
        @memcpy(self.path_buf[0..n], buf[0..n]);
        self.path_buf[n] = 0;
        self.path_len = n;
        self.file_size = st.size;
        self.has_file = true;
        self.drop_at = 0;
        self.pop = .none;
        self.drag = .none;
        self.hold_dir = 0;
        self.thumb_bucket = -1;
        self.thumbs_for = 0;
        const start = self.cache.get(resume_cache.key(self.path(), st.size)) orelse 0;
        self.mp.load(self.path().ptr, start);
        var title: [512]u8 = undefined;
        const base = std.fs.path.basename(self.path());
        const name: [:0]const u8 = std.mem.printSentinel(&title, "{s}", .{base}, 0) catch "Oculus";
        _ = c.SDL_SetWindowTitle(self.window, name.ptr);
        self.dirty = true;
    }

    fn spawn(self: *App, file: [*:0]const u8) void {
        if (self.driving) return self.note("spawn {s}", .{file});
        const exe = self.exe orelse return;
        const args = [_:null]?[*:0]const u8{ exe, file };
        if (c.SDL_CreateProcess(@ptrCast(&args), false)) |p| c.SDL_DestroyProcess(p);
    }

    fn step(self: *App, dir: i32) void {
        if (!self.has_file) return;
        var out: [4096]u8 = undefined;
        const next = playlist.sibling(self.io, self.gpa, self.path(), dir, &out) orelse return;
        self.open(next);
    }

    fn usable(self: *App) c.SDL_Rect {
        var r: c.SDL_Rect = .{ .x = 0, .y = 0, .w = 1280, .h = 800 };
        const d = c.SDL_GetDisplayForWindow(self.window);
        _ = c.SDL_GetDisplayUsableBounds(if (d != 0) d else c.SDL_GetPrimaryDisplay(), &r);
        return r;
    }

    fn wantedShape(self: *App) Shape {
        if (!self.has_file) return .drop;
        return switch (self.mp.kind) {
            .none => .none,
            .audio => .pill,
            .cover => if (self.mp.vw > 0 and self.mp.vh > 0) .cover else .none,
            .video => if (self.mp.vw > 0 and self.mp.vh > 0) .video else .none,
        };
    }

    fn applyWindow(self: *App, force: bool) void {
        const shape = self.wantedShape();
        if (shape == .none) return;
        const area = self.usable();
        const max_w = @as(f64, @floatFromInt(area.w)) * 0.8;
        const max_h = @as(f64, @floatFromInt(area.h)) * 0.8;
        const size: Size = switch (shape) {
            .none => unreachable,
            .drop => .{ .w = @intFromFloat(dropzone.width), .h = @intFromFloat(dropzone.height + self.titlebar) },
            .pill => .{ .w = @intFromFloat(pill.window_width), .h = @intFromFloat(pill.window_height + self.titlebar) },
            .cover => blk: {
                const s = coverSide(max_w, max_h);
                break :blk .{ .w = s, .h = s };
            },
            .video => fitWindow(@floatFromInt(self.mp.vw), @floatFromInt(self.mp.vh), max_w, max_h, 400),
        };
        if (!force and shape == self.shape and size.w == self.applied_w and size.h == self.applied_h) return;
        const old_shape = self.shape;
        self.shape = shape;
        self.applied_w = size.w;
        self.applied_h = size.h;
        self.dirty = true;
        if (self.fullscreen) return;
        if (shape == old_shape and shape == .video and self.shown and !force and sameAspect(self, size)) return;
        const fixed = shape == .drop or shape == .pill;
        var ox: c_int = 0;
        var oy: c_int = 0;
        var ow: c_int = 0;
        var oh: c_int = 0;
        _ = c.SDL_GetWindowPosition(self.window, &ox, &oy);
        _ = c.SDL_GetWindowSize(self.window, &ow, &oh);
        _ = c.SDL_SetWindowAspectRatio(self.window, 0, 0);
        _ = c.SDL_SetWindowMinimumSize(self.window, 0, 0);
        _ = c.SDL_SetWindowResizable(self.window, !fixed);
        _ = c.SDL_SetWindowSize(self.window, size.w, size.h);
        if (!fixed) {
            const a: f32 = @as(f32, @floatFromInt(size.w)) / @as(f32, @floatFromInt(size.h));
            _ = c.SDL_SetWindowAspectRatio(self.window, a, a);
            const min_w: f32 = if (shape == .cover) 240 else 320;
            _ = c.SDL_SetWindowMinimumSize(self.window, @intFromFloat(min_w), @intFromFloat(min_w / a));
        }
        if (!self.shown and self.driving) {
            self.shown = true;
        } else if (!self.shown) {
            _ = c.SDL_SetWindowPosition(self.window, area.x + @divTrunc(area.w - size.w, 2), area.y + @divTrunc(area.h - size.h, 2));
            _ = c.SDL_ShowWindow(self.window);
            _ = c.SDL_RaiseWindow(self.window);
            if (macos) macwin.activate();
            self.shown = true;
        } else {
            const cx = ox + @divTrunc(ow, 2);
            const cy = oy + @divTrunc(oh, 2);
            const nx = std.math.clamp(cx - @divTrunc(size.w, 2), area.x, @max(area.x, area.x + area.w - size.w));
            const ny = std.math.clamp(cy - @divTrunc(size.h, 2), area.y, @max(area.y, area.y + area.h - size.h));
            _ = c.SDL_SetWindowPosition(self.window, nx, ny);
        }
        if (macos) {
            macwin.setup(self.window);
            self.titlebar = macwin.titlebarHeight(self.window);
        }
    }

    fn sameAspect(self: *App, size: Size) bool {
        var w: c_int = 0;
        var h: c_int = 0;
        _ = c.SDL_GetWindowSize(self.window, &w, &h);
        if (w <= 0 or h <= 0) return false;
        const a = @as(f64, @floatFromInt(size.w)) / @as(f64, @floatFromInt(size.h));
        const b = @as(f64, @floatFromInt(w)) / @as(f64, @floatFromInt(h));
        return @abs(a - b) < 0.01;
    }

    fn toggleFullscreen(self: *App) void {
        if (self.shape != .video and self.shape != .cover) return;
        _ = c.SDL_SetWindowFullscreen(self.window, !self.fullscreen);
    }

    fn poke(self: *App) void {
        self.last_motion = now();
        self.dirty = true;
    }

    fn reveal(self: *App) void {
        if (!self.has_file) return;
        if (self.driving) return self.note("reveal {s}", .{self.path()});
        if (macos) return macwin.reveal(self.path().ptr);
        var buf: [4200]u8 = undefined;
        const dir = std.fs.path.dirname(self.path()) orelse return;
        const url = std.mem.printSentinel(&buf, "file://{s}", .{dir}, 0) catch return;
        _ = c.SDL_OpenURL(url.ptr);
    }

    fn act(self: *App, a: popover.Action) void {
        switch (a) {
            .none => {},
            .sub => |id| {
                self.mp.setSub(id);
                self.pop = .none;
            },
            .speed => |v| self.mp.setDouble("speed", v),
            .loop => self.mp.setString("loop-file", if (self.mp.looping) "no" else "inf"),
            .reveal => {
                self.pop = .none;
                self.reveal();
            },
        }
        self.dirty = true;
    }

    fn openDialog(self: *App) void {
        if (self.driving) return self.note("dialog", .{});
        c.SDL_ShowOpenFileDialog(dialogDone, null, self.window, &filters, filters.len, null, false);
    }

    fn mouseDown(self: *App, x: f32, y: f32, clicks: u8) void {
        self.mouse_x = x;
        self.poke();
        if (self.shape == .drop) {
            if (y >= self.inset()) self.openDialog();
            return;
        }
        if (self.pop != .none) {
            const l = self.layout();
            const pl = self.popLayout(&l);
            if (pl.box.contains(x, y)) {
                if (pl.hit(x, y)) |i| self.act(pl.items[i].action);
                return;
            }
            const h = l.hit(x, y);
            const same = (self.pop == .subs and h == .subs) or (self.pop == .menu and h == .more);
            self.pop = .none;
            self.pop_hover = null;
            if (same) return;
        }
        const l = self.layout();
        const h = if (self.alpha > 0.3) l.hit(x, y) else pill.Hit.none;
        self.pressed = h;
        switch (h) {
            .play => self.mp.togglePause(),
            .rewind, .forward => {
                self.hold_dir = if (h == .rewind) -1 else 1;
                self.hold_start = now();
                self.hold_last = self.hold_start;
                self.hold_fired = false;
                self.hold_pos = self.mp.time;
            },
            .volume_icon => self.mp.setFlag("mute", !self.mp.muted),
            .volume_bar => {
                self.drag = .volume;
                self.mp.setVolume(l.volumeValue(x));
            },
            .scrub => {
                self.drag = .scrub;
                self.drag_time = l.scrubValue(x) * self.mp.duration;
                self.mp.seekTo(self.drag_time, false);
            },
            .subs => self.pop = .subs,
            .more => self.pop = .menu,
            .body => {},
            .none => if (macos and clicks >= 2) self.toggleFullscreen(),
        }
    }

    fn mouseUp(self: *App) void {
        if (self.drag == .scrub) self.mp.seekTo(self.drag_time, true);
        self.drag = .none;
        if (self.hold_dir != 0 and !self.hold_fired) self.mp.seekBy(self.hold_dir * 10);
        self.hold_dir = 0;
        self.pressed = .none;
        self.dirty = true;
    }

    fn mouseMove(self: *App, x: f32, y: f32) void {
        self.mouse_x = x;
        self.mouse_in = true;
        self.poke();
        const l = self.layout();
        switch (self.drag) {
            .scrub => {
                self.drag_time = l.scrubValue(x) * self.mp.duration;
                self.mp.seekTo(self.drag_time, false);
            },
            .volume => self.mp.setVolume(l.volumeValue(x)),
            .none => {},
        }
        self.hover = if (self.shape == .drop) .none else l.hit(x, y);
        self.pop_hover = if (self.pop != .none) self.popLayout(&l).hit(x, y) else null;
    }

    fn key(self: *App, k: c.SDL_KeyboardEvent) void {
        const cmd = if (macos) (k.mod & c.SDL_KMOD_GUI) != 0 else (k.mod & c.SDL_KMOD_CTRL) != 0;
        switch (k.key) {
            c.SDLK_ESCAPE => {
                if (self.pop != .none) {
                    self.pop = .none;
                    self.dirty = true;
                } else if (self.fullscreen) {
                    _ = c.SDL_SetWindowFullscreen(self.window, false);
                } else self.quit = true;
            },
            c.SDLK_W => if (cmd) {
                self.quit = true;
            },
            c.SDLK_Q => if (cmd and !macos) {
                self.quit = true;
            },
            c.SDLK_O => if (cmd) self.openDialog(),
            else => {},
        }
        if (!self.has_file or cmd) return;
        switch (k.key) {
            c.SDLK_SPACE => self.mp.togglePause(),
            c.SDLK_LEFT => self.mp.seekBy(-10),
            c.SDLK_RIGHT => self.mp.seekBy(10),
            c.SDLK_UP => self.mp.setVolume(self.mp.volume + 5),
            c.SDLK_DOWN => self.mp.setVolume(self.mp.volume - 5),
            c.SDLK_LEFTBRACKET => if (!k.repeat) self.step(-1),
            c.SDLK_RIGHTBRACKET => if (!k.repeat) self.step(1),
            c.SDLK_F => if (!k.repeat) self.toggleFullscreen(),
            else => return,
        }
        self.poke();
    }

    fn remote(self: *App, cmd: command.Command, value: f64) void {
        switch (cmd) {
            .play => if (self.mp.paused) self.mp.togglePause(),
            .pause, .stop => self.mp.setFlag("pause", true),
            .toggle => self.mp.togglePause(),
            .next => self.step(1),
            .prev => self.step(-1),
            .seek_to => self.mp.seekTo(value, true),
            .seek_by => self.mp.seekBy(value),
            .raise => _ = c.SDL_RaiseWindow(self.window),
            .quit => self.quit = true,
        }
    }

    fn drop(self: *App, d: c.SDL_DropEvent) void {
        const file: [*:0]const u8 = d.data orelse return;
        if (!self.has_file or (d.windowID != 0 and d.windowID == c.SDL_GetWindowID(self.window))) {
            self.open(std.mem.span(file));
        } else {
            self.spawn(file);
        }
    }

    fn mpvEvents(self: *App) void {
        const ch = self.mp.poll();
        if (ch.shutdown) self.quit = true;
        const unsupported = ch.loaded and self.mp.kind == .none;
        if (unsupported) self.mp.command(&.{"stop"});
        if ((ch.failed or unsupported) and self.has_file) {
            self.has_file = false;
            _ = c.SDL_SetWindowTitle(self.window, "Oculus");
            self.applyWindow(false);
        }
        if (ch.loaded or ch.reconfig) self.applyWindow(false);
        if (self.has_file and self.mp.duration > 0 and self.thumbs_for == 0 and self.mp.kind == .video) {
            self.thumbs.open(self.path(), self.mp.duration);
            self.thumbs_for = 1;
        }
        if (ch.tracks or ch.loaded or ch.seeked) self.dirty = true;
        if (ch.state) {
            const sig = self.uiSignature();
            if (sig != self.ui_sig) {
                self.ui_sig = sig;
                self.dirty = true;
            }
        }
        self.updateNowPlaying(ch.seeked or ch.loaded);
    }

    fn uiSignature(self: *App) u64 {
        var h = std.hash.Wyhash.init(0);
        const t: i64 = @intFromFloat(@floor(self.mp.time * 4));
        const fields = .{ t, self.mp.duration, self.mp.paused, self.mp.eof, self.mp.volume, self.mp.muted, self.mp.speed, self.mp.looping, self.mp.sid, self.mp.sub_count };
        inline for (fields) |f| h.update(std.mem.asBytes(&f));
        return h.final();
    }

    fn updateNowPlaying(self: *App, force: bool) void {
        var h = std.hash.Wyhash.init(1);
        const fields = .{ self.has_file, self.mp.paused, self.mp.speed, self.mp.duration, self.mp.title_len, self.mp.volume, self.mp.looping, self.path_len };
        inline for (fields) |f| h.update(std.mem.asBytes(&f));
        h.update(self.mp.title());
        const sig = h.final();
        if (!force and sig == self.np_sig) return;
        self.np_sig = sig;
        nowplaying.update(.{
            .title = if (self.mp.title_len > 0) self.mp.title() else std.fs.path.basename(self.path()),
            .duration = self.mp.duration,
            .position = self.mp.time,
            .rate = self.mp.speed,
            .playing = !self.mp.paused,
            .active = self.has_file,
            .video = self.mp.kind == .video,
            .volume = self.mp.volume,
            .looping = self.mp.looping,
        });
    }

    fn handle(self: *App, ev: *c.SDL_Event) void {
        switch (ev.type) {
            c.SDL_EVENT_QUIT, c.SDL_EVENT_WINDOW_CLOSE_REQUESTED => self.quit = true,
            c.SDL_EVENT_WINDOW_EXPOSED, c.SDL_EVENT_WINDOW_RESIZED, c.SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED, c.SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED => self.dirty = true,
            c.SDL_EVENT_WINDOW_MOUSE_ENTER => {
                self.mouse_in = true;
                self.poke();
            },
            c.SDL_EVENT_WINDOW_MOUSE_LEAVE => {
                self.mouse_in = false;
                self.hover = .none;
                self.last_motion = now() -| (idle_ms - 400);
                self.dirty = true;
            },
            c.SDL_EVENT_WINDOW_ENTER_FULLSCREEN => {
                self.fullscreen = true;
                self.dirty = true;
            },
            c.SDL_EVENT_WINDOW_LEAVE_FULLSCREEN => {
                self.fullscreen = false;
                if (macos) macwin.setup(self.window);
                self.applyWindow(true);
            },
            c.SDL_EVENT_KEY_DOWN => self.key(ev.key),
            c.SDL_EVENT_MOUSE_MOTION => self.mouseMove(ev.motion.x, ev.motion.y),
            c.SDL_EVENT_MOUSE_BUTTON_DOWN => if (ev.button.button == c.SDL_BUTTON_LEFT) self.mouseDown(ev.button.x, ev.button.y, ev.button.clicks),
            c.SDL_EVENT_MOUSE_BUTTON_UP => if (ev.button.button == c.SDL_BUTTON_LEFT) self.mouseUp(),
            c.SDL_EVENT_DROP_BEGIN, c.SDL_EVENT_DROP_POSITION => {
                self.dropping = true;
                self.dirty = true;
            },
            c.SDL_EVENT_DROP_COMPLETE => {
                self.dropping = false;
                self.dirty = true;
            },
            c.SDL_EVENT_DROP_FILE => self.drop(ev.drop),
            else => {
                if (ev.type >= player.ev_wakeup) self.events += 1;
                if (ev.type == player.ev_wakeup) {
                    self.mpvEvents();
                } else if (ev.type == player.ev_render) {
                    if (self.mp.frameReady()) self.dirty = true;
                } else if (ev.type == thumbs.event) {
                    self.dirty = true;
                } else if (ev.type == command.event) {
                    const d = command.decode(ev);
                    self.remote(d[0], d[1]);
                } else if (ev.type == ev_open) {
                    const p: [*:0]u8 = @ptrCast(ev.user.data1 orelse return);
                    if (self.has_file) self.spawn(p) else self.open(std.mem.span(p));
                    c.SDL_free(p);
                } else if (ev.type == ev_fullscreen) {
                    self.toggleFullscreen();
                }
            },
        }
    }

    fn tick(self: *App) i32 {
        const t = now();
        const dt: f32 = @floatFromInt(t -| self.last_tick);
        self.last_tick = t;
        var timeout: i64 = -1;
        if (!self.has_file and !self.shown) {
            if (self.drop_at == 0) self.drop_at = t + 400;
            if (t >= self.drop_at) {
                self.drop_at = 0;
                self.applyWindow(true);
            } else timeout = @intCast(self.drop_at - t);
        }
        const target = self.pillTarget();
        const goal: f32 = if (target) 1 else 0;
        if (self.alpha != goal) {
            const k = dt / (if (target) fade_in_ms else if (self.mouse_in) fade_out_slow_ms else fade_out_ms);
            self.alpha = if (target) @min(1, self.alpha + @max(k, 0.0001)) else @max(0, self.alpha - @max(k, 0.0001));
            self.dirty = true;
            timeout = 16;
        } else if (target and self.shape != .drop and self.shape != .none and self.mouse_in and self.pop == .none and self.drag == .none and self.hold_dir == 0 and self.hover == .none) {
            const left = @as(i64, idle_ms) - @as(i64, @intCast(t -| self.last_motion));
            timeout = pick(timeout, @max(1, left));
        }
        if (self.hold_dir != 0) {
            const held = t -| self.hold_start;
            if (held > 350 and t -| self.hold_last >= 120) {
                const rate: f64 = if (held > 3000) 8 else if (held > 1500) 3 else 1;
                self.hold_pos = std.math.clamp(self.hold_pos + self.hold_dir * rate, 0, @max(0, self.mp.duration - 0.5));
                self.mp.seekTo(self.hold_pos, true);
                self.hold_last = t;
                self.hold_fired = true;
            }
            timeout = pick(timeout, 30);
        }
        const hide = self.floating() and !target and self.mouse_in and self.alpha == 0;
        if (hide != self.cursor_hidden) {
            self.cursor_hidden = hide;
            _ = if (hide) c.SDL_HideCursor() else c.SDL_ShowCursor();
        }
        if (macos) {
            const chrome = self.mouse_in and (self.shape == .drop or target);
            macwin.showChrome(self.window, chrome);
        }
        return @intCast(@min(timeout, std.math.maxInt(i32)));
    }

    fn pick(a: i64, b: i64) i64 {
        return if (a < 0) b else @min(a, b);
    }

    fn uploadThumb(self: *App, b: i64, w: u32, h: u32, px: []const u8) void {
        if (b == self.thumb_bucket) return;
        if (self.thumb_tex == 0) {
            self.thumb_tex = gl.texture(@intCast(w), @intCast(h), c.GL_RGBA8, c.GL_RGBA, px.ptr);
        } else {
            c.glBindTexture(c.GL_TEXTURE_2D, self.thumb_tex);
            c.glPixelStorei(c.GL_UNPACK_ALIGNMENT, 1);
            c.glTexImage2D(c.GL_TEXTURE_2D, 0, c.GL_RGBA8, @intCast(w), @intCast(h), 0, c.GL_RGBA, c.GL_UNSIGNED_BYTE, px.ptr);
        }
        self.thumb_bucket = b;
    }

    fn drawPreview(self: *App, l: *const pill.Layout, a: f32) void {
        const scrubbing = self.drag == .scrub or self.hover == .scrub;
        if (!scrubbing or self.mp.duration <= 0 or a <= 0) return;
        const frac = if (self.drag == .scrub) self.drag_time / self.mp.duration else l.scrubValue(self.mouse_x);
        const t = frac * self.mp.duration;
        const x = l.scrub.x + l.scrub.w * @as(f32, @floatCast(frac));
        const win = self.winSize();
        var buf: [32]u8 = undefined;
        const label = pill.fmtTime(&buf, t, l.long);
        const lw = self.text.width(label, pill.time_size) + 16;
        const video = self.shape == .video and self.thumbs.ready();
        if (video) {
            _ = self.thumbs.with(t, self, uploadThumb);
        }
        if (video and self.thumb_bucket >= 0) {
            const aspect: f32 = if (self.mp.vh > 0) @as(f32, @floatFromInt(self.mp.vw)) / @as(f32, @floatFromInt(self.mp.vh)) else 16.0 / 9.0;
            const w: f32 = if (aspect >= 1) 160 else 160 * aspect;
            const h: f32 = w / aspect;
            const box: gl.Rect = .{ .x = std.math.clamp(x - w / 2, 8, win[0] - w - 8), .y = l.body.y - 8 - h, .w = w, .h = h };
            self.r.frost(box.inset(-3), pill.tint.fade(a), pill.tint_strength, 10);
            self.r.image(self.thumb_tex, box, a, 8);
            const chip: gl.Rect = .{ .x = box.cx() - lw / 2, .y = box.y + box.h - 24, .w = lw, .h = 18 };
            self.r.rect(chip, gl.Color.black(0.55 * a), 9);
            self.text.drawCentered(&self.r, label, chip, pill.time_size, gl.Color.white(a));
        } else {
            const chip: gl.Rect = .{ .x = std.math.clamp(x - lw / 2, 8, win[0] - lw - 8), .y = l.body.y - 30, .w = lw, .h = 22 };
            self.r.frost(chip, pill.tint.fade(a), pill.tint_strength, 11);
            self.text.drawCentered(&self.r, label, chip, pill.time_size, gl.Color.white(a));
        }
    }

    fn draw(self: *App, block: bool) void {
        self.draws += 1;
        var pw: c_int = 0;
        var ph: c_int = 0;
        _ = c.SDL_GetWindowSizeInPixels(self.window, &pw, &ph);
        const win = self.winSize();
        if (pw <= 0 or ph <= 0 or win[0] <= 0) return;
        self.text.setScale(@as(f32, @floatFromInt(pw)) / win[0]);
        if (self.driving) {
            self.offscreen.ensure(pw, ph);
            self.r.target = self.offscreen.fbo;
        } else if (macos) {
            self.r.target = macwin.target(pw, ph);
        }
        c.glBindFramebuffer(c.GL_FRAMEBUFFER, self.r.target);
        c.glViewport(0, 0, pw, ph);
        c.glDisable(c.GL_SCISSOR_TEST);
        const bg = if (self.floating()) gl.Color.black(1) else pill.flat_bg;
        c.glClearColor(bg.r, bg.g, bg.b, 1);
        c.glClear(c.GL_COLOR_BUFFER_BIT);
        if (self.floating() or (self.has_file and !self.shown)) self.mp.render(self.r.target, pw, ph, block);
        c.glViewport(0, 0, pw, ph);
        self.r.begin(win[0], win[1], pw, ph);
        if (!self.has_file) {
            dropzone.draw(&self.r, &self.text, win[0], win[1], self.inset(), self.hover != .none or self.mouse_in, self.dropping);
        } else if (self.shape != .drop and self.shape != .none) {
            const a = self.alpha;
            if (self.floating() and (a > 0 or self.pop != .none)) self.r.captureBlur();
            if (macos and self.floating() and !self.fullscreen) self.r.frost(.{ .x = 0, .y = 0, .w = win[0], .h = self.titlebar }, pill.tint.fade(a), pill.tint_strength, 0);
            const l = self.layout();
            const shown_time = if (self.drag == .scrub) self.drag_time else self.mp.time;
            pill.draw(&self.r, &self.text, &l, .{
                .alpha = a,
                .title_alpha = 1,
                .paused = self.mp.paused,
                .time = shown_time,
                .duration = self.mp.duration,
                .volume = self.mp.volume,
                .muted = self.mp.muted,
                .hover = self.hover,
                .pressed = if (self.hold_dir != 0) (if (self.hold_dir < 0) pill.Hit.rewind else pill.Hit.forward) else self.pressed,
                .scrub_active = self.drag == .scrub,
                .subs_on = self.mp.sid > 0,
                .title = if (self.mp.title_len > 0) self.mp.title() else std.fs.path.basename(self.path()),
            });
            if (self.floating()) self.drawPreview(&l, a);
            if (self.pop != .none) {
                const pl = self.popLayout(&l);
                popover.draw(&self.r, &self.text, &pl, self.pop_hover, 1, self.floating());
            }
        }
        self.r.flush();
        if (self.driving) {} else if (macos) macwin.present() else _ = c.SDL_GL_SwapWindow(self.window);
        self.mp.swapped();
    }

    pub fn pump(self: *App, limit: i32) void {
        var ev: c.SDL_Event = undefined;
        const timeout = self.tick();
        if (self.live) {
            self.live = false;
            _ = c.SDL_GL_SetSwapInterval(1);
        }
        if (self.dirty and (self.shown or self.has_file)) {
            self.dirty = false;
            self.draw(true);
        }
        var wait = timeout;
        if (limit >= 0) wait = if (wait < 0) limit else @min(wait, limit);
        const got = if (self.dirty and (self.shown or self.has_file)) c.SDL_PollEvent(&ev) else if (wait < 0) c.SDL_WaitEvent(&ev) else c.SDL_WaitEventTimeout(&ev, wait);
        if (got) {
            self.handle(&ev);
            while (c.SDL_PollEvent(&ev)) self.handle(&ev);
        }
    }

    fn liveTick(data: ?*anyopaque) bool {
        const self: *App = @ptrCast(@alignCast(data));
        if (!macwin.inLiveResize(self.window)) return false;
        if (!self.live) {
            self.live = true;
            _ = c.SDL_GL_SetSwapInterval(0);
        }
        self.mpvEvents();
        const frame = self.mp.frameReady();
        var pw: c_int = 0;
        var ph: c_int = 0;
        _ = c.SDL_GetWindowSizeInPixels(self.window, &pw, &ph);
        const resized = pw != self.live_w or ph != self.live_h;
        _ = self.tick();
        const t = now();
        const idle_video = self.mp.paused or self.mp.eof or !self.floating();
        if (frame or ((resized or self.dirty) and idle_video and t -| self.live_at >= 33)) {
            self.live_at = t;
            self.live_w = pw;
            self.live_h = ph;
            self.dirty = false;
            self.draw(frame and !resized);
        }
        return true;
    }

    fn run(self: *App) void {
        while (!self.quit) self.pump(-1);
    }

    pub fn stateValue(self: *App, k: []const u8, buf: []u8) ?[]const u8 {
        const eq = std.mem.eql;
        const b = struct {
            fn f(v: bool) []const u8 {
                return if (v) "1" else "0";
            }
        }.f;
        const win = self.winSize();
        var pw: c_int = 0;
        var ph: c_int = 0;
        _ = c.SDL_GetWindowSizeInPixels(self.window, &pw, &ph);
        if (eq(u8, k, "shape")) return @tagName(self.shape);
        if (eq(u8, k, "kind")) return @tagName(if (self.has_file) self.mp.kind else .none);
        if (eq(u8, k, "pop")) return @tagName(self.pop);
        if (eq(u8, k, "hover")) return @tagName(self.hover);
        if (eq(u8, k, "drag")) return @tagName(self.drag);
        if (eq(u8, k, "file")) return std.fs.path.basename(self.path());
        if (eq(u8, k, "title")) return self.mp.title();
        if (eq(u8, k, "paused")) return b(self.mp.paused);
        if (eq(u8, k, "eof")) return b(self.mp.eof);
        if (eq(u8, k, "muted")) return b(self.mp.muted);
        if (eq(u8, k, "loop")) return b(self.mp.looping);
        if (eq(u8, k, "fullscreen")) return b(self.fullscreen);
        if (eq(u8, k, "cursor_hidden")) return b(self.cursor_hidden);
        if (eq(u8, k, "has_file")) return b(self.has_file);
        if (eq(u8, k, "thumb")) return b(self.thumb_bucket >= 0);
        const num: ?f64 = if (eq(u8, k, "time")) self.mp.time else if (eq(u8, k, "duration")) self.mp.duration else if (eq(u8, k, "volume")) self.mp.volume else if (eq(u8, k, "speed")) self.mp.speed else if (eq(u8, k, "sid")) @floatFromInt(self.mp.sid) else if (eq(u8, k, "subs")) @floatFromInt(self.mp.sub_count) else if (eq(u8, k, "pill")) self.alpha else if (eq(u8, k, "aspect")) win[0] / win[1] else if (eq(u8, k, "titlebar")) self.titlebar else if (eq(u8, k, "draws")) @floatFromInt(self.draws -| self.mark_draws) else if (eq(u8, k, "events")) @floatFromInt(self.events -| self.mark_events) else if (eq(u8, k, "w")) win[0] else if (eq(u8, k, "h")) win[1] else if (eq(u8, k, "pw")) @floatFromInt(pw) else if (eq(u8, k, "ph")) @floatFromInt(ph) else if (eq(u8, k, "vw")) @floatFromInt(self.mp.vw) else if (eq(u8, k, "vh")) @floatFromInt(self.mp.vh) else null;
        const v = num orelse return null;
        return std.mem.print(buf, "{d:.2}", .{v}) catch null;
    }

    pub fn point(self: *App, spec: []const u8) ?[2]f32 {
        const colon = std.mem.findScalar(u8, spec, ':');
        const name = spec[0 .. colon orelse spec.len];
        const frac: f32 = if (colon) |i| std.fmt.parseFloat(f32, spec[i + 1 ..]) catch 0.5 else 0.5;
        const win = self.winSize();
        if (std.mem.eql(u8, name, "center")) return .{ win[0] / 2, win[1] / 2 };
        const l = self.layout();
        if (std.mem.eql(u8, name, "item")) {
            if (self.pop == .none) return null;
            const pl = self.popLayout(&l);
            const i: usize = @intFromFloat(frac);
            if (i >= pl.n) return null;
            return .{ pl.items[i].rect.cx(), pl.items[i].rect.cy() };
        }
        const r: gl.Rect = if (std.mem.eql(u8, name, "volume_icon")) l.volume_icon else if (std.mem.eql(u8, name, "volume_bar")) l.volume_bar else if (std.mem.eql(u8, name, "rewind")) l.rewind else if (std.mem.eql(u8, name, "play")) l.play else if (std.mem.eql(u8, name, "forward")) l.forward else if (std.mem.eql(u8, name, "subs")) (l.subs orelse return null) else if (std.mem.eql(u8, name, "more")) l.more else if (std.mem.eql(u8, name, "scrub")) l.scrub else if (std.mem.eql(u8, name, "body")) l.body else if (std.mem.eql(u8, name, "title")) (l.title orelse return null) else return null;
        return .{ r.x + r.w * frac, r.cy() };
    }

    pub fn stateLine(self: *App, buf: []u8) []const u8 {
        const keys = [_][]const u8{ "shape", "kind", "file", "w", "h", "time", "duration", "paused", "eof", "volume", "muted", "speed", "loop", "sid", "subs", "pill", "pop", "hover", "drag", "fullscreen", "thumb" };
        var w: Io.Writer = .fixed(buf);
        var tmp: [256]u8 = undefined;
        for (keys) |k| w.print("{s}={s} ", .{ k, self.stateValue(k, &tmp) orelse "?" }) catch break;
        return w.buffered();
    }
};

fn sdlError(what: []const u8) error{Sdl} {
    std.log.err("{s}: {s}", .{ what, c.SDL_GetError() });
    return error.Sdl;
}

fn dialogDone(_: ?*anyopaque, list: [*c]const [*c]const u8, _: c_int) callconv(.c) void {
    if (list == null or list[0] == null) return;
    var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
    ev.type = ev_open;
    ev.user.data1 = c.SDL_strdup(list[0]);
    _ = c.SDL_PushEvent(&ev);
}

fn watch(data: ?*anyopaque, ev: [*c]c.SDL_Event) callconv(.c) bool {
    const self: *App = @ptrCast(@alignCast(data));
    const e = ev.*;
    if (e.type == c.SDL_EVENT_WINDOW_EXPOSED and e.window.data1 == 1 and self.shown and !self.driving) {
        macwin.startLive(App.liveTick, self);
        return true;
    }
    if (self.driving) return true;
    if (e.type != c.SDL_EVENT_MOUSE_BUTTON_DOWN or e.button.button != c.SDL_BUTTON_LEFT) return true;
    if (e.button.clicks != 1 or self.fullscreen or self.interactive(e.button.x, e.button.y)) return true;
    macwin.startDrag(self.window);
    return true;
}

fn hitTest(_: ?*c.SDL_Window, area: [*c]const c.SDL_Point, data: ?*anyopaque) callconv(.c) c.SDL_HitTestResult {
    const self: *App = @ptrCast(@alignCast(data));
    const x: f32 = @floatFromInt(area.*.x);
    const y: f32 = @floatFromInt(area.*.y);
    if (self.fullscreen or self.interactive(x, y)) return c.SDL_HITTEST_NORMAL;
    const t = App.now();
    if (t -| self.last_click < 400) {
        self.last_click = 0;
        var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
        ev.type = ev_fullscreen;
        _ = c.SDL_PushEvent(&ev);
        return c.SDL_HITTEST_NORMAL;
    }
    self.last_click = t;
    return c.SDL_HITTEST_DRAGGABLE;
}

pub fn main(init: std.process.Init) !u8 {
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    const script_path: ?[]const u8 = if (args.len >= 3 and std.mem.eql(u8, args[1], "--drive")) args[2] else null;
    const app = try init.gpa.create(App);
    defer init.gpa.destroy(app);
    try app.init(init.gpa, init.io, init.environ_map, script_path != null);
    defer app.deinit();
    if (script_path) |sp| {
        var rbuf: [4096]u8 = undefined;
        var stdin = Io.File.stdin().readerStreaming(init.io, &rbuf);
        const script = if (std.mem.eql(u8, sp, "-"))
            try stdin.interface.allocRemaining(init.gpa, .limited(1 << 20))
        else
            try Io.Dir.cwd().readFileAlloc(init.io, sp, init.gpa, .limited(1 << 20));
        defer init.gpa.free(script);
        var buf: [4096]u8 = undefined;
        var fw: Io.File.Writer = .init(.stdout(), init.io, &buf);
        app.out = &fw.interface;
        var d: drive.Driver = .{ .app = app, .out = &fw.interface, .environ = init.environ_map };
        d.run(script);
        return if (d.failures == 0) 0 else 1;
    }
    var first = true;
    for (args[1..]) |a| {
        if (std.mem.startsWith(u8, a, "-psn_")) continue;
        if (first) app.open(a) else app.spawn(a);
        first = false;
    }
    app.run();
    return 0;
}

test "window fits the screen and keeps aspect" {
    const fit = fitWindow(1920, 1080, 1152, 720, 400);
    try std.testing.expectEqual(Size{ .w = 1152, .h = 648 }, fit);
    try std.testing.expectEqual(Size{ .w = 405, .h = 720 }, fitWindow(1080, 1920, 1152, 720, 400));
    try std.testing.expectEqual(Size{ .w = 800, .h = 600 }, fitWindow(800, 600, 1152, 720, 400));
    try std.testing.expectEqual(Size{ .w = 400, .h = 300 }, fitWindow(320, 240, 1152, 720, 400));
    try std.testing.expectEqual(Size{ .w = 640, .h = 360 }, fitWindow(0, 0, 1152, 720, 400));
    const tall = fitWindow(100, 1000, 1152, 720, 400);
    try std.testing.expectEqual(@as(i32, 720), tall.h);
    try std.testing.expectEqual(@as(i32, 72), tall.w);
    try std.testing.expectEqual(@as(i32, 480), coverSide(1152, 720));
    try std.testing.expectEqual(@as(i32, 240), coverSide(200, 900));
}

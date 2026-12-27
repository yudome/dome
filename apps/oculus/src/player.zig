const std = @import("std");
const builtin = @import("builtin");
const c = @import("c");
const gl = @import("gl.zig");

pub const Kind = enum { none, video, cover, audio };

pub const Track = struct {
    id: i64,
    label: [96]u8 = undefined,
    len: usize = 0,

    pub fn text(self: *const Track) []const u8 {
        return self.label[0..self.len];
    }
};

pub const Changes = packed struct {
    loaded: bool = false,
    reconfig: bool = false,
    state: bool = false,
    tracks: bool = false,
    seeked: bool = false,
    shutdown: bool = false,
    failed: bool = false,
};

const Prop = enum(u64) { time = 1, duration, pause, eof, volume, mute, speed, loop, sid, dwidth, dheight, tracks, title, idle };

pub var ev_wakeup: u32 = 0;
pub var ev_render: u32 = 0;
var wake_pending = std.atomic.Value(bool).init(false);
var render_pending = std.atomic.Value(bool).init(false);

fn push(kind: u32, flag: *std.atomic.Value(bool)) void {
    if (flag.swap(true, .acq_rel)) return;
    var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
    ev.type = kind;
    _ = c.SDL_PushEvent(&ev);
}

fn onWakeup(_: ?*anyopaque) callconv(.c) void {
    push(ev_wakeup, &wake_pending);
}

fn onRender(_: ?*anyopaque) callconv(.c) void {
    push(ev_render, &render_pending);
}

pub const Player = struct {
    h: *c.mpv_handle,
    rc: ?*c.mpv_render_context = null,
    time: f64 = 0,
    duration: f64 = 0,
    paused: bool = false,
    eof: bool = false,
    volume: f64 = 100,
    muted: bool = false,
    speed: f64 = 1,
    looping: bool = false,
    sid: i64 = 0,
    vw: i64 = 0,
    vh: i64 = 0,
    idle: bool = true,
    kind: Kind = .none,
    found: Kind = .none,
    found_w: i64 = 0,
    found_h: i64 = 0,
    ready: bool = false,
    got_loaded: bool = false,
    got_tracks: bool = false,
    requested: u32 = 0,
    started: u32 = 0,
    title_buf: [256]u8 = undefined,
    title_len: usize = 0,
    subs: [32]Track = undefined,
    sub_count: usize = 0,

    pub fn init() !Player {
        const h = c.mpv_create() orelse return error.Mpv;
        const opts = [_][2][*:0]const u8{
            .{ "vo", "libmpv" },
            .{ "profile", "fast" },
            .{ "demuxer-max-back-bytes", "8MiB" },
            .{ "load-stats-overlay", "no" },
            .{ "load-console", "no" },
            .{ "load-select", "no" },
            .{ "load-positioning", "no" },
            .{ "load-commands", "no" },
            .{ "load-context-menu", "no" },
            .{ "hwdec", "auto-safe" },
            .{ "keep-open", "yes" },
            .{ "idle", "yes" },
            .{ "osc", "no" },
            .{ "osd-level", "0" },
            .{ "input-default-bindings", "no" },
            .{ "input-vo-keyboard", "no" },
            .{ "input-media-keys", "no" },
            .{ "media-controls", "no" },
            .{ "terminal", "no" },
            .{ "ytdl", "no" },
            .{ "volume-max", "100" },
            .{ "sub-auto", "fuzzy" },
            .{ "cover-art-auto", "fuzzy" },
            .{ "audio-display", "embedded-first" },
            .{ "audio-client-name", "Oculus" },
        };
        for (opts) |o| _ = c.mpv_set_option_string(h, o[0], o[1]);
        if (std.c.getenv("OCULUS_MPV_LOG")) |_| {
            _ = c.mpv_set_option_string(h, "terminal", "yes");
            _ = c.mpv_set_option_string(h, "msg-level", "all=v");
        }
        if (c.mpv_initialize(h) < 0) return error.Mpv;
        const watch = [_]struct { Prop, [*:0]const u8, c.mpv_format }{
            .{ .time, "time-pos", c.MPV_FORMAT_DOUBLE },
            .{ .duration, "duration", c.MPV_FORMAT_DOUBLE },
            .{ .pause, "pause", c.MPV_FORMAT_FLAG },
            .{ .eof, "eof-reached", c.MPV_FORMAT_FLAG },
            .{ .volume, "volume", c.MPV_FORMAT_DOUBLE },
            .{ .mute, "mute", c.MPV_FORMAT_FLAG },
            .{ .speed, "speed", c.MPV_FORMAT_DOUBLE },
            .{ .loop, "loop-file", c.MPV_FORMAT_STRING },
            .{ .sid, "sid", c.MPV_FORMAT_STRING },
            .{ .dwidth, "dwidth", c.MPV_FORMAT_INT64 },
            .{ .dheight, "dheight", c.MPV_FORMAT_INT64 },
            .{ .tracks, "track-list", c.MPV_FORMAT_NODE },
            .{ .title, "media-title", c.MPV_FORMAT_STRING },
            .{ .idle, "idle-active", c.MPV_FORMAT_FLAG },
        };
        for (watch) |w| _ = c.mpv_observe_property(h, @backingInt(w[0]), w[1], w[2]);
        ev_wakeup = c.SDL_RegisterEvents(2);
        ev_render = ev_wakeup + 1;
        c.mpv_set_wakeup_callback(h, onWakeup, null);
        return .{ .h = h };
    }

    pub fn initRender(self: *Player, window: *c.SDL_Window) !void {
        var init_params: c.mpv_opengl_init_params = .{ .get_proc_address = gl.procAddress, .get_proc_address_ctx = null };
        var api = "opengl".*;
        var params: [4]c.mpv_render_param = undefined;
        var n: usize = 0;
        params[n] = .{ .type = c.MPV_RENDER_PARAM_API_TYPE, .data = &api };
        n += 1;
        params[n] = .{ .type = c.MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, .data = &init_params };
        n += 1;
        if (builtin.os.tag == .linux) {
            const props = c.SDL_GetWindowProperties(window);
            if (c.SDL_GetPointerProperty(props, c.SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER, null)) |wl| {
                params[n] = .{ .type = c.MPV_RENDER_PARAM_WL_DISPLAY, .data = wl };
                n += 1;
            } else if (c.SDL_GetPointerProperty(props, c.SDL_PROP_WINDOW_X11_DISPLAY_POINTER, null)) |x11| {
                params[n] = .{ .type = c.MPV_RENDER_PARAM_X11_DISPLAY, .data = x11 };
                n += 1;
            }
        }
        params[n] = .{ .type = c.MPV_RENDER_PARAM_INVALID, .data = null };
        var rc: ?*c.mpv_render_context = null;
        if (c.mpv_render_context_create(&rc, self.h, &params) < 0) return error.MpvRender;
        self.rc = rc;
        c.mpv_render_context_set_update_callback(rc, onRender, null);
    }

    pub fn deinit(self: *Player) void {
        if (self.rc) |rc| c.mpv_render_context_free(rc);
        c.mpv_terminate_destroy(self.h);
    }

    pub fn render(self: *Player, target: c.GLuint, w: i32, h: i32, block: bool) void {
        const rc = self.rc orelse return;
        var fbo: c.mpv_opengl_fbo = .{ .fbo = @intCast(target), .w = w, .h = h, .internal_format = 0 };
        var flip: c_int = 1;
        var wait: c_int = @intFromBool(block);
        var params = [_]c.mpv_render_param{
            .{ .type = c.MPV_RENDER_PARAM_OPENGL_FBO, .data = &fbo },
            .{ .type = c.MPV_RENDER_PARAM_FLIP_Y, .data = &flip },
            .{ .type = c.MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, .data = &wait },
            .{ .type = c.MPV_RENDER_PARAM_INVALID, .data = null },
        };
        _ = c.mpv_render_context_render(rc, &params);
    }

    pub fn swapped(self: *Player) void {
        if (self.rc) |rc| c.mpv_render_context_report_swap(rc);
    }

    pub fn frameReady(self: *Player) bool {
        render_pending.store(false, .release);
        const rc = self.rc orelse return false;
        return (c.mpv_render_context_update(rc) & c.MPV_RENDER_UPDATE_FRAME) != 0;
    }

    pub fn title(self: *const Player) []const u8 {
        return self.title_buf[0..self.title_len];
    }

    pub fn command(self: *Player, args: []const [*:0]const u8) void {
        var list: [8:null]?[*:0]const u8 = @splat(null);
        for (args, 0..) |a, i| list[i] = a;
        _ = c.mpv_command(self.h, @ptrCast(&list));
    }

    pub fn load(self: *Player, path: [*:0]const u8, start: f64) void {
        var buf: [64]u8 = undefined;
        const opt = std.mem.printSentinel(&buf, "start={d:.3}", .{start}, 0) catch unreachable;
        self.kind = .none;
        self.found = .none;
        self.found_w = 0;
        self.found_h = 0;
        self.ready = false;
        self.got_loaded = false;
        self.got_tracks = false;
        self.requested +%= 1;
        self.vw = 0;
        self.vh = 0;
        self.sub_count = 0;
        self.time = 0;
        self.duration = 0;
        self.eof = false;
        self.command(&.{ "loadfile", path, "replace", "-1", opt });
    }

    pub fn setFlag(self: *Player, name: [*:0]const u8, on: bool) void {
        var v: c_int = @intFromBool(on);
        _ = c.mpv_set_property(self.h, name, c.MPV_FORMAT_FLAG, &v);
    }

    pub fn setDouble(self: *Player, name: [*:0]const u8, value: f64) void {
        var v = value;
        _ = c.mpv_set_property(self.h, name, c.MPV_FORMAT_DOUBLE, &v);
    }

    pub fn setString(self: *Player, name: [*:0]const u8, value: [*:0]const u8) void {
        _ = c.mpv_set_property_string(self.h, name, value);
    }

    pub fn togglePause(self: *Player) void {
        if (self.eof and self.paused) {
            self.command(&.{ "seek", "0", "absolute" });
            self.setFlag("pause", false);
            return;
        }
        self.setFlag("pause", !self.paused);
    }

    pub fn seekBy(self: *Player, seconds: f64) void {
        var buf: [32]u8 = undefined;
        const s = std.mem.printSentinel(&buf, "{d:.3}", .{seconds}, 0) catch unreachable;
        self.command(&.{ "seek", s, "relative+exact" });
    }

    pub fn seekTo(self: *Player, seconds: f64, exact: bool) void {
        var buf: [32]u8 = undefined;
        const s = std.mem.printSentinel(&buf, "{d:.3}", .{@max(0, seconds)}, 0) catch unreachable;
        self.command(&.{ "seek", s, if (exact) "absolute+exact" else "absolute+keyframes" });
    }

    pub fn setVolume(self: *Player, v: f64) void {
        self.setDouble("volume", std.math.clamp(v, 0, 100));
        if (self.muted and v > 0) self.setFlag("mute", false);
    }

    pub fn setSub(self: *Player, id: i64) void {
        if (id <= 0) return self.setString("sid", "no");
        var buf: [24]u8 = undefined;
        const s = std.mem.printSentinel(&buf, "{d}", .{id}, 0) catch unreachable;
        self.setString("sid", s);
    }

    fn field(n: *const c.mpv_node, key: []const u8) ?*const c.mpv_node {
        if (n.format != c.MPV_FORMAT_NODE_MAP) return null;
        const l = n.u.list;
        for (0..@intCast(l.*.num)) |i| if (std.mem.eql(u8, std.mem.span(l.*.keys[i]), key)) return &l.*.values[i];
        return null;
    }

    fn text(n: *const c.mpv_node, key: []const u8) ?[]const u8 {
        const v = field(n, key) orelse return null;
        return if (v.format == c.MPV_FORMAT_STRING) std.mem.span(v.u.string) else null;
    }

    fn number(n: *const c.mpv_node, key: []const u8) f64 {
        const v = field(n, key) orelse return 0;
        return if (v.format == c.MPV_FORMAT_INT64) @floatFromInt(v.u.int64) else if (v.format == c.MPV_FORMAT_DOUBLE) v.u.double_ else 0;
    }

    fn yes(n: *const c.mpv_node, key: []const u8) bool {
        const v = field(n, key) orelse return false;
        return v.format == c.MPV_FORMAT_FLAG and v.u.flag != 0;
    }

    fn scanTracks(self: *Player, list: *const c.mpv_node) void {
        if (list.format != c.MPV_FORMAT_NODE_ARRAY) return;
        const l = list.u.list;
        const items: []const c.mpv_node = if (l.*.num > 0) l.*.values[0..@intCast(l.*.num)] else &.{};
        if (items.len > 0) self.got_tracks = true;
        var video = false;
        var cover = false;
        var audio = false;
        self.sub_count = 0;
        for (items) |*t| {
            const ty = text(t, "type") orelse continue;
            if (std.mem.eql(u8, ty, "audio")) {
                audio = true;
            } else if (std.mem.eql(u8, ty, "video")) {
                if (yes(t, "albumart") or yes(t, "image")) cover = true else video = true;
                if (self.found_w == 0) {
                    const par = number(t, "demux-par");
                    self.found_w = @intFromFloat(@round(number(t, "demux-w") * (if (par > 0) par else 1)));
                    self.found_h = @intFromFloat(number(t, "demux-h"));
                }
            } else if (std.mem.eql(u8, ty, "sub") and self.sub_count < self.subs.len) {
                var s: Track = .{ .id = @intFromFloat(number(t, "id")) };
                const tt = text(t, "title");
                const ll = text(t, "lang");
                const label = if (tt != null and ll != null)
                    std.mem.print(&s.label, "{s} ({s})", .{ tt.?, ll.? })
                else if (tt orelse ll) |x|
                    std.mem.print(&s.label, "{s}", .{x})
                else
                    std.mem.print(&s.label, "Track {d}", .{s.id});
                s.len = if (label) |x| x.len else |_| 0;
                self.subs[self.sub_count] = s;
                self.sub_count += 1;
            }
        }
        self.found = if (video) .video else if (!audio) .none else if (cover) .cover else .audio;
        if (self.ready) self.kind = self.found;
    }

    pub fn poll(self: *Player) Changes {
        wake_pending.store(false, .release);
        var ch: Changes = .{};
        while (true) {
            const ev = c.mpv_wait_event(self.h, 0);
            switch (ev.*.event_id) {
                c.MPV_EVENT_NONE => break,
                c.MPV_EVENT_SHUTDOWN => ch.shutdown = true,
                c.MPV_EVENT_START_FILE => self.started +%= 1,
                c.MPV_EVENT_FILE_LOADED => if (self.started == self.requested) {
                    self.got_loaded = true;
                },
                c.MPV_EVENT_VIDEO_RECONFIG => ch.reconfig = true,
                c.MPV_EVENT_END_FILE => {
                    const e: *c.mpv_event_end_file = @ptrCast(@alignCast(ev.*.data));
                    if (e.reason == c.MPV_END_FILE_REASON_ERROR and self.started == self.requested) ch.failed = true;
                },
                c.MPV_EVENT_PLAYBACK_RESTART => ch.seeked = true,
                c.MPV_EVENT_PROPERTY_CHANGE => {
                    const p: *c.mpv_event_property = @ptrCast(@alignCast(ev.*.data));
                    self.property(@fromBackingInt(@intCast(ev.*.reply_userdata)), p, &ch);
                },
                else => {},
            }
        }
        if (self.got_loaded and self.got_tracks and !self.ready) {
            ch.loaded = true;
            self.ready = true;
            self.kind = self.found;
            if (self.vw == 0) {
                self.vw = self.found_w;
                self.vh = self.found_h;
            }
            ch.tracks = true;
        }
        return ch;
    }

    fn property(self: *Player, which: Prop, p: *c.mpv_event_property, ch: *Changes) void {
        const data = p.data;
        const dbl: f64 = if (p.format == c.MPV_FORMAT_DOUBLE and data != null) @as(*f64, @ptrCast(@alignCast(data))).* else 0;
        const flag = p.format == c.MPV_FORMAT_FLAG and data != null and @as(*c_int, @ptrCast(@alignCast(data))).* != 0;
        const int: i64 = if (p.format == c.MPV_FORMAT_INT64 and data != null) @as(*i64, @ptrCast(@alignCast(data))).* else 0;
        const str: []const u8 = if (p.format == c.MPV_FORMAT_STRING and data != null) std.mem.span(@as(*[*:0]const u8, @ptrCast(@alignCast(data))).*) else "";
        ch.state = true;
        switch (which) {
            .time => self.time = dbl,
            .duration => self.duration = dbl,
            .pause => self.paused = flag,
            .eof => self.eof = flag,
            .volume => self.volume = dbl,
            .mute => self.muted = flag,
            .speed => self.speed = if (dbl > 0) dbl else 1,
            .loop => self.looping = str.len > 0 and !std.mem.eql(u8, str, "no"),
            .sid => self.sid = std.fmt.parseInt(i64, str, 10) catch 0,
            .dwidth => if (int > 0) {
                self.vw = int;
                ch.reconfig = true;
            },
            .dheight => if (int > 0) {
                self.vh = int;
                ch.reconfig = true;
            },
            .tracks => {
                if (p.format == c.MPV_FORMAT_NODE and data != null and self.started == self.requested) self.scanTracks(@ptrCast(@alignCast(data)));
                ch.tracks = true;
            },
            .title => {
                const n = @min(str.len, self.title_buf.len);
                @memcpy(self.title_buf[0..n], str[0..n]);
                self.title_len = n;
            },
            .idle => self.idle = flag,
        }
    }
};

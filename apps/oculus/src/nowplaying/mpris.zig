const std = @import("std");
const c = @import("c");
const command = @import("command.zig");

const Ptr = ?*const anyopaque;

const Entry = extern struct {
    head: u64,
    a: Ptr = null,
    b: Ptr = null,
    c: Ptr = null,
    d: Ptr = null,
    e: Ptr = null,
    f: Ptr = null,
};

extern const sd_bus_object_vtable_format: c_uint;

const emits_change: u64 = 1 << 5;
const constant: u64 = 1 << 4;
const object = "/org/mpris/MediaPlayer2";
const player_iface = "org.mpris.MediaPlayer2.Player";
const track_id = "/app/oculus/track";

const Getter = *const fn (?*c.sd_bus, [*c]const u8, [*c]const u8, [*c]const u8, ?*c.sd_bus_message, ?*anyopaque, [*c]c.sd_bus_error) callconv(.c) c_int;
const Method = *const fn (?*c.sd_bus_message, ?*anyopaque, [*c]c.sd_bus_error) callconv(.c) c_int;

fn start() Entry {
    return .{ .head = '<', .a = @ptrFromInt(@sizeOf(Entry)), .b = @ptrFromInt(1), .c = &sd_bus_object_vtable_format };
}

fn end() Entry {
    return .{ .head = '>' };
}

fn method(member: [*:0]const u8, sig: [*:0]const u8, handler: Method) Entry {
    return .{ .head = 'M', .a = member, .b = sig, .c = "", .d = handler, .f = "" };
}

fn prop(member: [*:0]const u8, sig: [*:0]const u8, flags: u64) Entry {
    return .{ .head = 'P' | (flags << 8), .a = member, .b = sig, .c = &get };
}

fn signal(member: [*:0]const u8, sig: [*:0]const u8) Entry {
    return .{ .head = 'S', .a = member, .b = sig, .c = "" };
}

const State = struct {
    title: [512:0]u8 = @splat(0),
    duration: f64 = 0,
    position: f64 = 0,
    at: u64 = 0,
    rate: f64 = 1,
    playing: bool = false,
    active: bool = false,
    volume: f64 = 100,
    looping: bool = false,
};

var bus: ?*c.sd_bus = null;
var mutex: std.atomic.Mutex = .unlocked;
var state: State = .{};
var dirty = std.atomic.Value(bool).init(false);
var seeked = std.atomic.Value(bool).init(false);
var stop = std.atomic.Value(bool).init(false);
var wake: [2]c_int = .{ -1, -1 };
var thread: ?std.Thread = null;

fn lock() void {
    while (!mutex.tryLock()) std.atomic.spinLoopHint();
}

fn snapshot() State {
    lock();
    defer mutex.unlock();
    return state;
}

fn position(s: State) f64 {
    if (!s.playing) return s.position;
    const dt: f64 = @floatFromInt(c.SDL_GetTicks() -| s.at);
    return @min(s.position + dt / 1000 * s.rate, if (s.duration > 0) s.duration else std.math.inf(f64));
}

fn get(_: ?*c.sd_bus, _: [*c]const u8, _: [*c]const u8, property: [*c]const u8, out: ?*c.sd_bus_message, _: ?*anyopaque, _: [*c]c.sd_bus_error) callconv(.c) c_int {
    const p = std.mem.span(@as([*:0]const u8, property));
    const s = snapshot();
    const eq = std.mem.eql;
    const yes: c_int = 1;
    if (eq(u8, p, "Identity")) return c.sd_bus_message_append(out, "s", "Oculus");
    if (eq(u8, p, "DesktopEntry")) return c.sd_bus_message_append(out, "s", "oculus");
    if (eq(u8, p, "SupportedUriSchemes")) return c.sd_bus_message_append(out, "as", @as(c_int, 1), "file");
    if (eq(u8, p, "SupportedMimeTypes")) return c.sd_bus_message_append(out, "as", @as(c_int, 0));
    if (eq(u8, p, "HasTrackList")) return c.sd_bus_message_append(out, "b", @as(c_int, 0));
    if (eq(u8, p, "PlaybackStatus")) return c.sd_bus_message_append(out, "s", @as([*:0]const u8, if (!s.active) "Stopped" else if (s.playing) "Playing" else "Paused"));
    if (eq(u8, p, "LoopStatus")) return c.sd_bus_message_append(out, "s", @as([*:0]const u8, if (s.looping) "Track" else "None"));
    if (eq(u8, p, "Rate")) return c.sd_bus_message_append(out, "d", s.rate);
    if (eq(u8, p, "Volume")) return c.sd_bus_message_append(out, "d", s.volume / 100);
    if (eq(u8, p, "Position")) return c.sd_bus_message_append(out, "x", @as(i64, @intFromFloat(position(s) * 1e6)));
    if (eq(u8, p, "MinimumRate")) return c.sd_bus_message_append(out, "d", @as(f64, 0.5));
    if (eq(u8, p, "MaximumRate")) return c.sd_bus_message_append(out, "d", @as(f64, 2));
    if (eq(u8, p, "Metadata")) {
        if (!s.active) return c.sd_bus_message_append(out, "a{sv}", @as(c_int, 1), "mpris:trackid", "o", "/org/mpris/MediaPlayer2/TrackList/NoTrack");
        return c.sd_bus_message_append(out, "a{sv}", @as(c_int, 3), "mpris:trackid", "o", track_id, "xesam:title", "s", @as([*:0]const u8, &s.title), "mpris:length", "x", @as(i64, @intFromFloat(s.duration * 1e6)));
    }
    return c.sd_bus_message_append(out, "b", yes);
}

fn reply(m: ?*c.sd_bus_message) c_int {
    return c.sd_bus_reply_method_return(m, null);
}

fn on(comptime cmd: command.Command) Method {
    return struct {
        fn f(m: ?*c.sd_bus_message, _: ?*anyopaque, _: [*c]c.sd_bus_error) callconv(.c) c_int {
            command.send(cmd, 0);
            return reply(m);
        }
    }.f;
}

fn onSeek(m: ?*c.sd_bus_message, _: ?*anyopaque, _: [*c]c.sd_bus_error) callconv(.c) c_int {
    var offset: i64 = 0;
    if (c.sd_bus_message_read(m, "x", &offset) >= 0) command.send(.seek_by, @as(f64, @floatFromInt(offset)) / 1e6);
    return reply(m);
}

fn onSetPosition(m: ?*c.sd_bus_message, _: ?*anyopaque, _: [*c]c.sd_bus_error) callconv(.c) c_int {
    var track: [*c]const u8 = null;
    var pos: i64 = 0;
    if (c.sd_bus_message_read(m, "ox", &track, &pos) >= 0) command.send(.seek_to, @as(f64, @floatFromInt(pos)) / 1e6);
    return reply(m);
}

fn onOpen(m: ?*c.sd_bus_message, _: ?*anyopaque, _: [*c]c.sd_bus_error) callconv(.c) c_int {
    return reply(m);
}

const root_vtable = [_]Entry{
    start(),
    method("Raise", "", on(.raise)),
    method("Quit", "", on(.quit)),
    prop("CanQuit", "b", constant),
    prop("CanRaise", "b", constant),
    prop("HasTrackList", "b", constant),
    prop("Identity", "s", constant),
    prop("DesktopEntry", "s", constant),
    prop("SupportedUriSchemes", "as", constant),
    prop("SupportedMimeTypes", "as", constant),
    end(),
};

const player_vtable = [_]Entry{
    start(),
    method("Next", "", on(.next)),
    method("Previous", "", on(.prev)),
    method("Pause", "", on(.pause)),
    method("PlayPause", "", on(.toggle)),
    method("Stop", "", on(.stop)),
    method("Play", "", on(.play)),
    method("Seek", "x", onSeek),
    method("SetPosition", "ox", onSetPosition),
    method("OpenUri", "s", onOpen),
    signal("Seeked", "x"),
    prop("PlaybackStatus", "s", emits_change),
    prop("LoopStatus", "s", emits_change),
    prop("Rate", "d", emits_change),
    prop("Metadata", "a{sv}", emits_change),
    prop("Volume", "d", emits_change),
    prop("Position", "x", 0),
    prop("MinimumRate", "d", constant),
    prop("MaximumRate", "d", constant),
    prop("CanGoNext", "b", constant),
    prop("CanGoPrevious", "b", constant),
    prop("CanPlay", "b", constant),
    prop("CanPause", "b", constant),
    prop("CanSeek", "b", constant),
    prop("CanControl", "b", constant),
    end(),
};

fn loop() void {
    const b = bus.?;
    while (!stop.load(.acquire)) {
        while (c.sd_bus_process(b, null) > 0) {}
        if (dirty.swap(false, .acq_rel)) {
            _ = c.sd_bus_emit_properties_changed(b, object, player_iface, "PlaybackStatus", "Metadata", "Rate", "Volume", "LoopStatus", @as(?*anyopaque, null));
        }
        if (seeked.swap(false, .acq_rel)) {
            _ = c.sd_bus_emit_signal(b, object, player_iface, "Seeked", "x", @as(i64, @intFromFloat(position(snapshot()) * 1e6)));
        }
        _ = c.sd_bus_flush(b);
        var fds = [2]c.struct_pollfd{
            .{ .fd = c.sd_bus_get_fd(b), .events = @intCast(c.sd_bus_get_events(b)), .revents = 0 },
            .{ .fd = wake[0], .events = c.POLLIN, .revents = 0 },
        };
        var until: u64 = 0;
        var timeout: c_int = -1;
        if (c.sd_bus_get_timeout(b, &until) >= 0 and until != std.math.maxInt(u64)) {
            var ts: c.struct_timespec = undefined;
            _ = c.clock_gettime(c.CLOCK_MONOTONIC, &ts);
            const now: u64 = @as(u64, @intCast(ts.tv_sec)) * 1_000_000 + @as(u64, @intCast(ts.tv_nsec)) / 1000;
            timeout = @intCast(@min((until -| now) / 1000 + 1, std.math.maxInt(c_int)));
        }
        _ = c.poll(&fds, 2, timeout);
        if (fds[1].revents != 0) {
            var drain: [64]u8 = undefined;
            _ = c.read(wake[0], &drain, drain.len);
        }
    }
}

pub fn init() void {
    command.register();
    var b: ?*c.sd_bus = null;
    if (c.sd_bus_open_user(&b) < 0) return;
    var name: [96]u8 = undefined;
    const z = std.mem.printSentinel(&name, "org.mpris.MediaPlayer2.oculus.instance{d}", .{c.getpid()}, 0) catch return;
    if (c.sd_bus_add_object_vtable(b, null, object, "org.mpris.MediaPlayer2", @ptrCast(&root_vtable), null) < 0 or
        c.sd_bus_add_object_vtable(b, null, object, player_iface, @ptrCast(&player_vtable), null) < 0 or
        c.sd_bus_request_name(b, z.ptr, 0) < 0 or
        c.pipe(&wake) != 0)
    {
        _ = c.sd_bus_flush_close_unref(b);
        return;
    }
    bus = b;
    thread = std.Thread.spawn(.{}, loop, .{}) catch null;
}

fn poke() void {
    if (wake[1] >= 0) _ = c.write(wake[1], "x", 1);
}

pub fn update(info: command.Info) void {
    if (bus == null) return;
    lock();
    const was = state.position;
    const n = @min(info.title.len, state.title.len);
    @memcpy(state.title[0..n], info.title[0..n]);
    state.title[n] = 0;
    state.duration = info.duration;
    state.position = info.position;
    state.at = c.SDL_GetTicks();
    state.rate = info.rate;
    state.playing = info.playing and info.active;
    state.active = info.active;
    state.volume = info.volume;
    state.looping = info.looping;
    mutex.unlock();
    dirty.store(true, .release);
    if (@abs(was - info.position) > 1) seeked.store(true, .release);
    poke();
}

pub fn deinit() void {
    const b = bus orelse return;
    stop.store(true, .release);
    poke();
    if (thread) |t| t.join();
    _ = c.sd_bus_flush_close_unref(b);
    bus = null;
}

pub fn readback(buf: []u8) []const u8 {
    if (bus == null) return "off";
    const s = snapshot();
    return std.mem.print(buf, "title={s} rate={d} duration={d:.1} playing={}", .{ std.mem.sliceTo(&s.title, 0), s.rate, s.duration, s.playing }) catch "";
}

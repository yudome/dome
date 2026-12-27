const std = @import("std");
const c = @import("c");
const objc = @import("../objc.zig");
const command = @import("command.zig");
const Id = objc.Id;

extern var MPMediaItemPropertyTitle: Id;
extern var MPMediaItemPropertyPlaybackDuration: Id;
extern var MPNowPlayingInfoPropertyElapsedPlaybackTime: Id;
extern var MPNowPlayingInfoPropertyPlaybackRate: Id;
extern var MPNowPlayingInfoPropertyMediaType: Id;

const Handler = *const fn (Id, c.SEL, Id) callconv(.c) i64;

fn on(comptime cmd: command.Command) Handler {
    return struct {
        fn f(_: Id, _: c.SEL, _: Id) callconv(.c) i64 {
            command.send(cmd, 0);
            return 0;
        }
    }.f;
}

fn onPosition(_: Id, _: c.SEL, ev: Id) callconv(.c) i64 {
    command.send(.seek_to, objc.send(f64, ev, "positionTime", .{}));
    return 0;
}

fn onSkip(_: Id, _: c.SEL, ev: Id) callconv(.c) i64 {
    command.send(.seek_by, objc.send(f64, ev, "interval", .{}));
    return 0;
}

fn onSkipBack(_: Id, _: c.SEL, ev: Id) callconv(.c) i64 {
    command.send(.seek_by, -objc.send(f64, ev, "interval", .{}));
    return 0;
}

var target: Id = null;
var center: Id = null;

pub fn init() void {
    command.register();
    const pool = objc.pushPool();
    defer objc.popPool(pool);
    const base: ?*c.struct_objc_class = @ptrCast(c.objc_getClass("NSObject"));
    const cls = c.objc_allocateClassPair(base, "OculusRemoteTarget", 0) orelse return;
    const methods = [_]struct { [*:0]const u8, Handler }{
        .{ "play:", on(.play) },
        .{ "pause:", on(.pause) },
        .{ "toggle:", on(.toggle) },
        .{ "stop:", on(.stop) },
        .{ "next:", on(.next) },
        .{ "prev:", on(.prev) },
        .{ "position:", onPosition },
        .{ "skipForward:", onSkip },
        .{ "skipBackward:", onSkipBack },
    };
    for (methods) |m| _ = c.class_addMethod(cls, objc.sel(m[0]), @ptrCast(m[1]), "q@:@");
    c.objc_registerClassPair(cls);
    target = objc.send(Id, objc.send(Id, @as(Id, @ptrCast(cls)), "alloc", .{}), "init", .{});
    const commands = objc.send(Id, objc.class("MPRemoteCommandCenter"), "sharedCommandCenter", .{});
    const wire = [_]struct { [*:0]const u8, [*:0]const u8 }{
        .{ "playCommand", "play:" },
        .{ "pauseCommand", "pause:" },
        .{ "togglePlayPauseCommand", "toggle:" },
        .{ "stopCommand", "stop:" },
        .{ "nextTrackCommand", "next:" },
        .{ "previousTrackCommand", "prev:" },
        .{ "changePlaybackPositionCommand", "position:" },
        .{ "skipForwardCommand", "skipForward:" },
        .{ "skipBackwardCommand", "skipBackward:" },
    };
    for (wire) |w| {
        const cmd = objc.send(Id, commands, w[0], .{});
        objc.send(void, cmd, "setEnabled:", .{true});
        _ = objc.send(void, cmd, "addTarget:action:", .{ target, objc.sel(w[1]) });
    }
    const intervals = objc.send(Id, objc.class("NSArray"), "arrayWithObject:", .{objc.number(10)});
    objc.send(void, objc.send(Id, commands, "skipForwardCommand", .{}), "setPreferredIntervals:", .{intervals});
    objc.send(void, objc.send(Id, commands, "skipBackwardCommand", .{}), "setPreferredIntervals:", .{intervals});
    center = objc.send(Id, objc.class("MPNowPlayingInfoCenter"), "defaultCenter", .{});
}

pub fn update(info: command.Info) void {
    if (center == null) return;
    const pool = objc.pushPool();
    defer objc.popPool(pool);
    if (!info.active) {
        objc.send(void, center, "setNowPlayingInfo:", .{@as(Id, null)});
        objc.send(void, center, "setPlaybackState:", .{@as(u64, 3)});
        return;
    }
    var buf: [512]u8 = undefined;
    const title: [:0]const u8 = std.mem.printSentinel(&buf, "{s}", .{info.title}, 0) catch "Oculus";
    const dict = objc.send(Id, objc.class("NSMutableDictionary"), "dictionary", .{});
    const set = struct {
        fn f(d: Id, key: Id, value: Id) void {
            if (key == null or value == null) return;
            objc.send(void, d, "setObject:forKey:", .{ value, key });
        }
    }.f;
    set(dict, MPMediaItemPropertyTitle, objc.string(title));
    set(dict, MPMediaItemPropertyPlaybackDuration, objc.number(info.duration));
    set(dict, MPNowPlayingInfoPropertyElapsedPlaybackTime, objc.number(info.position));
    set(dict, MPNowPlayingInfoPropertyPlaybackRate, objc.number(if (info.playing) info.rate else 0));
    set(dict, MPNowPlayingInfoPropertyMediaType, objc.number(if (info.video) 2 else 1));
    objc.send(void, center, "setNowPlayingInfo:", .{dict});
    objc.send(void, center, "setPlaybackState:", .{@as(u64, if (info.playing) 1 else 2)});
}

pub fn deinit() void {
    if (center != null) update(.{ .title = "", .duration = 0, .position = 0, .rate = 0, .playing = false, .active = false, .video = false, .volume = 0, .looping = false });
}

pub fn readback(buf: []u8) []const u8 {
    if (center == null) return "off";
    const pool = objc.pushPool();
    defer objc.popPool(pool);
    const info = objc.send(Id, center, "nowPlayingInfo", .{}) orelse return "empty";
    const title = objc.send(Id, info, "objectForKey:", .{MPMediaItemPropertyTitle});
    const rate = objc.send(Id, info, "objectForKey:", .{MPNowPlayingInfoPropertyPlaybackRate});
    const duration = objc.send(Id, info, "objectForKey:", .{MPMediaItemPropertyPlaybackDuration});
    const cstr = if (title != null) objc.send(?[*:0]const u8, title, "UTF8String", .{}) else null;
    const r = if (rate != null) objc.send(f64, rate, "doubleValue", .{}) else -1;
    const d = if (duration != null) objc.send(f64, duration, "doubleValue", .{}) else -1;
    const state = objc.send(u64, center, "playbackState", .{});
    return std.mem.print(buf, "title={s} rate={d} duration={d:.1} state={d}", .{ if (cstr) |t| std.mem.span(t) else "", r, d, state }) catch "";
}

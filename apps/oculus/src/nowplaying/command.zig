const std = @import("std");
const c = @import("c");

pub const Command = enum(i32) { play, pause, toggle, stop, next, prev, seek_to, seek_by, raise, quit };

pub var event: u32 = 0;

pub fn register() void {
    if (event == 0) event = c.SDL_RegisterEvents(1);
}

pub fn send(cmd: Command, value: f64) void {
    var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
    ev.type = event;
    ev.user.code = @backingInt(cmd);
    ev.user.data1 = @ptrFromInt(@as(usize, @bitCast(value)));
    _ = c.SDL_PushEvent(&ev);
}

pub fn decode(ev: *const c.SDL_Event) struct { Command, f64 } {
    return .{ @fromBackingInt(@intCast(ev.user.code)), @bitCast(@intFromPtr(ev.user.data1)) };
}

pub const Info = struct {
    title: []const u8,
    duration: f64,
    position: f64,
    rate: f64,
    playing: bool,
    active: bool,
    video: bool,
    volume: f64,
    looping: bool,
};

const c = @import("c");

pub const Id = ?*anyopaque;

extern fn objc_msgSend() void;
extern fn objc_msgSend_stret() void;

pub const Rect = extern struct { x: f64, y: f64, w: f64, h: f64 };

pub fn rect(target: Id, name: [*:0]const u8) Rect {
    if (@import("builtin").cpu.arch == .x86_64) {
        var out: Rect = undefined;
        @as(*const fn (*Rect, Id, c.SEL) callconv(.c) void, @ptrCast(&objc_msgSend_stret))(&out, target, sel(name));
        return out;
    }
    return send(Rect, target, name, .{});
}
extern fn objc_autoreleasePoolPush() ?*anyopaque;
extern fn objc_autoreleasePoolPop(pool: ?*anyopaque) void;

pub fn class(name: [*:0]const u8) Id {
    return @ptrCast(c.objc_getClass(name));
}

pub fn sel(name: [*:0]const u8) c.SEL {
    return c.sel_registerName(name);
}

pub fn send(comptime R: type, target: Id, name: [*:0]const u8, args: anytype) R {
    const s = sel(name);
    const types = @typeInfo(@TypeOf(args)).@"struct".field_types;
    const f = &objc_msgSend;
    return switch (types.len) {
        0 => @as(*const fn (Id, c.SEL) callconv(.c) R, @ptrCast(f))(target, s),
        1 => @as(*const fn (Id, c.SEL, types[0]) callconv(.c) R, @ptrCast(f))(target, s, args[0]),
        2 => @as(*const fn (Id, c.SEL, types[0], types[1]) callconv(.c) R, @ptrCast(f))(target, s, args[0], args[1]),
        3 => @as(*const fn (Id, c.SEL, types[0], types[1], types[2]) callconv(.c) R, @ptrCast(f))(target, s, args[0], args[1], args[2]),
        4 => @as(*const fn (Id, c.SEL, types[0], types[1], types[2], types[3]) callconv(.c) R, @ptrCast(f))(target, s, args[0], args[1], args[2], args[3]),
        else => @compileError("too many arguments"),
    };
}

pub fn string(s: [*:0]const u8) Id {
    return send(Id, class("NSString"), "stringWithUTF8String:", .{s});
}

pub fn number(v: f64) Id {
    return send(Id, class("NSNumber"), "numberWithDouble:", .{v});
}

pub fn pushPool() ?*anyopaque {
    return objc_autoreleasePoolPush();
}

pub fn popPool(p: ?*anyopaque) void {
    objc_autoreleasePoolPop(p);
}

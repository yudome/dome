const c = @import("c");
const objc = @import("objc.zig");
const Id = objc.Id;

pub const top_inset: f32 = 28;

pub fn titlebarHeight(window: *c.SDL_Window) f32 {
    const win = nsWindow(window) orelse return top_inset;
    const frame = objc.rect(win, "frame");
    const content = objc.rect(win, "contentLayoutRect");
    const h: f32 = @floatCast(frame.h - content.h);
    return if (h > 10 and h < 80) h else top_inset;
}

pub fn trackMouse(window: *c.SDL_Window) void {
    const win = nsWindow(window) orelse return;
    const view = objc.send(Id, win, "contentView", .{}) orelse return;
    const options: u64 = 0x01 | 0x02 | 0x80 | 0x200;
    const area = objc.send(Id, objc.send(Id, objc.class("NSTrackingArea"), "alloc", .{}), "initWithRect:options:owner:userInfo:", .{ objc.Rect{ .x = 0, .y = 0, .w = 0, .h = 0 }, options, view, @as(Id, null) });
    objc.send(void, view, "addTrackingArea:", .{area});
}

const full_size_content: u64 = 1 << 15;

fn nsWindow(window: *c.SDL_Window) Id {
    return c.SDL_GetPointerProperty(c.SDL_GetWindowProperties(window), c.SDL_PROP_WINDOW_COCOA_WINDOW_POINTER, null);
}

fn titlebar(win: Id) Id {
    const close = objc.send(Id, win, "standardWindowButton:", .{@as(u64, 0)});
    if (close == null) return null;
    return objc.send(Id, close, "superview", .{});
}

pub fn setup(window: *c.SDL_Window) void {
    const win = nsWindow(window) orelse return;
    const mask = objc.send(u64, win, "styleMask", .{});
    if (mask & full_size_content == 0) objc.send(void, win, "setStyleMask:", .{mask | full_size_content});
    objc.send(void, win, "setTitlebarAppearsTransparent:", .{true});
    objc.send(void, win, "setTitleVisibility:", .{@as(i64, 0)});
    objc.send(void, win, "setMovableByWindowBackground:", .{false});
    if (titlebar(win)) |bar| objc.send(void, bar, "setAlphaValue:", .{if (shown) @as(f64, 1) else 0});
}

var shown = false;

pub fn showChrome(window: *c.SDL_Window, visible: bool) void {
    if (visible == shown) return;
    shown = visible;
    const win = nsWindow(window) orelse return;
    const bar = titlebar(win) orelse return;
    const pool = objc.pushPool();
    defer objc.popPool(pool);
    const animator = objc.send(Id, bar, "animator", .{});
    objc.send(void, animator, "setAlphaValue:", .{if (visible) @as(f64, 1) else 0});
}

pub fn early() void {
    const defaults = objc.send(Id, objc.class("NSUserDefaults"), "standardUserDefaults", .{});
    objc.send(void, defaults, "setBool:forKey:", .{ true, objc.string("ApplePersistenceIgnoreState") });
    objc.send(void, defaults, "setBool:forKey:", .{ false, objc.string("NSQuitAlwaysKeepsWindows") });
}

pub fn activate() void {
    const app = objc.send(Id, objc.class("NSApplication"), "sharedApplication", .{});
    objc.send(void, app, "activateIgnoringOtherApps:", .{true});
}

pub fn startDrag(window: *c.SDL_Window) void {
    const win = nsWindow(window) orelse return;
    const app = objc.send(Id, objc.class("NSApplication"), "sharedApplication", .{});
    const ev = objc.send(Id, app, "currentEvent", .{}) orelse return;
    objc.send(void, win, "performWindowDragWithEvent:", .{ev});
}

pub fn reveal(path: [*:0]const u8) void {
    const pool = objc.pushPool();
    defer objc.popPool(pool);
    const url = objc.send(Id, objc.class("NSURL"), "fileURLWithPath:", .{objc.string(path)});
    const list = objc.send(Id, objc.class("NSArray"), "arrayWithObject:", .{url});
    const ws = objc.send(Id, objc.class("NSWorkspace"), "sharedWorkspace", .{});
    objc.send(void, ws, "activateFileViewerSelectingURLs:", .{list});
}

extern fn CFAbsoluteTimeGetCurrent() f64;
extern fn CFRunLoopGetMain() ?*anyopaque;
extern fn CFRunLoopTimerCreate(allocator: ?*anyopaque, fire: f64, interval: f64, flags: u64, order: i64, callout: *const fn (?*anyopaque, ?*anyopaque) callconv(.c) void, context: ?*const TimerContext) ?*anyopaque;
extern fn CFRunLoopAddTimer(loop: ?*anyopaque, timer: ?*anyopaque, mode: ?*anyopaque) void;
extern fn CFRunLoopTimerInvalidate(timer: ?*anyopaque) void;
extern fn CFRelease(ref: ?*anyopaque) void;
extern var kCFRunLoopCommonModes: ?*anyopaque;

const TimerContext = extern struct {
    version: i64 = 0,
    info: ?*anyopaque,
    retain: ?*anyopaque = null,
    release: ?*anyopaque = null,
    copy_description: ?*anyopaque = null,
};

pub const LiveTick = *const fn (?*anyopaque) bool;

var live_timer: ?*anyopaque = null;
var live_tick: ?LiveTick = null;

fn fire(_: ?*anyopaque, info: ?*anyopaque) callconv(.c) void {
    const tick = live_tick orelse return;
    if (!tick(info)) stopLive();
}

pub fn startLive(tick: LiveTick, info: ?*anyopaque) void {
    if (live_timer != null) return;
    live_tick = tick;
    const ctx: TimerContext = .{ .info = info };
    live_timer = CFRunLoopTimerCreate(null, CFAbsoluteTimeGetCurrent(), 1.0 / 60.0, 0, 0, fire, &ctx);
    CFRunLoopAddTimer(CFRunLoopGetMain(), live_timer, kCFRunLoopCommonModes);
}

pub fn stopLive() void {
    const t = live_timer orelse return;
    CFRunLoopTimerInvalidate(t);
    CFRelease(t);
    live_timer = null;
}

pub fn inLiveResize(window: *c.SDL_Window) bool {
    const win = nsWindow(window) orelse return false;
    return objc.send(bool, win, "inLiveResize", .{});
}

extern fn IOSurfaceCreate(props: Id) ?*anyopaque;
extern fn IOSurfaceIsInUse(surface: ?*anyopaque) bool;
extern fn CGLGetCurrentContext() ?*anyopaque;
extern fn CGLTexImageIOSurface2D(ctx: ?*anyopaque, target: c.GLenum, internal: c.GLenum, w: c.GLsizei, h: c.GLsizei, format: c.GLenum, ty: c.GLenum, surface: ?*anyopaque, plane: c.GLuint) c_int;
extern var kIOSurfaceWidth: Id;
extern var kIOSurfaceHeight: Id;
extern var kIOSurfaceBytesPerElement: Id;
extern var kIOSurfacePixelFormat: Id;

const Affine = extern struct { a: f64, b: f64, c: f64, d: f64, tx: f64, ty: f64 };

const Surface = struct {
    io: ?*anyopaque = null,
    tex: c.GLuint = 0,
    fbo: c.GLuint = 0,
    w: c_int = 0,
    h: c_int = 0,

    fn ensure(self: *Surface, w: c_int, h: c_int) void {
        if (self.io != null and self.w == w and self.h == h) return;
        if (self.io != null) {
            c.glDeleteFramebuffers(1, &self.fbo);
            c.glDeleteTextures(1, &self.tex);
            CFRelease(self.io);
        }
        const pool = objc.pushPool();
        defer objc.popPool(pool);
        const props = objc.send(Id, objc.class("NSMutableDictionary"), "dictionary", .{});
        const pairs = [_]struct { Id, f64 }{ .{ kIOSurfaceWidth, @floatFromInt(w) }, .{ kIOSurfaceHeight, @floatFromInt(h) }, .{ kIOSurfaceBytesPerElement, 4 }, .{ kIOSurfacePixelFormat, 0x42475241 } };
        for (pairs) |p| objc.send(void, props, "setObject:forKey:", .{ objc.send(Id, objc.class("NSNumber"), "numberWithInt:", .{@as(c_int, @intFromFloat(p[1]))}), p[0] });
        self.io = IOSurfaceCreate(props);
        self.w = w;
        self.h = h;
        c.glGenTextures(1, &self.tex);
        c.glBindTexture(c.GL_TEXTURE_RECTANGLE, self.tex);
        _ = CGLTexImageIOSurface2D(CGLGetCurrentContext(), c.GL_TEXTURE_RECTANGLE, c.GL_RGBA8, w, h, c.GL_BGRA, c.GL_UNSIGNED_INT_8_8_8_8_REV, self.io, 0);
        c.glGenFramebuffers(1, &self.fbo);
        c.glBindFramebuffer(c.GL_FRAMEBUFFER, self.fbo);
        c.glFramebufferTexture2D(c.GL_FRAMEBUFFER, c.GL_COLOR_ATTACHMENT0, c.GL_TEXTURE_RECTANGLE, self.tex, 0);
    }
};

var surfaces: [3]Surface = .{ .{}, .{}, .{} };
var current: usize = 0;
var on_screen: usize = 3;
var layer: Id = null;

pub fn presentInit(window: *c.SDL_Window) void {
    const win = nsWindow(window) orelse return;
    const view = objc.send(Id, win, "contentView", .{}) orelse return;
    objc.send(void, view, "setWantsLayer:", .{true});
    layer = objc.send(Id, objc.send(Id, objc.class("CALayer"), "alloc", .{}), "init", .{});
    objc.send(void, layer, "setOpaque:", .{true});
    objc.send(void, layer, "setAutoresizingMask:", .{@as(u32, 2 | 16)});
    objc.send(void, layer, "setContentsGravity:", .{objc.string("resize")});
    objc.send(void, layer, "setAffineTransform:", .{Affine{ .a = 1, .b = 0, .c = 0, .d = -1, .tx = 0, .ty = 0 }});
    objc.send(void, layer, "setFrame:", .{objc.rect(view, "bounds")});
    objc.send(void, objc.send(Id, view, "layer", .{}), "addSublayer:", .{layer});
}

pub fn target(w: c_int, h: c_int) c.GLuint {
    current = for (surfaces, 0..) |s, i| {
        if (i != on_screen and s.io != null and !IOSurfaceIsInUse(s.io)) break i;
    } else for (surfaces, 0..) |s, i| {
        if (s.io == null) break i;
    } else (on_screen + 1) % surfaces.len;
    const s = &surfaces[current];
    s.ensure(w, h);
    return s.fbo;
}

pub fn present() void {
    if (layer == null) return;
    c.glFinish();
    const ca = objc.class("CATransaction");
    objc.send(void, ca, "begin", .{});
    objc.send(void, ca, "setDisableActions:", .{true});
    objc.send(void, layer, "setContents:", .{surfaces[current].io});
    objc.send(void, ca, "commit", .{});
    on_screen = current;
}

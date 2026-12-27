const std = @import("std");
const builtin = @import("builtin");
const c = @import("c");
const Io = std.Io;

pub const width_px = 320;
const slots = 96;

pub var event: u32 = 0;

const Slot = struct {
    bucket: i64 = -1,
    gen: u32 = 0,
    w: u32 = 0,
    h: u32 = 0,
    used: u64 = 0,
    px: []u8 = &.{},
};

pub const Thumbs = struct {
    gpa: std.mem.Allocator,
    io: Io,
    mutex: Io.Mutex = .init,
    cond: Io.Condition = .init,
    thread: ?std.Thread = null,
    path: [4096:0]u8 = undefined,
    gen: u32 = 0,
    want: ?i64 = null,
    ahead: [8]i64 = undefined,
    ahead_n: usize = 0,
    stop: bool = false,
    step: f64 = 0,
    duration: f64 = 0,
    available: bool = false,
    tick: u64 = 0,
    cache: [slots]Slot = @splat(.{}),

    pub fn start(self: *Thumbs) void {
        event = c.SDL_RegisterEvents(1);
        self.thread = std.Thread.spawn(.{}, worker, .{self}) catch null;
    }

    pub fn deinit(self: *Thumbs) void {
        self.mutex.lockUncancelable(self.io);
        self.stop = true;
        self.cond.signal(self.io);
        self.mutex.unlock(self.io);
        if (self.thread) |t| t.join();
        for (&self.cache) |*s| if (s.px.len > 0) self.gpa.free(s.px);
    }

    pub fn open(self: *Thumbs, path: []const u8, duration: f64) void {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        const n = @min(path.len, self.path.len - 1);
        @memcpy(self.path[0..n], path[0..n]);
        self.path[n] = 0;
        self.gen +%= 1;
        self.want = null;
        self.ahead_n = 0;
        self.available = false;
        self.step = @max(2.0, duration / 300.0);
        self.duration = duration;
        self.cond.signal(self.io);
    }

    pub fn bucketOf(self: *Thumbs, t: f64) i64 {
        if (self.step <= 0) return 0;
        return @intFromFloat(@floor(@max(0, t) / self.step));
    }

    pub fn ready(self: *Thumbs) bool {
        return self.available;
    }

    pub fn with(self: *Thumbs, t: f64, ctx: anytype, comptime use: fn (@TypeOf(ctx), i64, u32, u32, []const u8) void) bool {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        const b = self.bucketOf(t);
        var near: ?*Slot = null;
        for (&self.cache) |*s| {
            if (s.gen != self.gen or s.bucket < 0) continue;
            if (near == null or @abs(s.bucket - b) < @abs(near.?.bucket - b)) near = s;
        }
        const exact = near != null and near.?.bucket == b;
        if (!exact and (self.want == null or self.want.? != b)) {
            self.want = b;
            self.cond.signal(self.io);
        }
        const s = near orelse return false;
        self.tick += 1;
        s.used = self.tick;
        use(ctx, s.bucket, s.w, s.h, s.px[0 .. s.w * s.h * 4]);
        return exact;
    }

    fn cached(self: *Thumbs, b: i64) bool {
        for (&self.cache) |*s| if (s.gen == self.gen and s.bucket == b) return true;
        return false;
    }

    fn next(self: *Thumbs) ?i64 {
        if (self.want) |b| {
            self.want = null;
            const offsets = [_]i64{ 1, -1, 2, -2, 3, 4, 5, 6 };
            self.ahead_n = 0;
            for (offsets) |o| {
                self.ahead[self.ahead_n] = b + o;
                self.ahead_n += 1;
            }
            std.mem.reverse(i64, self.ahead[0..self.ahead_n]);
            return b;
        }
        while (self.ahead_n > 0) {
            self.ahead_n -= 1;
            const b = self.ahead[self.ahead_n];
            if (b >= 0 and @as(f64, @floatFromInt(b)) * self.step < self.duration and !self.cached(b)) return b;
        }
        return null;
    }

    fn worker(self: *Thumbs) void {
        if (builtin.os.tag == .macos) {
            _ = c.pthread_set_qos_class_self_np(c.QOS_CLASS_UTILITY, 0);
        } else {
            _ = c.setpriority(c.PRIO_PROCESS, 0, 19);
        }
        var dec: ?Decoder = null;
        var opened: u32 = 0;
        self.mutex.lockUncancelable(self.io);
        while (!self.stop) {
            if (self.gen != opened) {
                opened = self.gen;
                var path: [4096:0]u8 = undefined;
                @memcpy(&path, &self.path);
                self.mutex.unlock(self.io);
                if (dec) |*d| d.close();
                dec = Decoder.open(&path);
                self.mutex.lockUncancelable(self.io);
                if (self.gen == opened) self.available = dec != null;
                continue;
            }
            const b = self.next() orelse {
                self.cond.waitUncancelable(self.io, &self.mutex);
                continue;
            };
            if (dec == null) continue;
            const t = (@as(f64, @floatFromInt(b)) + 0.5) * self.step;
            self.mutex.unlock(self.io);
            var w: u32 = 0;
            var h: u32 = 0;
            const frame = dec.?.grab(self.gpa, t, &w, &h);
            self.mutex.lockUncancelable(self.io);
            const px = frame orelse continue;
            if (self.gen != opened) {
                self.gpa.free(px);
                continue;
            }
            var victim = &self.cache[0];
            for (&self.cache) |*s| {
                if (s.gen != self.gen) {
                    victim = s;
                    break;
                }
                if (s.used < victim.used) victim = s;
            }
            if (victim.px.len > 0) self.gpa.free(victim.px);
            self.tick += 1;
            victim.* = .{ .bucket = b, .gen = self.gen, .w = w, .h = h, .used = self.tick, .px = px };
            var ev: c.SDL_Event = std.mem.zeroes(c.SDL_Event);
            ev.type = event;
            _ = c.SDL_PushEvent(&ev);
        }
        self.mutex.unlock(self.io);
        if (dec) |*d| d.close();
    }
};

const Decoder = struct {
    fmt: [*c]c.AVFormatContext,
    ctx: [*c]c.AVCodecContext,
    stream: c_int,
    tb: f64,
    frame: [*c]c.AVFrame,
    pkt: [*c]c.AVPacket,

    fn open(path: [*:0]const u8) ?Decoder {
        var fmt: [*c]c.AVFormatContext = null;
        if (c.avformat_open_input(&fmt, path, null, null) < 0) return null;
        var ok = false;
        defer if (!ok) c.avformat_close_input(&fmt);
        if (c.avformat_find_stream_info(fmt, null) < 0) return null;
        var codec: [*c]const c.AVCodec = null;
        const idx = c.av_find_best_stream(fmt, c.AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
        if (idx < 0 or codec == null) return null;
        const st = fmt.*.streams[@intCast(idx)];
        if (st.*.disposition & c.AV_DISPOSITION_ATTACHED_PIC != 0) return null;
        var ctx = c.avcodec_alloc_context3(codec);
        if (ctx == null) return null;
        if (c.avcodec_parameters_to_context(ctx, st.*.codecpar) < 0 or blk: {
            ctx.*.thread_count = 2;
            ctx.*.thread_type = c.FF_THREAD_SLICE;
            ctx.*.skip_frame = c.AVDISCARD_NONKEY;
            ctx.*.skip_loop_filter = c.AVDISCARD_ALL;
            ctx.*.flags2 |= c.AV_CODEC_FLAG2_FAST;
            break :blk c.avcodec_open2(ctx, codec, null) < 0;
        }) {
            c.avcodec_free_context(&ctx);
            return null;
        }
        ok = true;
        return .{
            .fmt = fmt,
            .ctx = ctx,
            .stream = idx,
            .tb = @as(f64, @floatFromInt(st.*.time_base.num)) / @as(f64, @floatFromInt(st.*.time_base.den)),
            .frame = c.av_frame_alloc(),
            .pkt = c.av_packet_alloc(),
        };
    }

    fn close(self: *Decoder) void {
        c.av_frame_free(&self.frame);
        c.av_packet_free(&self.pkt);
        c.avcodec_free_context(&self.ctx);
        c.avformat_close_input(&self.fmt);
    }

    fn grab(self: *Decoder, gpa: std.mem.Allocator, t: f64, w_out: *u32, h_out: *u32) ?[]u8 {
        const ts: i64 = @intFromFloat(t / self.tb);
        if (c.av_seek_frame(self.fmt, self.stream, ts, c.AVSEEK_FLAG_BACKWARD) < 0) return null;
        c.avcodec_flush_buffers(self.ctx);
        var budget: usize = 4000;
        var flushing = false;
        while (budget > 0) : (budget -= 1) {
            if (c.avcodec_receive_frame(self.ctx, self.frame) == 0) return self.convert(gpa, w_out, h_out);
            if (flushing) return null;
            if (c.av_read_frame(self.fmt, self.pkt) < 0) {
                _ = c.avcodec_send_packet(self.ctx, null);
                flushing = true;
                continue;
            }
            defer c.av_packet_unref(self.pkt);
            if (self.pkt.*.stream_index != self.stream) continue;
            _ = c.avcodec_send_packet(self.ctx, self.pkt);
        }
        return null;
    }

    fn convert(self: *Decoder, gpa: std.mem.Allocator, w_out: *u32, h_out: *u32) ?[]u8 {
        defer c.av_frame_unref(self.frame);
        const f = self.frame;
        if (f.*.width <= 0 or f.*.height <= 0) return null;
        const w: c_int = width_px;
        const h: c_int = @max(2, @divTrunc(width_px * f.*.height, f.*.width));
        const sws = c.sws_getContext(f.*.width, f.*.height, f.*.format, w, h, c.AV_PIX_FMT_RGBA, c.SWS_BILINEAR, null, null, null) orelse return null;
        defer c.sws_freeContext(sws);
        const px = gpa.alloc(u8, @intCast(w * h * 4)) catch return null;
        const dst = [_][*c]u8{ px.ptr, null, null, null };
        const stride = [_]c_int{ w * 4, 0, 0, 0 };
        _ = c.sws_scale(sws, @ptrCast(&f.*.data), &f.*.linesize, 0, f.*.height, &dst, &stride);
        w_out.* = @intCast(w);
        h_out.* = @intCast(h);
        return px;
    }
};

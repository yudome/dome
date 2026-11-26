const std = @import("std");
const Io = std.Io;

pub const history = 32 * 1024;
pub const buffer_len = history + 256 * 1024 + max_match + 16;

const max_match = 258;
const lit_root = 12;
const dist_root = 10;
const lit_mask = (1 << lit_root) - 1;
const dist_mask = (1 << dist_root) - 1;

const lit_flag = 0x20;
const link_flag = 0x40;
const special_flag = 0x80;
const pair_flag = 0x2000;
const Kind = enum { invalid, literal, match, end, link };
const Mode = enum { lit, dist, clen };

const len_base = [29]u16{ 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258 };
const len_extra = [29]u8{ 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0 };
const dist_base = [30]u16{ 1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577 };
const dist_extra = [30]u8{ 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13 };
const clen_order = [19]u8{ 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };

pub const Error = error{ BadGzip, BadTree, InvalidCode, InvalidMatch, Truncated, ReadFailed };

pub const Gzip = struct {
    in: *Io.Reader,
    reader: Io.Reader,
    bits: u64 = 0,
    nbits: u32 = 0,
    pad: u32 = 0,
    final: bool = false,
    size: u32 = 0,
    state: State = .header,
    err: ?Error = null,
    strict: bool = false,
    lit: [(1 << lit_root) + 288 * (1 << (15 - lit_root))]u32 = undefined,
    dist: [(1 << dist_root) + 32 * (1 << (15 - dist_root))]u32 = undefined,

    const State = union(enum) { header, block, huff, stored: u16, trailer, done };

    const vtable: Io.Reader.VTable = .{ .stream = stream, .discard = discard, .readVec = readVec, .rebase = rebase };

    pub fn init(self: *Gzip, in: *Io.Reader, buffer: []u8) void {
        std.debug.assert(buffer.len >= buffer_len);
        self.* = .{ .in = in, .reader = .{ .vtable = &vtable, .buffer = buffer, .seek = 0, .end = 0 } };
    }

    fn stream(r: *Io.Reader, w: *Io.Writer, limit: Io.Limit) Io.Reader.StreamError!usize {
        _ = w;
        _ = limit;
        try fillFrom(r);
        return 0;
    }

    fn readVec(r: *Io.Reader, data: [][]u8) Io.Reader.Error!usize {
        _ = data;
        try fillFrom(r);
        return 0;
    }

    fn discard(r: *Io.Reader, limit: Io.Limit) Io.Reader.Error!usize {
        try fillFrom(r);
        const n = limit.minInt(r.end - r.seek);
        r.seek += n;
        return n;
    }

    fn rebase(r: *Io.Reader, capacity: usize) Io.Reader.RebaseError!void {
        _ = capacity;
        slide(r);
    }

    fn slide(r: *Io.Reader) void {
        const from = @min(r.seek, r.end -| history);
        if (from == 0) return;
        @memmove(r.buffer[0 .. r.end - from], r.buffer[from..r.end]);
        r.end -= from;
        r.seek -= from;
    }

    fn fillFrom(r: *Io.Reader) Io.Reader.Error!void {
        const self: *Gzip = @alignCast(@fieldParentPtr("reader", r));
        const before = r.end - r.seek;
        self.produce() catch |e| {
            self.err = e;
            return error.ReadFailed;
        };
        if (r.end - r.seek == before) return error.EndOfStream;
    }

    fn produce(self: *Gzip) Error!void {
        const r = &self.reader;
        if (r.buffer.len - r.end < 64 * 1024) slide(r);
        const cap = r.buffer.len - max_match - 16;
        var start = r.end;
        var pos = r.end;
        defer {
            r.end = pos;
            self.size +%= @truncate(pos - start);
        }
        while (pos < cap) switch (self.state) {
            .header => {
                try self.header();
                self.state = .block;
            },
            .block => if (self.final) {
                self.state = .trailer;
            } else try self.blockHeader(),
            .huff, .stored => pos = try self.run(u8, r.buffer, pos, cap),
            .trailer => {
                self.size +%= @truncate(pos - start);
                start = pos;
                try self.trailer();
                self.state = .done;
            },
            .done => break,
        };
    }

    fn header(self: *Gzip) Error!void {
        const in = self.in;
        const h = in.takeArray(10) catch return error.BadGzip;
        if (h[0] != 0x1f or h[1] != 0x8b or h[2] != 8) return error.BadGzip;
        const flags = h[3];
        if (flags & 4 != 0) {
            const xlen = in.takeInt(u16, .little) catch return error.BadGzip;
            in.discardAll(xlen) catch return error.BadGzip;
        }
        if (flags & 8 != 0) _ = in.discardDelimiterInclusive(0) catch return error.BadGzip;
        if (flags & 16 != 0) _ = in.discardDelimiterInclusive(0) catch return error.BadGzip;
        if (flags & 2 != 0) in.discardAll(2) catch return error.BadGzip;
    }

    fn trailer(self: *Gzip) Error!void {
        const drop = self.nbits & 7;
        self.bits >>= @intCast(drop);
        self.nbits -= drop;
        if (self.pad > self.nbits / 8) return error.Truncated;
        var real = self.nbits / 8 - self.pad;
        var t: [8]u8 = undefined;
        for (&t) |*b| {
            if (real > 0) {
                b.* = @truncate(self.bits);
                self.bits >>= 8;
                self.nbits -= 8;
                real -= 1;
            } else b.* = self.in.takeByte() catch return error.Truncated;
        }
        if (std.mem.readInt(u32, t[4..8], .little) != self.size) return error.Truncated;
    }

    fn refillSlow(self: *Gzip, bits: *u64, nbits: *u32) Error!void {
        const in = self.in;
        if (in.end - in.seek < 8) in.fill(8) catch |e| switch (e) {
            error.EndOfStream => {},
            error.ReadFailed => return error.ReadFailed,
        };
        const buf = in.buffered();
        if (buf.len >= 8) {
            bits.* |= std.mem.readInt(u64, buf[0..8], .little) << @intCast(nbits.*);
            const n = (63 - nbits.*) >> 3;
            in.toss(n);
            nbits.* += n * 8;
            return;
        }
        while (nbits.* <= 56) : (nbits.* += 8) {
            var b: u64 = 0;
            if (in.seek < in.end) {
                b = in.buffer[in.seek];
                in.seek += 1;
            } else {
                self.pad += 1;
                if (self.pad > 16) return error.Truncated;
            }
            bits.* |= b << @intCast(nbits.*);
        }
    }

    inline fn refill(self: *Gzip, bits: *u64, nbits: *u32) Error!void {
        const in = self.in;
        if (in.end - in.seek >= 8) {
            @branchHint(.likely);
            bits.* |= std.mem.readInt(u64, in.buffer[in.seek..][0..8], .little) << @intCast(nbits.*);
            const n = (63 - nbits.*) >> 3;
            in.seek += n;
            nbits.* += n * 8;
        } else try self.refillSlow(bits, nbits);
    }

    fn need(self: *Gzip, n: u32) Error!void {
        if (self.nbits < n) try self.refill(&self.bits, &self.nbits);
    }

    fn take(self: *Gzip, n: u5) u32 {
        const v: u32 = @truncate(self.bits & ((@as(u64, 1) << n) - 1));
        self.bits >>= n;
        self.nbits -= n;
        return v;
    }

    fn blockHeader(self: *Gzip) Error!void {
        try self.need(3);
        self.final = self.take(1) == 1;
        switch (self.take(2)) {
            0 => {
                const drop: u5 = @intCast(self.nbits & 7);
                _ = self.take(drop);
                try self.need(32);
                const len = self.take(16);
                const nlen = self.take(16);
                if (len != ~nlen & 0xffff) return error.BadGzip;
                self.state = .{ .stored = @intCast(len) };
                return;
            },
            1 => {
                var lens: [288 + 32]u8 = undefined;
                @memset(lens[0..144], 8);
                @memset(lens[144..256], 9);
                @memset(lens[256..280], 7);
                @memset(lens[280..288], 8);
                @memset(lens[288..], 5);
                try build(&self.lit, lens[0..288], lit_root, .lit, false);
                try build(&self.dist, lens[288..], dist_root, .dist, false);
            },
            2 => try self.dynamic(),
            else => return error.BadGzip,
        }
        self.state = .huff;
    }

    fn dynamic(self: *Gzip) Error!void {
        try self.need(14);
        const hlit = self.take(5) + 257;
        const hdist = self.take(5) + 1;
        const hclen = self.take(4) + 4;
        if (hlit > 286 or hdist > 30) return error.BadTree;
        var cl_lens: [19]u8 = @splat(0);
        for (clen_order[0..hclen]) |sym| {
            try self.need(3);
            cl_lens[sym] = @intCast(self.take(3));
        }
        var cl: [128]u32 = undefined;
        try build(&cl, &cl_lens, 7, .clen, self.strict);
        var lens: [286 + 30]u8 = @splat(0);
        const total = hlit + hdist;
        var i: u32 = 0;
        while (i < total) {
            try self.need(7 + 7);
            const e = cl[self.bits & 127];
            const nb: u5 = @intCast(e & 31);
            if (nb == 0) return error.BadTree;
            _ = self.take(nb);
            const sym = e >> 16;
            if (sym < 16) {
                lens[i] = @intCast(sym);
                i += 1;
                continue;
            }
            var value: u8 = 0;
            var rep: u32 = 0;
            switch (sym) {
                16 => {
                    if (i == 0) return error.BadTree;
                    value = lens[i - 1];
                    rep = 3 + self.take(2);
                },
                17 => rep = 3 + self.take(3),
                else => rep = 11 + self.take(7),
            }
            if (i + rep > total) return error.BadTree;
            @memset(lens[i..][0..rep], value);
            i += rep;
        }
        if (lens[256] == 0) return error.BadTree;
        if (self.strict and !(complete(lens[0..hlit]) and complete(lens[hlit..total]))) return error.BadTree;
        try build(&self.lit, lens[0..hlit], lit_root, .lit, self.strict);
        try build(&self.dist, lens[hlit..total], dist_root, .dist, self.strict);
    }

    fn run(self: *Gzip, comptime T: type, buf: []T, start: usize, cap: usize) Error!usize {
        switch (self.state) {
            .huff => return self.huff(T, buf, start, cap),
            .stored => |*left| {
                var pos = start;
                while (left.* > 0 and pos < cap) : (left.* -= 1) {
                    try self.need(8);
                    buf[pos] = @intCast(self.take(8));
                    pos += 1;
                }
                if (left.* == 0) self.state = .block;
                return pos;
            },
            else => return start,
        }
    }

    fn bitPos(self: *const Gzip) u64 {
        return (@as(u64, self.in.seek) + self.pad) * 8 - self.nbits;
    }

    fn seekBit(self: *Gzip, bit: u64) Error!void {
        self.in.seek = @intCast(bit / 8);
        self.bits = 0;
        self.nbits = 0;
        self.pad = 0;
        try self.need(8);
        _ = self.take(@intCast(bit % 8));
    }

    fn huff(self: *Gzip, comptime T: type, buf: []T, start: usize, cap: usize) Error!usize {
        var bits = self.bits;
        var nbits = self.nbits;
        var pos = start;
        defer {
            self.bits = bits;
            self.nbits = nbits;
        }
        const lit = &self.lit;
        const dist = &self.dist;
        while (pos < cap) {
            if (nbits < 48) try self.refill(&bits, &nbits);
            var e = lookup(lit, lit_root, bits);
            var n: u32 = 0;
            while (e & lit_flag != 0) {
                bits >>= @intCast(e & 31);
                nbits -= e & 31;
                buf[pos] = @intCast(e >> 16 & 0xff);
                buf[pos + 1] = @intCast(e >> 24);
                pos += 1 + (e >> 13 & 1);
                n += 1;
                if (n == 3) break;
                e = lookup(lit, lit_root, bits);
            }
            if (n == 3) continue;
            if (n > 0 and nbits < 48) try self.refill(&bits, &nbits);
            if (e & special_flag != 0) {
                if (e >> 16 != 1) return error.InvalidCode;
                bits >>= @intCast(e & 31);
                nbits -= e & 31;
                self.state = .block;
                return pos;
            }
            bits >>= @intCast(e & 31);
            nbits -= e & 31;
            const len: usize = (e >> 16) + @as(u32, @truncate(bits & mask(e)));
            bits >>= @intCast(e >> 8 & 31);
            nbits -= e >> 8 & 31;
            const d = lookup(dist, dist_root, bits);
            if (d & special_flag != 0) return error.InvalidCode;
            bits >>= @intCast(d & 31);
            nbits -= d & 31;
            const back: usize = (d >> 16) + @as(u32, @truncate(bits & mask(d)));
            bits >>= @intCast(d >> 8 & 31);
            nbits -= d >> 8 & 31;
            if (back > pos) return error.InvalidMatch;
            const src = pos - back;
            const wide = 16 / @sizeOf(T);
            if (back >= wide) {
                var i: usize = 0;
                while (i < len) : (i += wide) buf[pos + i ..][0..wide].* = buf[src + i ..][0..wide].*;
            } else if (back >= wide / 2) {
                var i: usize = 0;
                while (i < len) : (i += wide / 2) buf[pos + i ..][0 .. wide / 2].* = buf[src + i ..][0 .. wide / 2].*;
            } else if (back == 1) {
                @memset(buf[pos..][0..len], buf[src]);
            } else {
                for (0..len) |i| buf[pos + i] = buf[src + i];
            }
            pos += len;
        }
        return pos;
    }
};

fn room(comptime T: type, gpa: std.mem.Allocator, l: *std.ArrayList(T)) !void {
    const need = step + max_match + 16;
    if (l.capacity - l.items.len < need) try l.ensureTotalCapacityPrecise(gpa, l.items.len + need + l.items.len / 4);
}

const Chunk = struct {
    out: std.ArrayList(u8) = .empty,
    from: usize = 0,
    isize: u32 = 0,
    start: u64 = 0,
    end: u64 = 0,
    final: bool = false,
    absent: bool = false,

    fn bytes(c: *const Chunk) []const u8 {
        return c.out.items[c.from..];
    }
};

const step = 64 * 1024;
const trial_len = 1024;
const lead = 2;
const none = std.math.maxInt(u64);

fn peekBits(data: []const u8, bit: u64) u64 {
    const byte: usize = @intCast(bit / 8);
    return std.mem.readInt(u64, data[byte..][0..8], .little) >> @intCast(bit % 8);
}

const kraft4: [4096]u16 = blk: {
    @setEvalBranchQuota(100000);
    var t: [4096]u16 = undefined;
    for (&t, 0..) |*v, w| {
        var sum: u16 = 0;
        for (0..4) |f| {
            const l = w >> (3 * f) & 7;
            if (l != 0) sum += 1 << (7 - l);
        }
        v.* = sum;
    }
    break :blk t;
};

inline fn precodeOk(data: []const u8, bit: u64) bool {
    const hclen: u6 = @intCast((peekBits(data, bit + 13) & 15) + 4);
    const w = peekBits(data, bit + 17) & ((@as(u64, 1) << (3 * hclen)) - 1);
    const sum = @as(u32, kraft4[w & 4095]) + kraft4[w >> 12 & 4095] + kraft4[w >> 24 & 4095] + kraft4[w >> 36 & 4095] + kraft4[w >> 48 & 4095];
    return sum == 128;
}

inline fn looksLikeBlock(data: []const u8, bit: u64) bool {
    const v = peekBits(data, bit);
    if (v & 7 != 4 or (v >> 3 & 31) > 29 or (v >> 8 & 31) > 29) return false;
    return precodeOk(data, bit);
}

fn findBlock(gpa: std.mem.Allocator, g: *Gzip, scratch: *std.ArrayList(u16), data: []const u8, from: u64, to: u64) ?u64 {
    var byte: usize = @intCast(from / 8);
    const end: usize = @intCast(to / 8);
    var skip: u6 = @intCast(from % 8);
    while (byte < end) : (byte += 8) {
        const x = @as(u128, std.mem.readInt(u64, data[byte..][0..8], .little)) | @as(u128, std.mem.readInt(u64, data[byte + 8 ..][0..8], .little)) << 64;
        var m: u64 = @truncate(~x & ~(x >> 1) & (x >> 2) & ~(x >> 4 & x >> 5 & x >> 6 & x >> 7) & ~(x >> 9 & x >> 10 & x >> 11 & x >> 12));
        m &= ~((@as(u64, 1) << skip) - 1);
        skip = 0;
        while (m != 0) : (m &= m - 1) {
            const bit = @as(u64, byte) * 8 + @ctz(m);
            if (bit >= to) return null;
            if (precodeOk(data, bit) and (trialBlock(gpa, g, scratch, bit) catch false)) return bit;
        }
    }
    return null;
}

fn headerOk(g: *Gzip, bit: u64) bool {
    g.strict = true;
    g.final = false;
    g.state = .block;
    g.seekBit(bit) catch return false;
    g.blockHeader() catch return false;
    return true;
}

fn trialBlock(gpa: std.mem.Allocator, g: *Gzip, scratch: *std.ArrayList(u16), bit: u64) !bool {
    g.strict = true;
    g.final = false;
    g.state = .block;
    try g.seekBit(bit);
    try g.blockHeader();
    try scratch.ensureTotalCapacity(gpa, history + trial_len + max_match + 16);
    _ = try g.run(u16, scratch.allocatedSlice(), history, history + trial_len);
    if (g.state == .huff) return true;
    if (g.state != .block) return false;
    try g.need(3);
    return g.bits >> 1 & 3 != 3;
}

pub const Parallel = struct {
    gpa: std.mem.Allocator,
    io: Io,
    data: []const u8,
    first: u64 = 0,
    n: usize = 0,
    chunks: []Chunk = &.{},
    ready: []bool = &.{},
    windows: [][history]u8 = &.{},
    known: []std.atomic.Value(bool) = &.{},
    ends: []u64 = &.{},
    next: usize = 0,
    consumed: usize = 0,
    failed: bool = false,
    mutex: Io.Mutex = .init,
    cond: Io.Condition = .init,
    threads: [max_threads]?std.Thread = @splat(null),
    nthreads: usize = 0,
    reader: Io.Reader,
    cur: usize = 0,
    rest: []const u8 = &.{},
    total: u32 = 0,
    prev_end: u64 = 0,
    ended: bool = false,
    pool8: std.ArrayList(std.ArrayList(u8)) = .empty,
    pool16: std.ArrayList(std.ArrayList(u16)) = .empty,

    const max_threads = 4;
    const chunk_bytes = 256 * 1024;

    const vtable: Io.Reader.VTable = .{ .stream = pStream, .discard = pDiscard, .readVec = pReadVec };

    pub fn init(self: *Parallel, gpa: std.mem.Allocator, io: Io, data: []const u8, buffer: []u8) !bool {
        self.* = .{ .gpa = gpa, .io = io, .data = data, .reader = .{ .vtable = &vtable, .buffer = buffer, .seek = 0, .end = 0 } };
        const cpus = std.Thread.getCpuCount() catch 1;
        if (cpus < 2 or data.len < 4 * chunk_bytes) return false;
        var hin: Io.Reader = .fixed(data);
        var hg: Gzip = undefined;
        hg = .{ .in = &hin, .reader = undefined };
        try hg.header();
        self.first = @as(u64, hin.seek) * 8;
        const n = (data.len - hin.seek) / chunk_bytes;
        self.n = n;
        self.nthreads = @min(cpus, max_threads);
        self.chunks = try gpa.alloc(Chunk, n);
        @memset(self.chunks, .{});
        self.ready = try gpa.alloc(bool, n);
        @memset(self.ready, false);
        self.windows = try gpa.alloc([history]u8, n);
        self.known = try gpa.alloc(std.atomic.Value(bool), n);
        @memset(self.known, .init(false));
        self.ends = try gpa.alloc(u64, n);
        for (self.threads[0..self.nthreads]) |*th| th.* = std.Thread.spawn(.{}, worker, .{self}) catch null;
        return true;
    }

    fn nominal(self: *const Parallel, k: usize) u64 {
        return self.first + @as(u64, k) * chunk_bytes * 8;
    }

    pub fn deinit(self: *Parallel) void {
        self.mutex.lockUncancelable(self.io);
        self.failed = true;
        self.cond.broadcast(self.io);
        self.mutex.unlock(self.io);
        for (self.threads[0..self.nthreads]) |th| if (th) |t| t.join();
        for (self.chunks) |*c| c.out.deinit(self.gpa);
        for (self.pool8.items) |*l| l.deinit(self.gpa);
        for (self.pool16.items) |*l| l.deinit(self.gpa);
        self.pool8.deinit(self.gpa);
        self.pool16.deinit(self.gpa);
        self.gpa.free(self.chunks);
        self.gpa.free(self.ready);
        self.gpa.free(self.windows);
        self.gpa.free(self.known);
        self.gpa.free(self.ends);
    }

    fn worker(self: *Parallel) void {
        while (true) {
            self.mutex.lockUncancelable(self.io);
            while (!self.failed and self.next < self.n and self.next >= self.consumed + self.nthreads + lead) self.cond.waitUncancelable(self.io, &self.mutex);
            if (self.failed or self.next >= self.n) {
                self.mutex.unlock(self.io);
                return;
            }
            const k = self.next;
            self.next += 1;
            self.mutex.unlock(self.io);
            self.decode(k);
        }
    }

    fn decode(self: *Parallel, k: usize) void {
        const res = self.decodeChunk(k);
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        if (res) |c| {
            self.chunks[k] = c;
            self.ready[k] = true;
        } else |_| self.failed = true;
        self.cond.broadcast(self.io);
    }

    fn take8(self: *Parallel) std.ArrayList(u8) {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        return self.pool8.pop() orelse .empty;
    }

    fn take16(self: *Parallel) std.ArrayList(u16) {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        return self.pool16.pop() orelse .empty;
    }

    fn give8(self: *Parallel, l: *std.ArrayList(u8)) void {
        if (l.capacity == 0) return;
        l.clearRetainingCapacity();
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        self.pool8.append(self.gpa, l.*) catch l.deinit(self.gpa);
        l.* = .empty;
    }

    fn give16(self: *Parallel, l: *std.ArrayList(u16)) void {
        if (l.capacity == 0) return;
        l.clearRetainingCapacity();
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        self.pool16.append(self.gpa, l.*) catch l.deinit(self.gpa);
        l.* = .empty;
    }

    fn waitWindow(self: *Parallel, k: usize) !void {
        if (self.known[k].load(.acquire)) return;
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        while (!self.known[k].load(.acquire) and !self.failed) self.cond.waitUncancelable(self.io, &self.mutex);
        if (self.failed) return error.ReadFailed;
    }

    fn resolve(self: *Parallel, k: usize, wide: []const u16, c: *Chunk, hint: usize) !void {
        try c.out.ensureTotalCapacityPrecise(self.gpa, @max(hint, wide.len + step + max_match + 16));
        const win = &self.windows[k - 1];
        c.out.appendSliceAssumeCapacity(win);
        var lut: [256 + history]u8 = undefined;
        for (lut[0..256], 0..) |*b, i| b.* = @intCast(i);
        lut[256..].* = win.*;
        const dst = c.out.addManyAsSliceAssumeCapacity(wide.len - history);
        for (wide[history..], dst) |v, *o| o.* = lut[v];
        c.from = history;
    }

    const Probe = struct {
        g: Gzip,
        in: Io.Reader,
        scratch: std.ArrayList(u16) = .empty,
    };

    fn decodeChunk(self: *Parallel, k: usize) !Chunk {
        const gpa = self.gpa;
        const data = self.data;
        const probe = try gpa.create(Probe);
        defer {
            probe.scratch.deinit(gpa);
            gpa.destroy(probe);
        }
        probe.in = .fixed(data);
        probe.g = .{ .in = &probe.in, .reader = undefined };
        probe.scratch = .empty;
        const limit = (@as(u64, data.len) - 16) * 8;
        const after = k > 0 and self.known[k - 1].load(.acquire);
        const found = if (k == 0) self.first else if (after) self.ends[k - 1] else findBlock(gpa, &probe.g, &probe.scratch, data, self.nominal(k), limit);
        const start = if (found != null and found.? != none) found.? else {
            self.ends[k] = none;
            self.publish(k);
            return .{ .absent = true };
        };
        const next: ?u64 = if (k + 1 < self.n) self.nominal(k + 1) else null;
        var in: Io.Reader = .fixed(data);
        var g: Gzip = undefined;
        g = .{ .in = &in, .reader = undefined, .state = .block };
        try g.seekBit(start);
        var c: Chunk = .{ .out = self.take8(), .start = start };
        errdefer self.give8(&c.out);
        var wide: std.ArrayList(u16) = if (k > 0 and !after) self.take16() else .empty;
        defer self.give16(&wide);
        const span = (next orelse limit) -| start;
        const hint: usize = history + @as(usize, @intCast(span / 8 * 4));
        if (k > 0 and !after) {
            try wide.ensureTotalCapacityPrecise(gpa, hint);
            for (0..history) |i| wide.appendAssumeCapacity(@intCast(256 + i));
        } else if (k > 0) {
            try c.out.ensureTotalCapacityPrecise(gpa, hint);
            c.out.appendSliceAssumeCapacity(&self.windows[k - 1]);
            c.from = history;
        } else try c.out.ensureTotalCapacityPrecise(gpa, hint);
        var is_wide = k > 0 and !after;
        while (true) switch (g.state) {
            .block => {
                const at = g.bitPos();
                if (g.final) {
                    const byte: usize = @intCast((at + 7) / 8);
                    if (byte + 8 > data.len) return error.Truncated;
                    c.isize = std.mem.readInt(u32, data[byte + 4 ..][0..4], .little);
                    c.final = true;
                    break;
                }
                if (next) |nn| if (at >= nn and at < limit and looksLikeBlock(data, at) and headerOk(&probe.g, at)) {
                    c.end = at;
                    break;
                };
                try g.blockHeader();
            },
            .huff, .stored => if (is_wide) {
                try room(u16, gpa, &wide);
                wide.items.len = try g.run(u16, wide.allocatedSlice(), wide.items.len, wide.items.len + step);
                if (self.known[k - 1].load(.acquire)) {
                    try self.resolve(k, wide.items, &c, hint);
                    self.give16(&wide);
                    is_wide = false;
                }
            } else {
                try room(u8, gpa, &c.out);
                c.out.items.len = try g.run(u8, c.out.allocatedSlice(), c.out.items.len, c.out.items.len + step);
            },
            else => unreachable,
        };
        if (is_wide) {
            try self.waitWindow(k - 1);
            const prev = &self.windows[k - 1];
            const tail = wide.items[wide.items.len - history ..];
            for (tail, &self.windows[k]) |v, *o| o.* = if (v < 256) @intCast(v) else prev[v - 256];
            self.ends[k] = if (c.final) none else c.end;
            self.publish(k);
            try self.resolve(k, wide.items, &c, hint);
            return c;
        }
        const all = c.out.items;
        const w = &self.windows[k];
        if (all.len >= history) w.* = all[all.len - history ..][0..history].* else {
            @memset(w[0 .. history - all.len], 0);
            @memcpy(w[history - all.len ..], all);
        }
        self.ends[k] = if (c.final) none else c.end;
        self.publish(k);
        return c;
    }

    fn publish(self: *Parallel, k: usize) void {
        self.known[k].store(true, .release);
        self.mutex.lockUncancelable(self.io);
        self.cond.broadcast(self.io);
        self.mutex.unlock(self.io);
    }

    fn advance(self: *Parallel) !bool {
        if (self.cur > 0) self.give8(&self.chunks[self.cur - 1].out);
        if (self.cur >= self.n) return false;
        const k = self.cur;
        self.mutex.lockUncancelable(self.io);
        while (!self.ready[k] and !self.failed) {
            if (self.next != k) {
                self.cond.waitUncancelable(self.io, &self.mutex);
                continue;
            }
            self.next += 1;
            self.mutex.unlock(self.io);
            self.decode(k);
            self.mutex.lockUncancelable(self.io);
        }
        const ok = self.ready[k];
        self.mutex.unlock(self.io);
        if (!ok) return error.ReadFailed;
        const c = &self.chunks[k];
        if (c.absent) {
            if (!self.ended) return error.ReadFailed;
            self.rest = &.{};
        } else {
            if (self.ended or (k > 0 and c.start != self.prev_end)) return error.ReadFailed;
            self.rest = c.bytes();
            self.total +%= @truncate(self.rest.len);
            if (c.final) {
                self.ended = true;
                if (c.isize != self.total) return error.ReadFailed;
            } else if (k + 1 == self.n) return error.ReadFailed;
            self.prev_end = c.end;
        }
        self.cur += 1;
        self.mutex.lockUncancelable(self.io);
        self.consumed = k;
        self.cond.broadcast(self.io);
        self.mutex.unlock(self.io);
        return true;
    }

    fn fill(r: *Io.Reader) Io.Reader.Error!void {
        const self: *Parallel = @alignCast(@fieldParentPtr("reader", r));
        const keep = r.end - r.seek;
        std.mem.copyForwards(u8, r.buffer[0..keep], r.buffer[r.seek..r.end]);
        r.seek = 0;
        r.end = keep;
        while (r.end < r.buffer.len) {
            if (self.rest.len == 0) {
                if (!(self.advance() catch return error.ReadFailed)) break;
                continue;
            }
            const n = @min(self.rest.len, r.buffer.len - r.end);
            @memcpy(r.buffer[r.end..][0..n], self.rest[0..n]);
            self.rest = self.rest[n..];
            r.end += n;
        }
        if (r.end == keep) return error.EndOfStream;
    }

    fn pStream(r: *Io.Reader, w: *Io.Writer, limit: Io.Limit) Io.Reader.StreamError!usize {
        _ = w;
        _ = limit;
        try fill(r);
        return 0;
    }

    fn pReadVec(r: *Io.Reader, data: [][]u8) Io.Reader.Error!usize {
        _ = data;
        try fill(r);
        return 0;
    }

    fn pDiscard(r: *Io.Reader, limit: Io.Limit) Io.Reader.Error!usize {
        try fill(r);
        const n = limit.minInt(r.end - r.seek);
        r.seek += n;
        return n;
    }
};

fn complete(lens: []const u8) bool {
    var count: [16]u16 = @splat(0);
    for (lens) |l| count[l] += 1;
    var left: i32 = 1;
    for (1..16) |l| {
        left = left * 2 - count[l];
        if (left < 0) return false;
    }
    return left == 0;
}

inline fn lookup(table: []const u32, comptime root: u5, bits: u64) u32 {
    const e = table[bits & ((1 << root) - 1)];
    if (e & link_flag == 0) return e;
    return table[(e >> 16) + (bits >> root & mask(e))];
}

inline fn mask(e: u32) u64 {
    return (@as(u64, 1) << @intCast(e >> 8 & 31)) - 1;
}

fn entry(nbits: u32, k: Kind, extra: u32, value: u32) u32 {
    const flags: u32 = switch (k) {
        .literal => lit_flag,
        .link => link_flag,
        .match => 0,
        .end => special_flag | 1 << 16,
        .invalid => special_flag,
    };
    return nbits | flags | extra << 8 | value << 16;
}

fn symEntry(nbits: u32, sym: usize, comptime mode: Mode) u32 {
    return switch (mode) {
        .clen => entry(nbits, .literal, 0, @intCast(sym)),
        .lit => if (sym < 256)
            entry(nbits, .literal, 0, @intCast(sym))
        else if (sym == 256)
            entry(nbits, .end, 0, 0)
        else if (sym < 286)
            entry(nbits, .match, len_extra[sym - 257], len_base[sym - 257])
        else
            entry(nbits, .invalid, 0, 0),
        .dist => if (sym < 30) entry(nbits, .match, dist_extra[sym], dist_base[sym]) else entry(nbits, .invalid, 0, 0),
    };
}

fn build(table: []u32, lens: []const u8, comptime root: u5, comptime mode: Mode, strict: bool) Error!void {
    var count: [16]u16 = @splat(0);
    for (lens) |l| count[l] += 1;
    count[0] = 0;
    var left: i32 = 1;
    var max: u32 = 0;
    for (1..16) |l| {
        left = left * 2 - count[l];
        if (left < 0) return error.BadTree;
        if (count[l] != 0) max = @intCast(l);
    }
    if (strict and left != 0) return error.BadTree;
    var next: [16]u32 = undefined;
    var code: u32 = 0;
    for (1..16) |l| {
        code = (code + count[l - 1]) << 1;
        next[l] = code;
    }
    const root_n: u32 = 1 << root;
    @memset(table[0..root_n], special_flag);
    const sub_bits: u5 = if (max > root) @intCast(max - root) else 0;
    var sub_end: u32 = root_n;
    for (lens, 0..) |l, sym| {
        if (l == 0) continue;
        const c = next[l];
        next[l] += 1;
        const rev: u32 = @as(u32, @bitReverse(@as(u16, @intCast(c)))) >> @intCast(16 - l);
        const e = symEntry(l, sym, mode);
        if (l <= root) {
            var i = rev;
            while (i < root_n) : (i += @as(u32, 1) << @intCast(l)) table[i] = e;
            continue;
        }
        const slot = rev & (root_n - 1);
        if (table[slot] == special_flag) {
            if (sub_end + (@as(u32, 1) << sub_bits) > table.len) return error.BadTree;
            table[slot] = entry(root, .link, sub_bits, sub_end);
            @memset(table[sub_end..][0 .. @as(u32, 1) << sub_bits], special_flag);
            sub_end += @as(u32, 1) << sub_bits;
        }
        const off = table[slot] >> 16;
        var i = rev >> root;
        while (i < @as(u32, 1) << sub_bits) : (i += @as(u32, 1) << @intCast(l - root)) table[off + i] = e;
    }
    if (mode == .lit) {
        var i: u32 = root_n;
        while (i > 0) {
            i -= 1;
            const e = table[i];
            if (e & (lit_flag | link_flag) != lit_flag) continue;
            const l1: u5 = @intCast(e & 31);
            const e2 = table[i >> l1];
            if (e2 & (lit_flag | link_flag | pair_flag) != lit_flag or (e2 & 31) + l1 > root) continue;
            table[i] = (l1 + (e2 & 31)) | lit_flag | pair_flag | (e & 0xff0000) | (e2 & 0xff0000) << 8;
        }
    }
}

fn roundTrip(data: []const u8, level: std.compress.flate.Compress.Options) !void {
    const gpa = std.testing.allocator;
    var gz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    defer gz.deinit();
    var window: [std.compress.flate.max_window_len]u8 = undefined;
    var z = try std.compress.flate.Compress.init(&gz.writer, &window, .gzip, level);
    try z.writer.writeAll(data);
    try z.finish();
    var in: Io.Reader = .fixed(gz.written());
    const buf = try gpa.alloc(u8, buffer_len);
    defer gpa.free(buf);
    var d: Gzip = undefined;
    d.init(&in, buf);
    var out: Io.Writer.Allocating = .init(gpa);
    defer out.deinit();
    _ = try d.reader.streamRemaining(&out.writer);
    try std.testing.expectEqualSlices(u8, data, out.written());
}

test "inflate matches what std compressed" {
    const gpa = std.testing.allocator;
    const data = try gpa.alloc(u8, 900 * 1024);
    defer gpa.free(data);
    var prng: std.Random.DefaultPrng = .init(7);
    const rand = prng.random();
    for (data, 0..) |*b, i| b.* = if (i % 3000 < 2000) "%NAME%\nripgrep\n\n%DESC%\nfast grep\n"[i % 33] else rand.int(u8);
    try roundTrip(data, .default);
    try roundTrip(data, .fastest);
    try roundTrip(data, .best);
    try roundTrip("", .default);
    try roundTrip("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab", .default);
}

test "inflate rejects a cut stream" {
    const gpa = std.testing.allocator;
    var gz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    defer gz.deinit();
    var window: [std.compress.flate.max_window_len]u8 = undefined;
    var z = try std.compress.flate.Compress.init(&gz.writer, &window, .gzip, .default);
    try z.writer.writeAll("hello hello hello hello world");
    try z.finish();
    var in: Io.Reader = .fixed(gz.written()[0 .. gz.written().len - 3]);
    const buf = try gpa.alloc(u8, buffer_len);
    defer gpa.free(buf);
    var d: Gzip = undefined;
    d.init(&in, buf);
    var out: Io.Writer.Allocating = .init(gpa);
    defer out.deinit();
    try std.testing.expectError(error.ReadFailed, d.reader.streamRemaining(&out.writer));
}

test "parallel inflate matches what std compressed" {
    const gpa = std.testing.allocator;
    const data = try gpa.alloc(u8, 24 << 20);
    defer gpa.free(data);
    var prng: std.Random.DefaultPrng = .init(11);
    const rand = prng.random();
    for (data, 0..) |*b, i| b.* = if (i % 5000 < 3000) "%NAME%\nripgrep\n\n%DESC%\nfast grep\n"[i % 33] else 'a' + rand.uintLessThan(u8, 26);
    var gz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    defer gz.deinit();
    var window: [std.compress.flate.max_window_len]u8 = undefined;
    var z = try std.compress.flate.Compress.init(&gz.writer, &window, .gzip, .default);
    try z.writer.writeAll(data);
    try z.finish();
    const buf = try gpa.alloc(u8, 256 * 1024);
    defer gpa.free(buf);
    var p: Parallel = undefined;
    try std.testing.expect(try p.init(gpa, std.testing.io, gz.written(), buf));
    defer p.deinit();
    try std.testing.expect(p.n > 2);
    var out: Io.Writer.Allocating = .init(gpa);
    defer out.deinit();
    _ = try p.reader.streamRemaining(&out.writer);
    try std.testing.expectEqualSlices(u8, data, out.written());
}

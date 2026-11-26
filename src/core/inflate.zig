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
            .huff => pos = try self.huff(r.buffer, pos, cap),
            .stored => |*left| {
                while (left.* > 0 and pos < cap) : (left.* -= 1) {
                    try self.need(8);
                    r.buffer[pos] = @truncate(self.take(8));
                    pos += 1;
                }
                if (left.* == 0) self.state = .block;
            },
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
                try build(&self.lit, lens[0..288], lit_root, .lit);
                try build(&self.dist, lens[288..], dist_root, .dist);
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
        try build(&cl, &cl_lens, 7, .clen);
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
        try build(&self.lit, lens[0..hlit], lit_root, .lit);
        try build(&self.dist, lens[hlit..total], dist_root, .dist);
    }

    fn huff(self: *Gzip, buf: []u8, start: usize, cap: usize) Error!usize {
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
                buf[pos] = @truncate(e >> 16);
                buf[pos + 1] = @truncate(e >> 24);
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
            if (back >= 16) {
                var i: usize = 0;
                while (i < len) : (i += 16) buf[pos + i ..][0..16].* = buf[src + i ..][0..16].*;
            } else if (back >= 8) {
                var i: usize = 0;
                while (i < len) : (i += 8) buf[pos + i ..][0..8].* = buf[src + i ..][0..8].*;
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

fn build(table: []u32, lens: []const u8, comptime root: u5, comptime mode: Mode) Error!void {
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

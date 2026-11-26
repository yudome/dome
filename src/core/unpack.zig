const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const inflate = @import("inflate.zig");

pub const Format = enum { plain, gzip, zstd, xz };

pub fn detect(head: []const u8) Format {
    if (std.mem.startsWith(u8, head, &.{ 0x1f, 0x8b })) return .gzip;
    if (std.mem.startsWith(u8, head, &.{ 0x28, 0xb5, 0x2f, 0xfd })) return .zstd;
    if (std.mem.startsWith(u8, head, &.{ 0xfd, '7', 'z', 'X', 'Z', 0 })) return .xz;
    return .plain;
}

pub const Stream = struct {
    gpa: Allocator,
    buf: []u8 = &.{},
    state: union(Format) {
        plain,
        gzip: inflate.Gzip,
        zstd: std.compress.zstd.Decompress,
        xz: std.compress.xz.Decompress,
    } = .plain,
    reader: *Io.Reader,

    pub fn init(self: *Stream, gpa: Allocator, in: *Io.Reader) !void {
        self.* = .{ .gpa = gpa, .reader = in };
        switch (detect(in.peek(6) catch in.buffered())) {
            .plain => {},
            .gzip => {
                self.buf = try gpa.alloc(u8, inflate.buffer_len);
                self.state = .{ .gzip = undefined };
                self.state.gzip.init(in, self.buf);
                self.reader = &self.state.gzip.reader;
            },
            .zstd => {
                self.buf = try gpa.alloc(u8, std.compress.zstd.default_window_len + std.compress.zstd.block_size_max);
                self.state = .{ .zstd = .init(in, self.buf, .{}) };
                self.reader = &self.state.zstd.reader;
            },
            .xz => {
                self.state = .{ .xz = try .init(in, gpa, try gpa.alloc(u8, 1 << 16)) };
                self.reader = &self.state.xz.reader;
            },
        }
    }

    pub fn deinit(self: *Stream) void {
        if (self.state == .xz) self.state.xz.deinit();
        self.gpa.free(self.buf);
    }
};

pub fn readFile(io: Io, gpa: Allocator, path: []const u8, consumer: anytype) !void {
    const f = try Io.Dir.cwd().openFile(io, path, .{});
    defer f.close(io);
    const len: usize = @intCast(try f.length(io));
    var mm = Io.File.MemoryMap.create(io, f, .{ .len = len, .protection = .{ .read = true }, .populate = true }) catch {
        var buf: [64 * 1024]u8 = undefined;
        var r = f.reader(io, &buf);
        return readFrom(gpa, &r.interface, consumer);
    };
    defer mm.destroy(io);
    const data = mm.memory[0..len];
    const cpus = std.Thread.getCpuCount() catch 1;
    if (cpus >= 3 and detect(data) == .gzip) parallel: {
        const buf = gpa.alloc(u8, 256 * 1024) catch break :parallel;
        defer gpa.free(buf);
        var par: inflate.Parallel = undefined;
        if (!(par.init(std.heap.smp_allocator, io, data, buf, cpus - 1) catch false)) break :parallel;
        defer par.deinit();
        consumer.take(&par.reader) catch {
            consumer.reset();
            break :parallel;
        };
        return;
    }
    var r: Io.Reader = .fixed(data);
    return readFrom(gpa, &r, consumer);
}

fn readFrom(gpa: Allocator, in: *Io.Reader, consumer: anytype) !void {
    var s: Stream = undefined;
    try s.init(gpa, in);
    defer s.deinit();
    return consumer.take(s.reader);
}

pub const Tar = struct {
    in: *Io.Reader,
    gpa: Allocator,
    long: std.ArrayList(u8) = .empty,
    body: Io.Writer.Allocating,
    size: u64 = 0,
    left: u64 = 0,

    pub const Entry = struct { path: []const u8, prefixed: bool, size: u64 };

    pub fn init(gpa: Allocator, in: *Io.Reader) Tar {
        return .{ .in = in, .gpa = gpa, .body = .init(gpa) };
    }

    pub fn deinit(self: *Tar) void {
        self.long.deinit(self.gpa);
        self.body.deinit();
    }

    pub fn next(self: *Tar) !?Entry {
        const in = self.in;
        var has_long = false;
        while (true) {
            in.discardAll64(self.left) catch return error.BadArchive;
            self.left = 0;
            const h = in.takeArray(512) catch |e| switch (e) {
                error.EndOfStream => return null,
                error.ReadFailed => return error.BadArchive,
            };
            if (h[0] == 0) {
                _ = in.discardRemaining() catch return error.BadArchive;
                return null;
            }
            if (!checksumOk(h)) return error.BadArchive;
            const size = octal(h[124..136]) orelse return error.BadArchive;
            self.size = size;
            self.left = std.mem.alignForward(u64, size, 512);
            switch (h[156]) {
                'L', 'x' => |flag| {
                    const data = try self.read();
                    const path = if (flag == 'L') std.mem.sliceTo(data, 0) else paxPath(data) orelse continue;
                    self.long.clearRetainingCapacity();
                    try self.long.appendSlice(self.gpa, path);
                    has_long = true;
                },
                '0', 0 => {
                    const name = std.mem.sliceTo(h[0..100], 0);
                    if (has_long) return .{ .path = self.long.items, .prefixed = false, .size = size };
                    return .{ .path = name, .prefixed = std.mem.eql(u8, h[257..262], "ustar") and h[345] != 0, .size = size };
                },
                else => has_long = false,
            }
        }
    }

    pub fn read(self: *Tar) ![]const u8 {
        const in = self.in;
        const size = self.size;
        const data = if (size <= in.buffer.len / 2) in.take(size) catch return error.BadArchive else blk: {
            self.body.clearRetainingCapacity();
            in.streamExact64(&self.body.writer, size) catch return error.BadArchive;
            break :blk self.body.written();
        };
        self.left -= size;
        self.size = 0;
        return data;
    }
};

fn checksumOk(h: *const [512]u8) bool {
    var unsigned: u32 = 0;
    var signed: i32 = 0;
    inline for (0..8) |i| {
        const chunk: @Vector(64, u8) = h[i * 64 ..][0..64].*;
        unsigned += @reduce(.Add, @as(@Vector(64, u32), chunk));
        signed += @reduce(.Add, @as(@Vector(64, i32), @as(@Vector(64, i8), @bitCast(chunk))));
    }
    for (h[148..156]) |b| {
        unsigned = unsigned - b + ' ';
        signed = signed - @as(i8, @bitCast(b)) + ' ';
    }
    const want = octal(h[148..156]) orelse return false;
    return want == unsigned or want == signed;
}

fn octal(field: []const u8) ?u64 {
    var i: usize = 0;
    while (i < field.len and field[i] == ' ') i += 1;
    var v: u64 = 0;
    var digits: usize = 0;
    while (i < field.len and field[i] >= '0' and field[i] <= '7') : (i += 1) {
        v = v * 8 + (field[i] - '0');
        digits += 1;
    }
    if (digits == 0 or (i < field.len and field[i] != 0 and field[i] != ' ')) return null;
    return v;
}

fn paxPath(data: []const u8) ?[]const u8 {
    var rest = data;
    var path: ?[]const u8 = null;
    while (rest.len > 0) {
        const sp = std.mem.findScalar(u8, rest, ' ') orelse return path;
        const len = std.fmt.parseInt(usize, rest[0..sp], 10) catch return path;
        if (len <= sp + 1 or len > rest.len) return path;
        const rec = rest[sp + 1 .. len - 1];
        if (std.mem.startsWith(u8, rec, "path=")) path = rec[5..];
        rest = rest[len..];
    }
    return path;
}

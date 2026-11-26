const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const magic = "#malta-tdb 1 ";

pub const Db = struct {
    data: []const u8 = "",
    offs: []align(1) const u32 = &.{},

    pub fn key(self: Db, i: usize) []const u8 {
        const rec = self.data[self.offs[i]..];
        return rec[0 .. std.mem.findScalar(u8, rec, '\t') orelse 0];
    }

    pub fn value(self: Db, i: usize) []const u8 {
        const rec = self.data[self.offs[i]..];
        const tab = std.mem.findScalar(u8, rec, '\t') orelse return "";
        return rec[tab + 1 .. std.mem.findScalarPos(u8, rec, tab, '\n') orelse rec.len];
    }

    pub fn len(self: Db) usize {
        return self.offs.len;
    }

    pub fn lower(self: Db, k: []const u8) usize {
        var lo: usize = 0;
        var hi: usize = self.offs.len;
        while (lo < hi) {
            const mid = lo + (hi - lo) / 2;
            if (std.mem.order(u8, self.key(mid), k) == .lt) lo = mid + 1 else hi = mid;
        }
        return lo;
    }

    pub fn get(self: Db, k: []const u8) ?[]const u8 {
        const i = self.lower(k);
        if (i < self.offs.len and std.mem.eql(u8, self.key(i), k)) return self.value(i);
        return null;
    }

    pub fn all(self: Db, k: []const u8) Iter {
        return .{ .db = self, .k = k, .i = self.lower(k) };
    }

    pub const Iter = struct {
        db: Db,
        k: []const u8,
        i: usize,

        pub fn next(it: *Iter) ?[]const u8 {
            if (it.i >= it.db.offs.len or !std.mem.eql(u8, it.db.key(it.i), it.k)) return null;
            defer it.i += 1;
            return it.db.value(it.i);
        }
    };

    pub fn open(io: Io, path: []const u8, sig: []const u8) ?Db {
        const f = Io.Dir.cwd().openFile(io, path, .{}) catch return null;
        defer f.close(io);
        const n: usize = @intCast(f.length(io) catch return null);
        if (n < 8 or n % 4 != 0) return null;
        var mm = Io.File.MemoryMap.create(io, f, .{ .len = n, .protection = .{ .read = true }, .populate = false }) catch return null;
        const count: usize = std.mem.readInt(u32, mm.memory[n - 4 ..][0..4], .little);
        if (count > (n - 4) / 4) return fail(io, &mm);
        const table = n - 4 - count * 4;
        const data = mm.memory[0..table];
        const nl = std.mem.findScalar(u8, data, '\n') orelse return fail(io, &mm);
        if (!std.mem.startsWith(u8, data, magic) or !std.mem.eql(u8, data[magic.len..nl], sig)) return fail(io, &mm);
        const offs = std.mem.bytesAsSlice(u32, mm.memory[table .. n - 4]);
        for (offs) |o| if (o >= data.len) return fail(io, &mm);
        return .{ .data = data, .offs = offs };
    }
};

fn fail(io: Io, mm: *Io.File.MemoryMap) ?Db {
    mm.destroy(io);
    return null;
}

pub const Builder = struct {
    gpa: Allocator,
    text: std.ArrayList(u8) = .empty,
    recs: std.ArrayList(Rec) = .empty,

    const Rec = struct { start: u32, klen: u32, order: u32 };

    pub fn init(gpa: Allocator) Builder {
        return .{ .gpa = gpa };
    }

    pub fn deinit(self: *Builder) void {
        self.text.deinit(self.gpa);
        self.recs.deinit(self.gpa);
    }

    pub fn add(self: *Builder, k: []const u8, v: []const u8) !void {
        if (k.len == 0 or v.len == 0) return;
        if (std.mem.findAny(u8, k, "\t\n") != null or std.mem.findAny(u8, v, "\t\n") != null) return;
        const start: u32 = @intCast(self.text.items.len);
        try self.text.appendSlice(self.gpa, k);
        try self.text.append(self.gpa, '\t');
        try self.text.appendSlice(self.gpa, v);
        try self.text.append(self.gpa, '\n');
        try self.recs.append(self.gpa, .{ .start = start, .klen = @intCast(k.len), .order = @intCast(self.recs.items.len) });
    }

    pub fn finish(self: *Builder, io: Io, gpa: Allocator, path: []const u8, sig: []const u8) !Db {
        const header = try std.fmt.allocPrint(gpa, "{s}{s}\n", .{ magic, sig });
        defer gpa.free(header);
        const text = self.text.items;
        std.mem.sort(Rec, self.recs.items, text, struct {
            fn lt(t: []const u8, a: Rec, b: Rec) bool {
                return switch (std.mem.order(u8, t[a.start..][0..a.klen], t[b.start..][0..b.klen])) {
                    .lt => true,
                    .gt => false,
                    .eq => a.order < b.order,
                };
            }
        }.lt);
        var out: std.ArrayList(u8) = .empty;
        errdefer out.deinit(gpa);
        try out.appendSlice(gpa, header);
        var offs: std.ArrayList(u32) = .empty;
        defer offs.deinit(gpa);
        var group: usize = 0;
        for (self.recs.items, 0..) |r, i| {
            const line = text[r.start .. std.mem.findScalarPos(u8, text, r.start, '\n').? + 1];
            const prev = self.recs.items[group];
            if (!std.mem.eql(u8, text[prev.start..][0..prev.klen], text[r.start..][0..r.klen])) group = i;
            const dup = for (self.recs.items[group..i]) |q| {
                if (std.mem.startsWith(u8, text[q.start..], line)) break true;
            } else false;
            if (dup) continue;
            try offs.append(gpa, @intCast(out.items.len));
            try out.appendSlice(gpa, line);
        }
        try out.appendNTimes(gpa, 0, std.mem.alignForward(usize, out.items.len, 4) - out.items.len);
        const table = out.items.len;
        for (offs.items) |o| try out.appendSlice(gpa, std.mem.asBytes(&std.mem.nativeToLittle(u32, o)));
        try out.appendSlice(gpa, std.mem.asBytes(&std.mem.nativeToLittle(u32, @intCast(offs.items.len))));
        save(io, path, out.items);
        const data = try out.toOwnedSlice(gpa);
        return .{ .data = data[0..table], .offs = std.mem.bytesAsSlice(u32, data[table .. data.len - 4]) };
    }
};

fn save(io: Io, path: []const u8, data: []const u8) void {
    if (path.len == 0) return;
    if (std.fs.path.dirname(path)) |d| Io.Dir.cwd().createDirPath(io, d) catch return;
    var buf: [Io.Dir.max_path_bytes]u8 = undefined;
    const tmp = std.fmt.bufPrint(&buf, "{s}.{d}.tmp", .{ path, std.os.linux.getpid() }) catch return;
    Io.Dir.cwd().writeFile(io, .{ .sub_path = tmp, .data = data }) catch return;
    Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), path, io) catch {};
}

test "built and reopened databases find every value of a key in insert order" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const path = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}/t.db", .{tmp.sub_path});
    var b: Builder = .init(a);
    for ([_][2][]const u8{ .{ "so:libz.so.1", "zlib" }, .{ "bin:sh", "bash" }, .{ "bin:sh", "dash" }, .{ "so:libc.so.6", "glibc" }, .{ "bin:sh", "bash" }, .{ "bin:shx", "x" }, .{ "a\tb", "c" } }) |kv| try b.add(kv[0], kv[1]);
    const built = try b.finish(std.testing.io, a, path, "sig1");
    const opened = Db.open(std.testing.io, path, "sig1").?;
    try std.testing.expect(Db.open(std.testing.io, path, "sig2") == null);
    for ([_]Db{ built, opened }) |db| {
        try std.testing.expectEqual(@as(usize, 5), db.len());
        try std.testing.expectEqualStrings("glibc", db.get("so:libc.so.6").?);
        try std.testing.expect(db.get("so:libc.so") == null and db.get("") == null and db.get("zz") == null);
        var it = db.all("bin:sh");
        try std.testing.expectEqualStrings("bash", it.next().?);
        try std.testing.expectEqualStrings("dash", it.next().?);
        try std.testing.expect(it.next() == null);
    }
}

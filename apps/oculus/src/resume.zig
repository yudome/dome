const std = @import("std");
const builtin = @import("builtin");
const Io = std.Io;

pub const max_entries = 500;

pub const Entry = struct { key: u64, pos: f64 };

pub fn key(file: []const u8, size: u64) u64 {
    var h = std.hash.Wyhash.init(0);
    h.update(file);
    h.update(std.mem.asBytes(&size));
    return h.final();
}

pub fn worthKeeping(pos: f64, duration: f64) bool {
    if (pos < 5) return false;
    if (duration > 0 and pos > duration - 10) return false;
    return true;
}

pub const Cache = struct {
    gpa: std.mem.Allocator,
    entries: std.ArrayList(Entry) = .empty,

    pub fn init(gpa: std.mem.Allocator) Cache {
        return .{ .gpa = gpa };
    }

    pub fn deinit(self: *Cache) void {
        self.entries.deinit(self.gpa);
    }

    pub fn parse(self: *Cache, text: []const u8) void {
        var lines = std.mem.tokenizeScalar(u8, text, '\n');
        while (lines.next()) |line| {
            var parts = std.mem.tokenizeScalar(u8, line, ' ');
            const k = std.fmt.parseInt(u64, parts.next() orelse continue, 16) catch continue;
            const p = std.fmt.parseFloat(f64, parts.next() orelse continue) catch continue;
            if (!std.math.isFinite(p) or p < 0) continue;
            self.put(k, p);
        }
    }

    pub fn serialize(self: *const Cache, gpa: std.mem.Allocator) ![]u8 {
        var out: std.ArrayList(u8) = .empty;
        errdefer out.deinit(gpa);
        for (self.entries.items) |e| {
            var buf: [64]u8 = undefined;
            try out.appendSlice(gpa, try std.mem.print(&buf, "{x:0>16} {d:.3}\n", .{ e.key, e.pos }));
        }
        return out.toOwnedSlice(gpa);
    }

    fn find(self: *const Cache, k: u64) ?usize {
        for (self.entries.items, 0..) |e, i| if (e.key == k) return i;
        return null;
    }

    pub fn get(self: *const Cache, k: u64) ?f64 {
        const i = self.find(k) orelse return null;
        return self.entries.items[i].pos;
    }

    pub fn remove(self: *Cache, k: u64) void {
        if (self.find(k)) |i| _ = self.entries.orderedRemove(i);
    }

    pub fn put(self: *Cache, k: u64, pos: f64) void {
        self.remove(k);
        if (self.entries.items.len >= max_entries) _ = self.entries.orderedRemove(0);
        self.entries.append(self.gpa, .{ .key = k, .pos = pos }) catch {};
    }
};

pub fn path(buf: []u8, home: ?[]const u8, xdg_cache: ?[]const u8) ?[]const u8 {
    if (builtin.os.tag == .macos) {
        const h = home orelse return null;
        return std.mem.print(buf, "{s}/Library/Caches/oculus/resume", .{h}) catch null;
    }
    if (xdg_cache) |x| if (x.len > 0) return std.mem.print(buf, "{s}/oculus/resume", .{x}) catch null;
    const h = home orelse return null;
    return std.mem.print(buf, "{s}/.cache/oculus/resume", .{h}) catch null;
}

pub fn load(cache: *Cache, io: Io, file: []const u8) void {
    const text = Io.Dir.cwd().readFileAlloc(io, file, cache.gpa, .limited(1 << 20)) catch return;
    defer cache.gpa.free(text);
    cache.parse(text);
}

pub fn save(cache: *const Cache, io: Io, file: []const u8) void {
    const data = cache.serialize(cache.gpa) catch return;
    defer cache.gpa.free(data);
    if (std.fs.path.dirname(file)) |dir| Io.Dir.cwd().createDirPath(io, dir) catch return;
    Io.Dir.cwd().writeFile(io, .{ .sub_path = file, .data = data }) catch {};
}

test "key depends on path and size" {
    try std.testing.expect(key("/a.mkv", 10) == key("/a.mkv", 10));
    try std.testing.expect(key("/a.mkv", 10) != key("/a.mkv", 11));
    try std.testing.expect(key("/a.mkv", 10) != key("/b.mkv", 10));
}

test "worth keeping skips start and end" {
    try std.testing.expect(!worthKeeping(2, 100));
    try std.testing.expect(worthKeeping(50, 100));
    try std.testing.expect(!worthKeeping(95, 100));
    try std.testing.expect(worthKeeping(50, 0));
}

test "cache round trip, update moves to end, trims oldest" {
    const gpa = std.testing.allocator;
    var cache = Cache.init(gpa);
    defer cache.deinit();
    cache.put(1, 10.5);
    cache.put(2, 20);
    cache.put(1, 12.25);
    try std.testing.expectEqual(@as(usize, 2), cache.entries.items.len);
    try std.testing.expectEqual(@as(u64, 1), cache.entries.items[1].key);
    const text = try cache.serialize(gpa);
    defer gpa.free(text);
    var back = Cache.init(gpa);
    defer back.deinit();
    back.parse(text);
    back.parse("garbage\nzz 1\n0000000000000003 nan\n");
    try std.testing.expectEqual(@as(?f64, 12.25), back.get(1));
    try std.testing.expectEqual(@as(?f64, 20), back.get(2));
    try std.testing.expectEqual(@as(?f64, null), back.get(3));
    for (0..max_entries + 5) |i| back.put(100 + i, 1);
    try std.testing.expectEqual(@as(usize, max_entries), back.entries.items.len);
    try std.testing.expectEqual(@as(?f64, null), back.get(1));
    back.remove(104 + max_entries);
    try std.testing.expectEqual(@as(?f64, null), back.get(104 + max_entries));
}

test "cache file save and load" {
    const gpa = std.testing.allocator;
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var dir_buf: [1024]u8 = undefined;
    const n = try tmp.dir.realPathFile(io, ".", &dir_buf);
    var file_buf: [1100]u8 = undefined;
    const file = try std.mem.print(&file_buf, "{s}/sub/resume", .{dir_buf[0..n]});
    var cache = Cache.init(gpa);
    defer cache.deinit();
    cache.put(key("/x.mp4", 5), 42);
    save(&cache, io, file);
    var back = Cache.init(gpa);
    defer back.deinit();
    load(&back, io, file);
    try std.testing.expectEqual(@as(?f64, 42), back.get(key("/x.mp4", 5)));
}

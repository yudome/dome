const std = @import("std");
const Io = std.Io;

pub const video_exts = [_][]const u8{ "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "ogv" };
pub const audio_exts = [_][]const u8{ "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "oga", "wma", "aiff", "aif", "ape", "wv", "mka", "alac" };

pub fn isMedia(name: []const u8) bool {
    const ext = std.fs.path.extension(name);
    if (ext.len < 2 or name[0] == '.') return false;
    for (video_exts ++ audio_exts) |e| if (std.ascii.eqlIgnoreCase(ext[1..], e)) return true;
    return false;
}

fn digits(s: []const u8, i: usize) usize {
    var j = i;
    while (j < s.len and std.ascii.isDigit(s[j])) j += 1;
    return j;
}

pub fn naturalOrder(a: []const u8, b: []const u8) std.math.Order {
    var i: usize = 0;
    var j: usize = 0;
    while (i < a.len and j < b.len) {
        if (std.ascii.isDigit(a[i]) and std.ascii.isDigit(b[j])) {
            const ie = digits(a, i);
            const je = digits(b, j);
            var na = std.mem.trimStart(u8, a[i..ie], "0");
            var nb = std.mem.trimStart(u8, b[j..je], "0");
            if (na.len != nb.len) return std.math.order(na.len, nb.len);
            const o = std.mem.order(u8, na, nb);
            if (o != .eq) return o;
            na = a[i..ie];
            nb = b[j..je];
            if (na.len != nb.len) return std.math.order(na.len, nb.len);
            i = ie;
            j = je;
            continue;
        }
        const ca = std.ascii.toLower(a[i]);
        const cb = std.ascii.toLower(b[j]);
        if (ca != cb) return std.math.order(ca, cb);
        i += 1;
        j += 1;
    }
    const rest = std.math.order(a.len - i, b.len - j);
    if (rest != .eq) return rest;
    return std.mem.order(u8, a, b);
}

fn less(_: void, a: []const u8, b: []const u8) bool {
    return naturalOrder(a, b) == .lt;
}

pub fn sort(names: [][]const u8) void {
    std.mem.sort([]const u8, names, {}, less);
}

pub fn neighbor(sorted: []const []const u8, current: []const u8, step: i32) ?[]const u8 {
    var idx: ?usize = null;
    for (sorted, 0..) |n, i| if (std.mem.eql(u8, n, current)) {
        idx = i;
        break;
    };
    if (idx == null) {
        var pos: usize = 0;
        while (pos < sorted.len and naturalOrder(sorted[pos], current) == .lt) pos += 1;
        if (step > 0) return if (pos < sorted.len) sorted[pos] else null;
        return if (pos > 0) sorted[pos - 1] else null;
    }
    const next = @as(i64, @intCast(idx.?)) + step;
    if (next < 0 or next >= sorted.len) return null;
    return sorted[@intCast(next)];
}

pub fn sibling(io: Io, gpa: std.mem.Allocator, file: []const u8, step: i32, out: []u8) ?[]const u8 {
    const dir_path = std.fs.path.dirname(file) orelse return null;
    const base = std.fs.path.basename(file);
    var dir = Io.Dir.cwd().openDir(io, dir_path, .{ .iterate = true }) catch return null;
    defer dir.close(io);
    var arena = std.heap.ArenaAllocator.init(gpa);
    defer arena.deinit();
    const a = arena.allocator();
    var names: std.ArrayList([]const u8) = .empty;
    var it = dir.iterate();
    while (it.next(io) catch null) |e| {
        if (e.kind != .file and e.kind != .sym_link) continue;
        if (!isMedia(e.name)) continue;
        names.append(a, a.dupe(u8, e.name) catch return null) catch return null;
    }
    sort(names.items);
    const name = neighbor(names.items, base, step) orelse return null;
    return std.mem.print(out, "{s}/{s}", .{ dir_path, name }) catch null;
}

test "media filter" {
    try std.testing.expect(isMedia("a.MKV"));
    try std.testing.expect(isMedia("song.flac"));
    try std.testing.expect(!isMedia("notes.txt"));
    try std.testing.expect(!isMedia(".hidden.mp4"));
    try std.testing.expect(!isMedia("mp4"));
}

test "natural order" {
    var names = [_][]const u8{ "ep10.mkv", "Ep2.mkv", "ep1.mkv", "ep02.mkv", "b.mkv", "A.mkv", "ep1b.mkv" };
    sort(&names);
    const want = [_][]const u8{ "A.mkv", "b.mkv", "ep1.mkv", "ep1b.mkv", "Ep2.mkv", "ep02.mkv", "ep10.mkv" };
    for (want, names) |w, n| try std.testing.expectEqualStrings(w, n);
}

test "neighbors stop at the ends" {
    const list = [_][]const u8{ "1.mp4", "2.mp4", "10.mp4" };
    try std.testing.expectEqualStrings("10.mp4", neighbor(&list, "2.mp4", 1).?);
    try std.testing.expectEqualStrings("1.mp4", neighbor(&list, "2.mp4", -1).?);
    try std.testing.expect(neighbor(&list, "10.mp4", 1) == null);
    try std.testing.expect(neighbor(&list, "1.mp4", -1) == null);
    try std.testing.expectEqualStrings("10.mp4", neighbor(&list, "3.mp4", 1).?);
    try std.testing.expectEqualStrings("2.mp4", neighbor(&list, "3.mp4", -1).?);
}

test "sibling reads the folder" {
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    for ([_][]const u8{ "b2.mp4", "b10.mp4", "b1.mp4", "cover.jpg" }) |n| try tmp.dir.writeFile(io, .{ .sub_path = n, .data = "" });
    var dir_buf: [1024]u8 = undefined;
    const n = try tmp.dir.realPathFile(io, ".", &dir_buf);
    var file_buf: [1100]u8 = undefined;
    const file = try std.mem.print(&file_buf, "{s}/b2.mp4", .{dir_buf[0..n]});
    var out: [1100]u8 = undefined;
    const next = sibling(io, std.testing.allocator, file, 1, &out).?;
    try std.testing.expectEqualStrings("b10.mp4", std.fs.path.basename(next));
    const prev = sibling(io, std.testing.allocator, file, -1, &out).?;
    try std.testing.expectEqualStrings("b1.mp4", std.fs.path.basename(prev));
}

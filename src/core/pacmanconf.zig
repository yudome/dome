const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;

pub fn parseRepos(gpa: Allocator, text: []const u8) ![]const []const u8 {
    var found: std.ArrayList([]const u8) = .empty;
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (line.len < 3 or line[0] != '[' or line[line.len - 1] != ']') continue;
        const name = std.mem.trim(u8, line[1 .. line.len - 1], " \t");
        if (name.len == 0 or std.mem.eql(u8, name, "options")) continue;
        try found.append(gpa, name);
    }
    return found.toOwnedSlice(gpa);
}

pub fn repos(io: Io, gpa: Allocator, conf_path: []const u8, dbpath: []const u8) ![]const []const u8 {
    if (Io.Dir.cwd().readFileAlloc(io, conf_path, gpa, .limited(1 << 20))) |text| {
        const r = try parseRepos(gpa, text);
        if (r.len > 0) return r;
    } else |_| {}

    var list: std.ArrayList([]const u8) = .empty;
    const sync = try std.fmt.allocPrint(gpa, "{s}/sync", .{dbpath});
    var dir = Io.Dir.cwd().openDir(io, sync, .{ .iterate = true }) catch return list.toOwnedSlice(gpa);
    defer dir.close(io);
    var it = dir.iterate();
    while (try it.next(io)) |e| {
        if (std.mem.endsWith(u8, e.name, ".db")) try list.append(gpa, try gpa.dupe(u8, e.name[0 .. e.name.len - 3]));
    }
    std.mem.sort([]const u8, list.items, {}, struct {
        fn lt(_: void, a: []const u8, b: []const u8) bool {
            return std.mem.order(u8, a, b) == .lt;
        }
    }.lt);
    return list.toOwnedSlice(gpa);
}

test "parseRepos keeps order and skips options and comments" {
    const gpa = std.testing.allocator;
    const conf =
        \\[options]
        \\HoldPkg = pacman glibc
        \\# [testing]
        \\[core]
        \\Include = /etc/pacman.d/mirrorlist
        \\
        \\  [extra]
        \\[cachyos-v3]
        \\Server = file:///repo
    ;
    const r = try parseRepos(gpa, conf);
    defer gpa.free(r);
    try std.testing.expectEqual(@as(usize, 3), r.len);
    try std.testing.expectEqualStrings("core", r[0]);
    try std.testing.expectEqualStrings("extra", r[1]);
    try std.testing.expectEqualStrings("cachyos-v3", r[2]);
}

const std = @import("std");

pub fn main(init: std.process.Init) !u8 {
    const io = init.io;
    const gpa = init.gpa;
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    if (args.len != 2) {
        std.debug.print("usage: cache-verify FOLDER\n", .{});
        return 2;
    }
    const buffer = try gpa.alloc(u8, 1 << 20);
    defer gpa.free(buffer);
    var checked: usize = 0;
    var bad: usize = 0;
    for ([_][]const u8{ "", ".exec" }) |suffix| {
        const path = try std.fmt.allocPrint(gpa, "{s}{s}/d2", .{ args[1], suffix });
        defer gpa.free(path);
        var folder = std.Io.Dir.cwd().openDir(io, path, .{ .iterate = true }) catch continue;
        defer folder.close(io);
        var entries = folder.iterate();
        while (try entries.next(io)) |entry| {
            const file = folder.openFile(io, entry.name, .{}) catch continue;
            defer file.close(io);
            const whole = matches(io, file, entry.name, buffer) catch false;
            checked += 1;
            if (whole) continue;
            bad += 1;
            std.debug.print("damaged: {s}/{s}\n", .{ path, entry.name });
            try folder.deleteFile(io, entry.name);
        }
    }
    std.debug.print("{d} files checked, {d} damaged and removed\n", .{ checked, bad });
    return if (bad == 0) 0 else 1;
}

fn matches(io: std.Io, file: std.Io.File, name: []const u8, buffer: []u8) !bool {
    var parts = std.mem.splitScalar(u8, name, '-');
    const wanted = parts.next() orelse return false;
    const size = try std.fmt.parseInt(u64, parts.next() orelse return false, 10);
    var hasher = std.crypto.hash.Blake3.init(.{});
    var offset: u64 = 0;
    while (true) {
        const count = try file.readPositionalAll(io, buffer, offset);
        if (count == 0) break;
        hasher.update(buffer[0..count]);
        offset += count;
    }
    var found: [32]u8 = undefined;
    hasher.final(&found);
    return offset == size and std.mem.eql(u8, &std.fmt.bytesToHex(found, .lower), wanted);
}

test "a damaged file is seen" {
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const empty = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    var file = try tmp.dir.createFile(io, "x", .{ .read = true });
    defer file.close(io);
    var buffer: [16]u8 = undefined;
    try std.testing.expect(try matches(io, file, empty ++ "-0-0", &buffer));
    try file.writeStreamingAll(io, "x");
    try std.testing.expect(!try matches(io, file, empty ++ "-0-0", &buffer));
}

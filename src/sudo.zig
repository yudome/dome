const std = @import("std");

extern "c" fn setgroups(size: usize, list: ?[*]const std.c.gid_t) c_int;

pub fn drop(io: std.Io, arena: std.mem.Allocator, env: *std.process.Environ.Map) !bool {
    if (std.os.linux.geteuid() != 0) return false;
    const user = env.get("SUDO_USER") orelse return false;
    const uid = std.fmt.parseInt(u32, env.get("SUDO_UID") orelse return false, 10) catch return false;
    const gid = std.fmt.parseInt(u32, env.get("SUDO_GID") orelse return false, 10) catch return false;
    if (uid == 0) return false;
    const home = homeOf(try std.Io.Dir.cwd().readFileAlloc(io, "/etc/passwd", arena, .limited(16 << 20)), uid) orelse return false;
    if (setgroups(0, null) != 0 or std.c.setgid(gid) != 0 or std.c.setuid(uid) != 0) return error.DropPrivileges;
    try env.put("HOME", home);
    try env.put("USER", user);
    try env.put("LOGNAME", user);
    return true;
}

fn homeOf(passwd: []const u8, uid: u32) ?[]const u8 {
    var lines = std.mem.tokenizeScalar(u8, passwd, '\n');
    while (lines.next()) |l| {
        var f = std.mem.splitScalar(u8, l, ':');
        _ = f.next();
        _ = f.next();
        const u = std.fmt.parseInt(u32, f.next() orelse continue, 10) catch continue;
        if (u != uid) continue;
        _ = f.next();
        _ = f.next();
        return f.next();
    }
    return null;
}

test homeOf {
    const p = "root:x:0:0::/root:/bin/bash\ngabe:x:1000:1000:Gabe:/home/gabe:/bin/zsh\n";
    try std.testing.expectEqualStrings("/home/gabe", homeOf(p, 1000).?);
    try std.testing.expect(homeOf(p, 7) == null);
}

pub fn keepAlive(io: std.Io) void {
    while (true) {
        std.Io.sleep(io, .fromSeconds(60), .awake) catch return;
        var c = std.process.spawn(io, .{ .argv = &.{ "sudo", "-n", "-v" }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch continue;
        _ = c.wait(io) catch {};
    }
}


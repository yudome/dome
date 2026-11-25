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

pub const Mirror = struct { server: []const u8, cache_dir: []const u8, sig_required: bool };

pub fn mirror(io: Io, gpa: Allocator, conf_path: []const u8, repo: []const u8) ?Mirror {
    const text = Io.Dir.cwd().readFileAlloc(io, conf_path, gpa, .limited(1 << 20)) catch return null;
    var arch: []const u8 = @tagName(@import("builtin").cpu.arch);
    var cache_dir: []const u8 = "/var/cache/pacman/pkg";
    var server: ?[]const u8 = null;
    var global_sig = true;
    var repo_sig: ?bool = null;
    var section: []const u8 = "";
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (line.len > 2 and line[0] == '[' and line[line.len - 1] == ']') {
            section = std.mem.trim(u8, line[1 .. line.len - 1], " \t");
            continue;
        }
        const eq = std.mem.findScalar(u8, line, '=') orelse continue;
        if (line[0] == '#') continue;
        const key = std.mem.trim(u8, line[0..eq], " \t");
        const val = std.mem.trim(u8, line[eq + 1 ..], " \t");
        if (std.mem.eql(u8, section, "options")) {
            if (std.mem.eql(u8, key, "Architecture") and !std.mem.eql(u8, val, "auto")) arch = val[0 .. std.mem.findScalar(u8, val, ' ') orelse val.len];
            if (std.mem.eql(u8, key, "CacheDir")) cache_dir = std.mem.trimEnd(u8, val[0 .. std.mem.findScalar(u8, val, ' ') orelse val.len], "/");
            if (std.mem.eql(u8, key, "SigLevel")) global_sig = sigRequired(val, global_sig);
        } else if (std.mem.eql(u8, section, repo)) {
            if (std.mem.eql(u8, key, "SigLevel")) repo_sig = sigRequired(val, global_sig);
            if (server != null) continue;
            if (std.mem.eql(u8, key, "Server")) server = val;
            if (std.mem.eql(u8, key, "Include")) server = firstServer(io, gpa, val);
        }
    }
    const raw = server orelse return null;
    const a = std.mem.replaceOwned(u8, gpa, raw, "$repo", repo) catch return null;
    return .{ .server = std.mem.trimEnd(u8, std.mem.replaceOwned(u8, gpa, a, "$arch", arch) catch return null, "/"), .cache_dir = cache_dir, .sig_required = repo_sig orelse global_sig };
}

fn sigRequired(level: []const u8, start: bool) bool {
    var req = start;
    var it = std.mem.tokenizeAny(u8, level, " \t");
    while (it.next()) |raw| {
        if (std.mem.startsWith(u8, raw, "Database")) continue;
        const t = if (std.mem.startsWith(u8, raw, "Package")) raw["Package".len..] else raw;
        if (std.mem.eql(u8, t, "Required")) req = true;
        if (std.mem.eql(u8, t, "Optional") or std.mem.eql(u8, t, "Never")) req = false;
    }
    return req;
}

fn firstServer(io: Io, gpa: Allocator, path: []const u8) ?[]const u8 {
    const text = Io.Dir.cwd().readFileAlloc(io, path, gpa, .limited(1 << 20)) catch return null;
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (!std.mem.startsWith(u8, line, "Server")) continue;
        const eq = std.mem.findScalar(u8, line, '=') orelse continue;
        if (std.mem.trim(u8, line[0..eq], " \t").len != "Server".len) continue;
        return std.mem.trim(u8, line[eq + 1 ..], " \t");
    }
    return null;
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

test "mirror finds the first server through an include and fills in repo and arch" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(gpa, ".zig-cache/tmp/{s}", .{tmp.sub_path});
    const list = try std.fmt.allocPrint(gpa, "{s}/mirrorlist", .{dir});
    try Io.Dir.cwd().writeFile(std.testing.io, .{ .sub_path = list, .data = "#Server = https://old/$repo\nServer = https://fast.example/$repo/os/$arch/\nServer = https://slow.example/$repo\n" });
    const conf = try std.fmt.allocPrint(gpa, "{s}/pacman.conf", .{dir});
    try Io.Dir.cwd().writeFile(std.testing.io, .{ .sub_path = conf, .data = try std.fmt.allocPrint(gpa, "[options]\nArchitecture = x86_64 x86_64_v3\nCacheDir = /c/pkg/\nSigLevel = Required DatabaseOptional\n[core]\nServer = file:///core\nSigLevel = PackageOptional\n[extra]\nInclude = {s}\n", .{list}) });
    const m = mirror(std.testing.io, gpa, conf, "extra").?;
    try std.testing.expectEqualStrings("https://fast.example/extra/os/x86_64", m.server);
    try std.testing.expectEqualStrings("/c/pkg", m.cache_dir);
    try std.testing.expect(m.sig_required);
    const core = mirror(std.testing.io, gpa, conf, "core").?;
    try std.testing.expectEqualStrings("file:///core", core.server);
    try std.testing.expect(!core.sig_required);
    try std.testing.expect(mirror(std.testing.io, gpa, conf, "multilib") == null);
}

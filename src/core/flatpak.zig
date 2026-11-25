const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;

pub const App = struct {
    id: []const u8,
    version: []const u8 = "",
    name: []const u8 = "",
    desc: []const u8 = "",
};

pub fn available(ctx: *const Ctx) bool {
    return ctx.hasCmd("flatpak");
}

pub fn remote(ctx: *const Ctx) []const u8 {
    return ctx.env.get("MALTA_FLATPAK_REMOTE") orelse "flathub";
}

pub fn looksLikeAppId(s: []const u8) bool {
    return std.mem.countScalar(u8, s, '.') >= 2 and std.mem.findScalar(u8, s, '/') == null and
        std.mem.findScalar(u8, s, ' ') == null;
}

pub fn parseColumns(gpa: std.mem.Allocator, text: []const u8, with_desc: bool) ![]App {
    var out: std.ArrayList(App) = .empty;
    var it = std.mem.tokenizeScalar(u8, text, '\n');
    while (it.next()) |line| {
        var f = std.mem.splitScalar(u8, line, '\t');
        const id = std.mem.trim(u8, f.next() orelse continue, " ");
        if (id.len == 0 or !looksLikeAppId(id)) continue;
        const app: App = .{
            .id = id,
            .version = std.mem.trim(u8, f.next() orelse "", " "),
            .name = std.mem.trim(u8, f.next() orelse "", " "),
            .desc = if (with_desc) std.mem.trim(u8, f.next() orelse "", " ") else "",
        };
        try out.append(gpa, app);
    }
    return out.toOwnedSlice(gpa);
}

pub fn list(ctx: *const Ctx) ![]App {
    if (!available(ctx)) return &.{};
    const r = ctx.capture(&.{ "flatpak", "list", "--app", "--columns=application,version,name" }, null) catch return &.{};
    if (r.code != 0) return &.{};
    return parseColumns(ctx.arena, r.stdout, false);
}

pub fn searchArgv(term: []const u8) [4][]const u8 {
    return .{ "flatpak", "search", "--columns=application,version,name,description", term };
}

pub fn install(ctx: *const Ctx, ids: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "install", "-y", "--noninteractive" });
    if (ctx.env.get("MALTA_FLATPAK_USER") != null) try argv.append(ctx.arena, "--user");
    try argv.append(ctx.arena, remote(ctx));
    try argv.appendSlice(ctx.arena, ids);
    try ctx.run(argv.items);
}

pub fn remove(ctx: *const Ctx, ids: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "uninstall", "-y", "--noninteractive" });
    try argv.appendSlice(ctx.arena, ids);
    try ctx.run(argv.items);
}

pub fn update(ctx: *const Ctx) !void {
    try ctx.run(&.{ "flatpak", "update", "-y", "--noninteractive" });
}

test "looksLikeAppId" {
    try std.testing.expect(looksLikeAppId("org.gimp.GIMP"));
    try std.testing.expect(looksLikeAppId("com.spotify.Client"));
    try std.testing.expect(!looksLikeAppId("ripgrep"));
    try std.testing.expect(!looksLikeAppId("python3.12"));
}

test "parseColumns skips headers and blank fields" {
    const gpa = std.testing.allocator;
    const text = "Application ID\tVersion\tName\norg.gimp.GIMP\t2.10.38\tGIMP\ncom.spotify.Client\t\tSpotify\n";
    const apps = try parseColumns(gpa, text, false);
    defer gpa.free(apps);
    try std.testing.expectEqual(@as(usize, 2), apps.len);
    try std.testing.expectEqualStrings("2.10.38", apps[0].version);
    try std.testing.expectEqualStrings("Spotify", apps[1].name);
}

const std = @import("std");
const builtin = @import("builtin");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const Ctx = @import("../ctx.zig").Ctx;
const alpmdb = @import("alpmdb.zig");
const unpack = @import("unpack.zig");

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

pub const index_magic = "#malta-flathub 1 ";

pub fn loadIndex(ctx: *const Ctx) ?alpmdb.Index {
    const user = ctx.env.get("FLATPAK_USER_DIR") orelse (ctx.path("{s}/flatpak", .{std.fs.path.dirname(ctx.data_dir) orelse "."}) catch return null);
    const system = ctx.env.get("FLATPAK_SYSTEM_DIR") orelse "/var/lib/flatpak";
    var files: std.ArrayList([]const u8) = .empty;
    var sig: std.ArrayList(u8) = .empty;
    for ([_][]const u8{ user, system }) |base| for ([_][]const u8{ "appstream.xml", "appstream.xml.gz" }) |name| {
        const p = ctx.path("{s}/appstream/{s}/{s}/active/{s}", .{ base, remote(ctx), @tagName(builtin.cpu.arch), name }) catch return null;
        const st = Io.Dir.cwd().statFile(ctx.io, p, .{}) catch continue;
        files.append(ctx.arena, p) catch return null;
        sig.print(ctx.arena, "{s}:{d}:{d};", .{ p, st.size, st.mtime.toNanoseconds() }) catch return null;
        break;
    };
    if (files.items.len == 0) return null;
    const path = ctx.path("{s}/flathub.idx", .{ctx.cache_dir}) catch return null;
    if (alpmdb.openCache(ctx.io, path, index_magic, sig.items)) |idx| return idx;
    var text: std.ArrayList(u8) = .empty;
    text.print(ctx.arena, "{s}{s}\n", .{ index_magic, sig.items }) catch return null;
    var seen: std.StringHashMapUnmanaged(void) = .empty;
    for (files.items) |p| unpack.readFile(ctx.io, ctx.gpa, p, Appstream{ .gpa = ctx.arena, .out = &text, .seen = &seen, .mark = text.items.len }) catch return null;
    return alpmdb.finish(ctx.io, ctx.arena, &text, path) catch null;
}

const Appstream = struct {
    gpa: Allocator,
    out: *std.ArrayList(u8),
    seen: *std.StringHashMapUnmanaged(void),
    mark: usize,

    pub fn take(self: Appstream, in: *Io.Reader) !void {
        return indexAppstream(self.gpa, in, self.out, self.seen);
    }

    pub fn reset(self: Appstream) void {
        var it = std.mem.splitScalar(u8, self.out.items[self.mark..], '\n');
        while (it.next()) |line| if (alpmdb.parseLine(line)) |p| {
            _ = self.seen.remove(p.name);
        };
        self.out.items.len = self.mark;
    }
};

const Field = enum { none, id, name, summary, bundle };

pub fn indexAppstream(gpa: Allocator, r: *Io.Reader, out: *std.ArrayList(u8), seen: *std.StringHashMapUnmanaged(void)) !void {
    var depth: usize = 0;
    var field: Field = .none;
    var vals: [4]std.ArrayList(u8) = @splat(.empty);
    var version: std.ArrayList(u8) = .empty;
    while (try r.takeDelimiter('<')) |text| {
        if (field != .none) try decode(gpa, &vals[@backingInt(field) - 1], text);
        const tag = (try r.takeDelimiter('>')) orelse break;
        if (tag.len == 0 or tag[0] == '?' or tag[0] == '!') continue;
        if (tag[0] == '/') {
            field = .none;
            depth -|= 1;
            if (depth == 0 and std.mem.eql(u8, tag[1..], "component")) try emit(gpa, out, seen, &vals, version.items);
            continue;
        }
        const end = std.mem.findAny(u8, tag, " \t\n/") orelse tag.len;
        const name = tag[0..end];
        const closed = tag[tag.len - 1] == '/';
        if (depth == 0) {
            if (!std.mem.eql(u8, name, "component")) continue;
            for (&vals) |*v| v.clearRetainingCapacity();
            version.clearRetainingCapacity();
        } else if (depth == 1 and !closed and std.mem.find(u8, tag, "xml:lang") == null) {
            field = std.meta.stringToEnum(Field, name) orelse .none;
            if (field != .none and vals[@backingInt(field) - 1].items.len > 0) field = .none;
        } else if (depth == 2 and version.items.len == 0 and std.mem.eql(u8, name, "release")) {
            if (std.mem.find(u8, tag, " version=\"")) |at| {
                const v = tag[at + 10 ..];
                try decode(gpa, &version, v[0 .. std.mem.findScalar(u8, v, '"') orelse v.len]);
            }
        }
        if (!closed) depth += 1;
    }
}

fn emit(gpa: Allocator, out: *std.ArrayList(u8), seen: *std.StringHashMapUnmanaged(void), vals: *[4]std.ArrayList(u8), version: []const u8) !void {
    var id = std.mem.trim(u8, vals[0].items, " \n\t");
    var bundle = std.mem.splitScalar(u8, std.mem.trim(u8, vals[3].items, " \n\t"), '/');
    _ = bundle.next();
    if (bundle.next()) |b| {
        if (b.len > 0) id = b;
    } else if (std.mem.endsWith(u8, id, ".desktop")) id = id[0 .. id.len - ".desktop".len];
    if (id.len == 0 or seen.contains(id)) return;
    try seen.put(gpa, try gpa.dupe(u8, id), {});
    const name = std.mem.trim(u8, vals[1].items, " \n\t");
    const summary = std.mem.trim(u8, vals[2].items, " \n\t");
    const desc = try std.fmt.allocPrint(gpa, "{s}{s}{s}", .{ name, if (name.len > 0 and summary.len > 0) " - " else "", summary });
    try alpmdb.appendLine(out, gpa, .{ .repo = "flatpak", .name = id, .version = version, .desc = desc });
}

fn decode(gpa: Allocator, out: *std.ArrayList(u8), text: []const u8) !void {
    var rest = text;
    while (std.mem.findScalar(u8, rest, '&')) |amp| {
        try out.appendSlice(gpa, rest[0..amp]);
        const semi = std.mem.findScalarPos(u8, rest, amp, ';') orelse break;
        const ent = rest[amp + 1 .. semi];
        const named = std.StaticStringMap(u8).initComptime(.{ .{ "amp", '&' }, .{ "lt", '<' }, .{ "gt", '>' }, .{ "quot", '"' }, .{ "apos", '\'' } });
        if (named.get(ent)) |c| {
            try out.append(gpa, c);
        } else if (ent.len > 1 and ent[0] == '#') {
            const cp = (if (ent[1] == 'x') std.fmt.parseInt(u21, ent[2..], 16) else std.fmt.parseInt(u21, ent[1..], 10)) catch 0xfffd;
            var u: [4]u8 = undefined;
            try out.appendSlice(gpa, u[0 .. std.unicode.utf8Encode(cp, &u) catch 0]);
        } else try out.appendSlice(gpa, rest[amp .. semi + 1]);
        rest = rest[semi + 1 ..];
    }
    try out.appendSlice(gpa, rest);
}

pub fn installArgv(ctx: *const Ctx, ids: []const []const u8) ![]const []const u8 {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "install", "-y", "--noninteractive" });
    if (ctx.env.get("MALTA_FLATPAK_USER") != null) try argv.append(ctx.arena, "--user");
    try argv.append(ctx.arena, remote(ctx));
    try argv.appendSlice(ctx.arena, ids);
    return argv.items;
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

test "indexAppstream reads ids, untranslated names, summaries and the newest release" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const xml =
        \\<?xml version="1.0" encoding="UTF-8"?>
        \\<components version="0.8" origin="flatpak">
        \\  <component type="desktop-application">
        \\    <id>com.github.tchx84.Flatseal</id>
        \\    <name xml:lang="ar">x</name>
        \\    <name>Flatseal</name>
        \\    <summary xml:lang="de">y</summary>
        \\    <summary>Manage Flatpak permissions &amp; more</summary>
        \\    <developer><name>Martin Abente</name></developer>
        \\    <releases><release timestamp="1" version="2.3.0"/><release version="2.2.0"/></releases>
        \\    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/50">app/com.github.tchx84.Flatseal/x86_64/stable</bundle>
        \\  </component>
        \\  <component type="desktop"><id>org.old.App.desktop</id><name>Old</name><!-- note --></component>
        \\  <component type="desktop"><id>org.old.App</id><name>Duplicate</name></component>
        \\</components>
        \\
    ;
    var in: Io.Reader = .fixed(xml);
    var out: std.ArrayList(u8) = .empty;
    var seen: std.StringHashMapUnmanaged(void) = .empty;
    try indexAppstream(gpa, &in, &out, &seen);
    var it = std.mem.splitScalar(u8, std.mem.trimEnd(u8, out.items, "\n"), '\n');
    const a = alpmdb.parseLine(it.next().?).?;
    try std.testing.expectEqualStrings("com.github.tchx84.Flatseal", a.name);
    try std.testing.expectEqualStrings("2.3.0", a.version);
    try std.testing.expectEqualStrings("Flatseal - Manage Flatpak permissions & more", a.desc);
    const b = alpmdb.parseLine(it.next().?).?;
    try std.testing.expectEqualStrings("org.old.App", b.name);
    try std.testing.expectEqualStrings("Old", b.desc);
    try std.testing.expect(it.next() == null);
}

const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const Source = enum {
    repo,
    aur,
    flatpak,
    deb,
    rpm,
    appimage,
    pkg,

    pub fn label(self: Source) []const u8 {
        return @tagName(self);
    }
};

pub const Entry = struct {
    name: []const u8,
    source: Source,
    version: []const u8 = "",
    path: []const u8 = "",
};

pub const Origins = struct {
    gpa: Allocator,
    file: []const u8,
    entries: std.ArrayList(Entry) = .empty,

    pub fn load(io: Io, gpa: Allocator, state_dir: []const u8) !Origins {
        var o: Origins = .{ .gpa = gpa, .file = try std.fmt.allocPrint(gpa, "{s}/origins.tsv", .{state_dir}) };
        const data = Io.Dir.cwd().readFileAlloc(io, o.file, gpa, .limited(16 << 20)) catch return o;
        try o.parse(data);
        return o;
    }

    pub fn parse(o: *Origins, data: []const u8) !void {
        var it = std.mem.splitScalar(u8, data, '\n');
        while (it.next()) |line| {
            if (line.len == 0 or line[0] == '#') continue;
            var f = std.mem.splitScalar(u8, line, '\t');
            const name = f.next() orelse continue;
            const src = std.meta.stringToEnum(Source, f.next() orelse continue) orelse continue;
            try o.entries.append(o.gpa, .{
                .name = name,
                .source = src,
                .version = f.next() orelse "",
                .path = f.next() orelse "",
            });
        }
    }

    pub fn get(o: *const Origins, name: []const u8) ?Entry {
        for (o.entries.items) |e| if (std.mem.eql(u8, e.name, name)) return e;
        return null;
    }

    pub fn set(o: *Origins, e: Entry) !void {
        for (o.entries.items) |*x| if (std.mem.eql(u8, x.name, e.name)) {
            x.* = e;
            return;
        };
        try o.entries.append(o.gpa, e);
    }

    pub fn remove(o: *Origins, name: []const u8) void {
        var i: usize = 0;
        while (i < o.entries.items.len) {
            if (std.mem.eql(u8, o.entries.items[i].name, name)) {
                _ = o.entries.orderedRemove(i);
            } else i += 1;
        }
    }

    pub fn serialize(o: *const Origins, gpa: Allocator) ![]u8 {
        var out: std.ArrayList(u8) = .empty;
        try out.appendSlice(gpa, "# malta origins: name\tsource\tversion\tpath\n");
        for (o.entries.items) |e| try out.print(gpa, "{s}\t{s}\t{s}\t{s}\n", .{ e.name, e.source.label(), e.version, e.path });
        return out.toOwnedSlice(gpa);
    }

    pub fn save(o: *const Origins, io: Io) !void {
        const data = try o.serialize(o.gpa);
        if (std.fs.path.dirname(o.file)) |d| try Io.Dir.cwd().createDirPath(io, d);
        const tmp = try std.fmt.allocPrint(o.gpa, "{s}.tmp", .{o.file});
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = tmp, .data = data });
        try Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), o.file, io);
    }
};

test "origins set, replace, remove and round-trip" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var o: Origins = .{ .gpa = gpa, .file = "unused" };
    try o.set(.{ .name = "paru", .source = .aur, .version = "2.0.4-1" });
    try o.set(.{ .name = "obsidian", .source = .appimage, .path = "/home/g/.local/share/malta/appimages/obsidian.AppImage" });
    try o.set(.{ .name = "paru", .source = .aur, .version = "2.0.5-1" });
    try std.testing.expectEqual(@as(usize, 2), o.entries.items.len);
    try std.testing.expectEqualStrings("2.0.5-1", o.get("paru").?.version);

    const text = try o.serialize(gpa);
    var back: Origins = .{ .gpa = gpa, .file = "unused" };
    try back.parse(text);
    try std.testing.expectEqual(Source.appimage, back.get("obsidian").?.source);

    back.remove("paru");
    try std.testing.expect(back.get("paru") == null);
    try std.testing.expectEqual(@as(usize, 1), back.entries.items.len);
}

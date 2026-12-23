const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const unpack = @import("unpack.zig");
const pkg = @import("../translate/pkg.zig");
const needs = @import("../translate/needs.zig");

pub const Control = struct {
    package: []const u8 = "",
    version: []const u8 = "",
    architecture: []const u8 = "all",
    description: []const u8 = "",
    homepage: []const u8 = "",
    depends: []const u8 = "",
    installed_kib: u64 = 0,
};

pub fn parseControl(text: []const u8) Control {
    var c: Control = .{};
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |line| {
        if (line.len == 0 or line[0] == ' ' or line[0] == '\t') continue;
        const colon = std.mem.findScalar(u8, line, ':') orelse continue;
        const k = line[0..colon];
        const v = std.mem.trim(u8, line[colon + 1 ..], " \t\r");
        if (std.ascii.eqlIgnoreCase(k, "Package")) c.package = v;
        if (std.ascii.eqlIgnoreCase(k, "Version")) c.version = v;
        if (std.ascii.eqlIgnoreCase(k, "Architecture")) c.architecture = v;
        if (std.ascii.eqlIgnoreCase(k, "Description")) c.description = v;
        if (std.ascii.eqlIgnoreCase(k, "Homepage")) c.homepage = v;
        if (std.ascii.eqlIgnoreCase(k, "Depends")) c.depends = v;
        if (std.ascii.eqlIgnoreCase(k, "Installed-Size")) c.installed_kib = std.fmt.parseInt(u64, v, 10) catch 0;
    }
    return c;
}

pub fn archVersion(gpa: Allocator, v: []const u8) ![]const u8 {
    var epoch: []const u8 = "";
    var rest = v;
    if (std.mem.findScalar(u8, rest, ':')) |i| {
        epoch = rest[0..i];
        rest = rest[i + 1 ..];
    }
    var rev: []const u8 = "";
    if (std.mem.findScalarLast(u8, rest, '-')) |i| {
        rev = rest[i + 1 ..];
        rest = rest[0..i];
    }
    const up = try pkg.verPart(gpa, rest);
    if (up.len == 0) return "0-1";
    var rel: std.ArrayList(u8) = .empty;
    var it = std.mem.tokenizeAny(u8, rev, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.~+_-");
    while (it.next()) |d| {
        if (rel.items.len > 0) try rel.append(gpa, '.');
        try rel.appendSlice(gpa, d);
    }
    if (rel.items.len == 0) try rel.append(gpa, '1');
    if (epoch.len > 0) return std.fmt.allocPrint(gpa, "{s}:{s}-{s}", .{ epoch, up, rel.items });
    return std.fmt.allocPrint(gpa, "{s}-{s}", .{ up, rel.items });
}

pub fn archArch(deb_arch: []const u8) []const u8 {
    const map = .{
        .{ "amd64", "x86_64" }, .{ "i386", "i686" }, .{ "arm64", "aarch64" },
        .{ "armhf", "armv7h" }, .{ "all", "any" },
    };
    inline for (map) |m| if (std.mem.eql(u8, deb_arch, m[0])) return m[1];
    return deb_arch;
}

pub fn clauses(gpa: Allocator, depends: []const u8) ![]const pkg.Clause {
    var out: std.ArrayList(pkg.Clause) = .empty;
    for (try needs.parseDebDepends(gpa, depends)) |c| {
        var alts: std.ArrayList(pkg.Want) = .empty;
        for (c.alts) |a| try alts.append(gpa, .{ .raw = a, .keys = try needs.debKeys(gpa, a) });
        try out.append(gpa, .{ .text = c.text, .alts = alts.items });
    }
    return out.items;
}

const hooks = [_]pkg.Hook{
    .{ .hook = "pre_install", .script = "preinst", .args = "install" },
    .{ .hook = "post_install", .script = "postinst", .args = "configure" },
    .{ .hook = "pre_upgrade", .script = "preinst", .args = "upgrade \"$2\"" },
    .{ .hook = "post_upgrade", .script = "postinst", .args = "configure \"$2\"" },
    .{ .hook = "pre_remove", .script = "prerm", .args = "remove" },
    .{ .hook = "post_remove", .script = "postrm", .args = "remove" },
};

pub fn meta(gpa: Allocator, c: Control, sc: Scripts) !pkg.Meta {
    var scripts: std.ArrayList(pkg.Script) = .empty;
    inline for (.{ "preinst", "postinst", "prerm", "postrm" }) |n| if (@field(sc, n).len > 0) try scripts.append(gpa, .{ .name = n, .body = @field(sc, n) });
    return .{
        .name = try pkg.archName(gpa, c.package),
        .version = try archVersion(gpa, c.version),
        .arch = archArch(c.architecture),
        .desc = c.description,
        .url = c.homepage,
        .size = c.installed_kib * 1024,
        .from = "deb",
        .clauses = try clauses(gpa, c.depends),
        .scripts = scripts.items,
        .hooks = &hooks,
    };
}

const TarSrc = struct {
    it: std.tar.Iterator,
    rd: *Io.Reader,

    pub fn next(self: *TarSrc) !?pkg.Entry {
        const f = try self.it.next() orelse return null;
        return .{ .path = f.name, .kind = switch (f.kind) {
            .directory => .dir,
            .sym_link => .link,
            .file => .file,
        }, .mode = f.mode, .size = f.size, .link = f.link_name };
    }

    pub fn reader(self: *TarSrc) *Io.Reader {
        return self.rd;
    }

    pub fn done(self: *TarSrc) void {
        self.it.unread_file_bytes = 0;
    }
};

pub const Opened = struct {
    control: Control,
    scripts: Scripts,
};

fn members(io: Io, gpa: Allocator, deb_path: []const u8, out_dir: ?[]const u8, layout: pkg.Layout, resolver: anytype) !struct { opened: ?Opened, result: ?pkg.Result } {
    const f = try Io.Dir.cwd().openFile(io, deb_path, .{});
    defer f.close(io);
    var rbuf: [64 * 1024]u8 = undefined;
    var fr = f.reader(io, &rbuf);
    const r = &fr.interface;
    if (!std.mem.eql(u8, r.takeArray(8) catch return error.NotADeb, "!<arch>\n")) return error.NotADeb;
    var opened: ?Opened = null;
    while (true) {
        const hdr = r.takeArray(60) catch break;
        const name = std.mem.trimEnd(u8, hdr[0..16], " /");
        const size = std.fmt.parseInt(u64, std.mem.trim(u8, hdr[48..58], " "), 10) catch return error.NotADeb;
        var member_buf: [64 * 1024]u8 = undefined;
        var member = r.limited(.limited64(size), &member_buf);
        if (std.mem.startsWith(u8, name, "control.tar")) {
            const m = try readControlTar(gpa, try decompressAll(gpa, &member.interface, name));
            opened = .{ .control = parseControl(m.control), .scripts = m.scripts };
            if (out_dir == null) return .{ .opened = opened, .result = null };
        } else if (std.mem.startsWith(u8, name, "data.tar")) {
            const o = opened orelse return error.NotADeb;
            var st: unpack.Stream = undefined;
            const rd = try decompressor(gpa, &member.interface, name, &st);
            defer st.deinit();
            var name_buf: [std.fs.max_path_bytes]u8 = undefined;
            var link_buf: [std.fs.max_path_bytes]u8 = undefined;
            var src: TarSrc = .{ .it = .init(rd, .{ .file_name_buffer = &name_buf, .link_name_buffer = &link_buf }), .rd = rd };
            return .{ .opened = o, .result = try pkg.write(io, gpa, out_dir.?, &src, try meta(gpa, o.control, o.scripts), layout, resolver) };
        }
        _ = member.interface.discardRemaining() catch {};
        if (size % 2 == 1) _ = r.discard(.limited(1)) catch {};
    }
    return error.NotADeb;
}

pub fn convert(io: Io, gpa: Allocator, deb_path: []const u8, out_dir: []const u8, layout: pkg.Layout, resolver: anytype) !pkg.Result {
    return (try members(io, gpa, deb_path, out_dir, layout, resolver)).result orelse error.NotADeb;
}

const NoResolver = struct {
    pub fn resolve(_: NoResolver, _: pkg.Want) !?[]const u8 {
        return null;
    }
    pub fn versionMismatch(_: NoResolver, _: []const u8, _: []const []const u8) !?pkg.VersionMismatch {
        return null;
    }
};

pub fn readControl(io: Io, gpa: Allocator, deb_path: []const u8) !Opened {
    return (try members(io, gpa, deb_path, null, .{}, NoResolver{})).opened orelse error.NotADeb;
}

fn decompressor(gpa: Allocator, in: *Io.Reader, name: []const u8, state: *unpack.Stream) !*Io.Reader {
    for ([_][]const u8{ ".gz", ".xz", ".zst", ".tar" }) |ext| if (std.mem.endsWith(u8, name, ext)) {
        try state.init(gpa, in);
        return state.reader;
    };
    return error.UnsupportedCompression;
}

fn decompressAll(gpa: Allocator, in: *Io.Reader, name: []const u8) ![]u8 {
    var st: unpack.Stream = undefined;
    const rd = try decompressor(gpa, in, name, &st);
    defer st.deinit();
    return rd.allocRemaining(gpa, .limited(64 << 20));
}

pub const Scripts = struct {
    preinst: []const u8 = "",
    postinst: []const u8 = "",
    prerm: []const u8 = "",
    postrm: []const u8 = "",

    pub fn any(self: Scripts) bool {
        return self.preinst.len + self.postinst.len + self.prerm.len + self.postrm.len > 0;
    }
};

const ControlTar = struct { control: []const u8, scripts: Scripts };

fn readControlTar(gpa: Allocator, tar_bytes: []const u8) !ControlTar {
    var in: Io.Reader = .fixed(tar_bytes);
    var name_buf: [std.fs.max_path_bytes]u8 = undefined;
    var link_buf: [std.fs.max_path_bytes]u8 = undefined;
    var it: std.tar.Iterator = .init(&in, .{ .file_name_buffer = &name_buf, .link_name_buffer = &link_buf });
    var out: ControlTar = .{ .control = "", .scripts = .{} };
    while (try it.next()) |file| {
        const base = std.fs.path.basename(file.name);
        const slot: ?*[]const u8 = if (std.mem.eql(u8, base, "control")) &out.control else inline for (.{ "preinst", "postinst", "prerm", "postrm" }) |n| {
            if (std.mem.eql(u8, base, n)) break &@field(out.scripts, n);
        } else null;
        if (slot) |dst| {
            dst.* = try in.readAlloc(gpa, @intCast(file.size));
            it.unread_file_bytes = 0;
        }
    }
    if (out.control.len == 0) return error.NotADeb;
    return out;
}

test "control, names and versions" {
    const c = parseControl("Package: Foo_Bar\nVersion: 1:2.3~rc1-0ubuntu2\nArchitecture: amd64\nDepends: libc6 (>= 2.34), libgtk-3-0 | libgtk-4-1, debconf\nInstalled-Size: 10\nDescription: A thing\n more text\n");
    try std.testing.expectEqualStrings("Foo_Bar", c.package);
    try std.testing.expectEqualStrings("A thing", c.description);
    try std.testing.expectEqual(@as(u64, 10), c.installed_kib);
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("foo_bar", try pkg.archName(a, c.package));
    try std.testing.expectEqualStrings("1:2.3_rc1-0.2", try archVersion(a, c.version));
    try std.testing.expectEqualStrings("4.2-1", try archVersion(a, "4.2"));
    try std.testing.expectEqualStrings("x86_64", archArch("amd64"));
}

test "debian depends become clauses" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const c = try clauses(a, "libc6 (>= 2.34), libgtk-3-0 | libgtk-4-1, debconf, libxkbfile1, xdg-utils");
    try std.testing.expectEqual(@as(usize, 4), c.len);
    try std.testing.expectEqualStrings("libgtk-4-1", c[1].alts[1].raw);
    try std.testing.expectEqualStrings("pkg:xdg-utils", c[3].alts[0].keys[0]);
}

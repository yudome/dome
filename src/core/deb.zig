const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;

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

pub fn archName(gpa: Allocator, deb_name: []const u8) ![]const u8 {
    const out = try gpa.alloc(u8, deb_name.len);
    for (deb_name, out) |ch, *o| {
        const c = std.ascii.toLower(ch);
        o.* = if (std.ascii.isAlphanumeric(c) or c == '@' or c == '.' or c == '_' or c == '+' or c == '-') c else '-';
    }
    return out;
}

pub fn archVersion(gpa: Allocator, v: []const u8) ![]const u8 {
    var epoch: []const u8 = "";
    var rest = v;
    if (std.mem.findScalar(u8, rest, ':')) |i| {
        epoch = rest[0..i];
        rest = rest[i + 1 ..];
    }
    if (std.mem.findScalarLast(u8, rest, '-')) |i| rest = rest[0..i];
    const up = try gpa.alloc(u8, rest.len);
    for (rest, up) |ch, *o| o.* = if (std.ascii.isAlphanumeric(ch) or ch == '.' or ch == '_' or ch == '+') ch else if (ch == '~') '_' else '.';
    if (up.len == 0) return "0-1";
    if (epoch.len > 0) return std.fmt.allocPrint(gpa, "{s}:{s}-1", .{ epoch, up });
    return std.fmt.allocPrint(gpa, "{s}-1", .{up});
}

pub fn archArch(deb_arch: []const u8) []const u8 {
    const map = .{
        .{ "amd64", "x86_64" }, .{ "i386", "i686" }, .{ "arm64", "aarch64" },
        .{ "armhf", "armv7h" }, .{ "all", "any" },
    };
    inline for (map) |m| if (std.mem.eql(u8, deb_arch, m[0])) return m[1];
    return deb_arch;
}

const renames = std.StaticStringMap([]const u8).initComptime(.{
    .{ "libc6", "glibc" },                             .{ "libgcc-s1", "gcc-libs" },                                 .{ "libgcc1", "gcc-libs" },
    .{ "libstdc++6", "gcc-libs" },                     .{ "libgtk-3-0", "gtk3" },                                    .{ "libgtk-3-0t64", "gtk3" },
    .{ "libgtk-4-1", "gtk4" },                         .{ "libgtk2.0-0", "gtk2" },                                   .{ "libasound2", "alsa-lib" },
    .{ "libasound2t64", "alsa-lib" },                  .{ "libgbm1", "mesa" },                                       .{ "libgl1", "libglvnd" },
    .{ "libegl1", "libglvnd" },                        .{ "libgles2", "libglvnd" },                                  .{ "libglib2.0-0", "glib2" },
    .{ "libglib2.0-0t64", "glib2" },                   .{ "libatk-bridge2.0-0", "at-spi2-core" },                    .{ "libatk1.0-0", "at-spi2-core" },
    .{ "libatspi2.0-0", "at-spi2-core" },              .{ "libcups2", "libcups" },                                   .{ "libcurl4", "curl" },
    .{ "libcurl3-gnutls", "curl" },                    .{ "libssl3", "openssl" },                                    .{ "libssl3t64", "openssl" },
    .{ "zlib1g", "zlib" },                             .{ "libdbus-1-3", "dbus" },                                   .{ "libuuid1", "util-linux-libs" },
    .{ "libudev1", "systemd-libs" },                   .{ "libsystemd0", "systemd-libs" },                           .{ "libsqlite3-0", "sqlite" },
    .{ "libvulkan1", "vulkan-icd-loader" },            .{ "libpulse0", "libpulse" },                                 .{ "libfontconfig1", "fontconfig" },
    .{ "libfreetype6", "freetype2" },                  .{ "libpng16-16", "libpng" },                                 .{ "libgdk-pixbuf-2.0-0", "gdk-pixbuf2" },
    .{ "libgdk-pixbuf2.0-0", "gdk-pixbuf2" },          .{ "libpango-1.0-0", "pango" },                               .{ "libcairo2", "cairo" },
    .{ "libwayland-client0", "wayland" },              .{ "libexpat1", "expat" },                                    .{ "libnspr4", "nspr" },
    .{ "libnss3", "nss" },                             .{ "libxkbcommon0", "libxkbcommon" },                         .{ "libjpeg-turbo8", "libjpeg-turbo" },
    .{ "libjpeg62-turbo", "libjpeg-turbo" },           .{ "libgnutls30", "gnutls" },                                 .{ "libkrb5-3", "krb5" },
    .{ "libsecret-1-0", "libsecret" },                 .{ "python3", "python" },                                     .{ "default-jre", "jre-openjdk" },
    .{ "libappindicator3-1", "libappindicator-gtk3" }, .{ "libayatana-appindicator3-1", "libayatana-appindicator" },
});

const ignored = std.StaticStringMap(void).initComptime(.{
    .{"debconf"}, .{"dpkg"},    .{"lsb-base"}, .{"init-system-helpers"}, .{"sensible-utils"},
    .{"apt"},     .{"adduser"}, .{"ucf"},      .{"insserv"},             .{"libc-bin"},
});

pub fn mapDep(gpa: Allocator, deb: []const u8, known: anytype) !?[]const u8 {
    if (renames.get(deb)) |a| return a;
    if (known.has(deb)) return deb;
    var base = deb;
    if (std.mem.endsWith(u8, base, "t64")) base = base[0 .. base.len - 3];
    while (base.len > 0 and (std.ascii.isDigit(base[base.len - 1]) or base[base.len - 1] == '.' or base[base.len - 1] == '-')) base = base[0 .. base.len - 1];
    if (base.len > 0 and !std.mem.eql(u8, base, deb)) {
        if (known.has(base)) return try gpa.dupe(u8, base);
    }
    if (std.mem.startsWith(u8, base, "lib") and base.len > 3 and known.has(base[3..])) return try gpa.dupe(u8, base[3..]);
    return null;
}

pub const Deps = struct { mapped: []const []const u8, unmatched: []const []const u8 };

pub fn mapDepends(gpa: Allocator, depends: []const u8, known: anytype) !Deps {
    var mapped: std.ArrayList([]const u8) = .empty;
    var unmatched: std.ArrayList([]const u8) = .empty;
    var clauses = std.mem.splitScalar(u8, depends, ',');
    while (clauses.next()) |clause| {
        var found: ?[]const u8 = null;
        var first: []const u8 = "";
        var skip = false;
        var alts = std.mem.splitScalar(u8, clause, '|');
        while (alts.next()) |alt_raw| {
            var alt = std.mem.trim(u8, alt_raw, " \t\r\n");
            if (std.mem.findAny(u8, alt, " (")) |i| alt = alt[0..i];
            if (std.mem.findScalar(u8, alt, ':')) |i| alt = alt[0..i];
            if (alt.len == 0) continue;
            if (first.len == 0) first = alt;
            if (ignored.has(alt)) {
                skip = true;
                break;
            }
            if (try mapDep(gpa, alt, known)) |a| {
                found = a;
                break;
            }
        }
        if (skip or first.len == 0) continue;
        if (found) |a| {
            var dup = false;
            for (mapped.items) |m| dup = dup or std.mem.eql(u8, m, a);
            if (!dup) try mapped.append(gpa, a);
        } else try unmatched.append(gpa, first);
    }
    return .{ .mapped = mapped.items, .unmatched = unmatched.items };
}

pub fn archPath(gpa: Allocator, raw: []const u8) !?[]const u8 {
    var p = raw;
    while (std.mem.startsWith(u8, p, "./")) p = p[2..];
    p = std.mem.trim(u8, p, "/");
    if (p.len == 0 or std.mem.eql(u8, p, ".")) return null;
    const moves = .{
        .{ "usr/sbin", "usr/bin" }, .{ "usr/lib64", "usr/lib" }, .{ "sbin", "usr/bin" },
        .{ "bin", "usr/bin" },      .{ "lib64", "usr/lib" },     .{ "lib", "usr/lib" },
    };
    inline for (moves) |m| {
        if (std.mem.eql(u8, p, m[0])) return null;
        if (std.mem.startsWith(u8, p, m[0] ++ "/")) return try std.fmt.allocPrint(gpa, "{s}{s}", .{ m[1], p[m[0].len..] });
    }
    return p;
}

pub const Result = struct {
    path: []const u8,
    name: []const u8,
    version: []const u8,
    unmatched: []const []const u8,
    had_scripts: bool,
};

pub fn convert(io: Io, gpa: Allocator, deb_path: []const u8, out_dir: []const u8, known: anytype) !Result {
    const f = try Io.Dir.cwd().openFile(io, deb_path, .{});
    defer f.close(io);
    var rbuf: [64 * 1024]u8 = undefined;
    var fr = f.reader(io, &rbuf);
    const r = &fr.interface;

    if (!std.mem.eql(u8, r.takeArray(8) catch return error.NotADeb, "!<arch>\n")) return error.NotADeb;

    var control: ?Control = null;
    var scripts: Scripts = .{};
    var out_path: []const u8 = "";
    var result: Result = undefined;
    while (true) {
        const hdr = r.takeArray(60) catch break;
        const name = std.mem.trimEnd(u8, hdr[0..16], " /");
        const size = std.fmt.parseInt(u64, std.mem.trim(u8, hdr[48..58], " "), 10) catch return error.NotADeb;
        var member_buf: [64 * 1024]u8 = undefined;
        var member = r.limited(.limited64(size), &member_buf);

        if (std.mem.startsWith(u8, name, "control.tar")) {
            const tar_bytes = try decompressAll(gpa, &member.interface, name);
            const meta = try readControlTar(gpa, tar_bytes);
            control = parseControl(meta.control);
            scripts = meta.scripts;
        } else if (std.mem.startsWith(u8, name, "data.tar")) {
            const c = control orelse return error.NotADeb;
            const pkgname = try archName(gpa, c.package);
            const pkgver = try archVersion(gpa, c.version);
            const arch = archArch(c.architecture);
            const deps = try mapDepends(gpa, c.depends, known);
            out_path = try std.fmt.allocPrint(gpa, "{s}/{s}-{s}-{s}.pkg.tar", .{ out_dir, pkgname, std.mem.replaceOwned(u8, gpa, pkgver, ":", "_") catch pkgver, arch });
            try writePackage(io, gpa, out_path, &member.interface, name, .{
                .name = pkgname,
                .version = pkgver,
                .arch = arch,
                .desc = c.description,
                .url = c.homepage,
                .size = c.installed_kib * 1024,
                .depends = deps.mapped,
            }, try installScript(gpa, scripts), known);
            result = .{ .path = out_path, .name = pkgname, .version = pkgver, .unmatched = deps.unmatched, .had_scripts = scripts.any() };
        }
        _ = member.interface.discardRemaining() catch {};
        if (size % 2 == 1) _ = r.discard(.limited(1)) catch {};
    }
    if (out_path.len == 0) return error.NotADeb;
    return result;
}

fn decompressor(gpa: Allocator, in: *Io.Reader, name: []const u8, state: *Decomp) !*Io.Reader {
    if (std.mem.endsWith(u8, name, ".gz")) {
        state.* = .{ .gz = .init(in, .gzip, &state_window) };
        return &state.gz.reader;
    }
    if (std.mem.endsWith(u8, name, ".xz")) {
        state.* = .{ .xz = try .init(in, gpa, try gpa.alloc(u8, 1 << 16)) };
        return &state.xz.reader;
    }
    if (std.mem.endsWith(u8, name, ".zst")) {
        const buf = try gpa.alloc(u8, std.compress.zstd.default_window_len + std.compress.zstd.block_size_max);
        state.* = .{ .zst = .init(in, buf, .{}) };
        return &state.zst.reader;
    }
    if (std.mem.endsWith(u8, name, ".tar")) return in;
    return error.UnsupportedCompression;
}

var state_window: [std.compress.flate.max_window_len]u8 = undefined;

const Decomp = union(enum) {
    none,
    gz: std.compress.flate.Decompress,
    xz: std.compress.xz.Decompress,
    zst: std.compress.zstd.Decompress,
};

fn decompressAll(gpa: Allocator, in: *Io.Reader, name: []const u8) ![]u8 {
    var st: Decomp = .none;
    const rd = try decompressor(gpa, in, name, &st);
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

const Info = struct {
    name: []const u8,
    version: []const u8,
    arch: []const u8,
    desc: []const u8,
    url: []const u8,
    size: u64,
    depends: []const []const u8,
};

pub fn pkgInfo(gpa: Allocator, info: Info, now: i64) ![]const u8 {
    var b: std.ArrayList(u8) = .empty;
    try b.print(gpa, "# Generated by malta from a .deb\npkgname = {s}\npkgbase = {s}\npkgver = {s}\npkgdesc = {s}\n", .{ info.name, info.name, info.version, info.desc });
    if (info.url.len > 0) try b.print(gpa, "url = {s}\n", .{info.url});
    try b.print(gpa, "builddate = {d}\npackager = malta (converted from .deb)\nsize = {d}\narch = {s}\nlicense = custom\n", .{ now, info.size, info.arch });
    for (info.depends) |d| try b.print(gpa, "depend = {s}\n", .{d});
    return b.items;
}

pub fn installScript(gpa: Allocator, sc: Scripts) ![]const u8 {
    if (!sc.any()) return "";
    const marker = "MALTA_DEB_SCRIPT_END";
    var b: std.ArrayList(u8) = .empty;
    try b.appendSlice(gpa, "# Generated by malta from the .deb's maintainer scripts.\n");
    inline for (.{ "preinst", "postinst", "prerm", "postrm" }) |n| {
        const body = @field(sc, n);
        if (body.len > 0 and std.mem.find(u8, body, marker) == null) {
            try b.print(gpa, "_deb_{s}() {{\n  local f\n  f=$(mktemp) || return 0\n  cat > \"$f\" <<'{s}'\n{s}{s}{s}\n", .{ n, marker, body, if (std.mem.endsWith(u8, body, "\n")) "" else "\n", marker });
            try b.print(gpa, "  chmod 755 \"$f\"\n  \"$f\" \"$@\" || echo \"malta: the .deb's {s} script failed (ignored)\"\n  rm -f \"$f\"\n}}\n", .{n});
        }
    }
    const hooks = [_][3][]const u8{
        .{ "pre_install", "preinst", "install" },
        .{ "post_install", "postinst", "configure" },
        .{ "pre_upgrade", "preinst", "upgrade \"$2\"" },
        .{ "post_upgrade", "postinst", "configure \"$2\"" },
        .{ "pre_remove", "prerm", "remove" },
        .{ "post_remove", "postrm", "remove" },
    };
    for (hooks) |h| {
        if (std.mem.find(u8, b.items, try std.fmt.allocPrint(gpa, "_deb_{s}()", .{h[1]})) == null) continue;
        try b.print(gpa, "{s}() {{ _deb_{s} {s}; }}\n", .{ h[0], h[1], h[2] });
    }
    return b.items;
}

fn writePackage(io: Io, gpa: Allocator, out_path: []const u8, data: *Io.Reader, member_name: []const u8, info_in: Info, install: []const u8, known: anytype) !void {
    const now = Io.Clock.real.now(io).toSeconds();
    var st: Decomp = .none;
    const rd = try decompressor(gpa, data, member_name, &st);

    const out = try Io.Dir.cwd().createFile(io, out_path, .{ .read = true });
    defer out.close(io);
    var wbuf: [64 * 1024]u8 = undefined;
    var fw = out.writer(io, &wbuf);
    var tw: std.tar.Writer = .{ .underlying_writer = &fw.interface };
    const mtime: u64 = @intCast(now);

    var name_buf: [std.fs.max_path_bytes]u8 = undefined;
    var link_buf: [std.fs.max_path_bytes]u8 = undefined;
    var it: std.tar.Iterator = .init(rd, .{ .file_name_buffer = &name_buf, .link_name_buffer = &link_buf });
    var shipped: std.StringHashMapUnmanaged(void) = .empty;
    var elfs: std.ArrayList(u64) = .empty;
    while (try it.next()) |file| {
        const p = try archPath(gpa, file.name) orelse continue;
        try shipped.put(gpa, try gpa.dupe(u8, std.fs.path.basename(p)), {});
        const opts: std.tar.Writer.Options = .{ .mode = file.mode, .mtime = mtime };
        switch (file.kind) {
            .directory => try tw.writeDir(if (std.mem.endsWith(u8, p, "/")) p else try std.fmt.allocPrint(gpa, "{s}/", .{p}), opts),
            .sym_link => try tw.writeLink(p, file.link_name, opts),
            .file => {
                const elf = file.size > 64 and std.mem.eql(u8, rd.peek(4) catch "", "\x7fELF");
                try tw.writeFileStream(p, file.size, rd, opts);
                it.unread_file_bytes = 0;
                if (elf) try elfs.append(gpa, fw.logicalPos() - file.size - (512 - file.size % 512) % 512);
            },
        }
    }
    try fw.interface.flush();
    var info = info_in;
    var depends: std.ArrayList([]const u8) = .fromOwnedSlice(try gpa.dupe([]const u8, info.depends));
    for (elfs.items) |base| for (try needed(io, gpa, out, base)) |soname| {
        const key = soname[0 .. (std.mem.find(u8, soname, ".so") orelse continue) + 3];
        if (shipped.contains(soname) or !known.has(key)) continue;
        for (depends.items) |d| {
            if (std.mem.eql(u8, d, key)) break;
        } else try depends.append(gpa, key);
    };
    info.depends = depends.items;
    try tw.writeFileBytes(".PKGINFO", try pkgInfo(gpa, info, now), .{ .mode = 0o644, .mtime = mtime });
    if (install.len > 0) try tw.writeFileBytes(".INSTALL", install, .{ .mode = 0o644, .mtime = mtime });
    try tw.finishPedantically();
    try fw.interface.flush();
}

fn needed(io: Io, gpa: Allocator, f: Io.File, base: u64) ![]const []const u8 {
    var eh: [64]u8 = undefined;
    if (try f.readPositionalAll(io, &eh, base) != eh.len or eh[std.elf.EI.CLASS] != std.elf.ELFCLASS64 or eh[std.elf.EI.DATA] != std.elf.ELFDATA2LSB) return &.{};
    const shdrs = try gpa.alloc(std.elf.Elf64_Shdr, std.mem.readInt(u16, eh[0x3c..0x3e], .little));
    _ = try f.readPositionalAll(io, std.mem.sliceAsBytes(shdrs), base + std.mem.readInt(u64, eh[0x28..0x30], .little));
    var out: std.ArrayList([]const u8) = .empty;
    for (shdrs) |sh| {
        if (sh.sh_type != std.elf.SHT_DYNAMIC or sh.sh_link >= shdrs.len or sh.sh_size > 1 << 20 or shdrs[sh.sh_link].sh_size > 1 << 24) continue;
        const dyn = try gpa.alloc(std.elf.Elf64_Dyn, sh.sh_size / @sizeOf(std.elf.Elf64_Dyn));
        _ = try f.readPositionalAll(io, std.mem.sliceAsBytes(dyn), base + sh.sh_offset);
        const strs = try gpa.alloc(u8, shdrs[sh.sh_link].sh_size);
        _ = try f.readPositionalAll(io, strs, base + shdrs[sh.sh_link].sh_offset);
        for (dyn) |d| if (d.d_tag == std.elf.DT_NEEDED and d.d_val < strs.len) try out.append(gpa, std.mem.sliceTo(strs[d.d_val..], 0));
    }
    return out.items;
}

const Known = struct {
    names: []const []const u8,
    pub fn has(self: Known, n: []const u8) bool {
        for (self.names) |x| if (std.mem.eql(u8, x, n)) return true;
        return false;
    }
};

test "control, names and versions" {
    const c = parseControl("Package: Foo_Bar\nVersion: 1:2.3~rc1-0ubuntu2\nArchitecture: amd64\nDepends: libc6 (>= 2.34), libgtk-3-0 | libgtk-4-1, debconf\nInstalled-Size: 10\nDescription: A thing\n more text\n");
    try std.testing.expectEqualStrings("Foo_Bar", c.package);
    try std.testing.expectEqualStrings("A thing", c.description);
    try std.testing.expectEqual(@as(u64, 10), c.installed_kib);
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("foo_bar", try archName(a, c.package));
    try std.testing.expectEqualStrings("1:2.3_rc1-1", try archVersion(a, c.version));
    try std.testing.expectEqualStrings("4.2-1", try archVersion(a, "4.2"));
    try std.testing.expectEqualStrings("x86_64", archArch("amd64"));
}

test "dependency mapping" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const known: Known = .{ .names = &.{ "libxkbfile", "nss", "libsecret", "xdg-utils" } };
    const d = try mapDepends(a, "libc6 (>= 2.34), libgtk-3-0 | libgtk-4-1, debconf, libxkbfile1, libnss3 (>= 3.26), libsecret-1-0, xdg-utils, libweird9", known);
    try std.testing.expectEqual(@as(usize, 6), d.mapped.len);
    try std.testing.expectEqualStrings("glibc", d.mapped[0]);
    try std.testing.expectEqualStrings("gtk3", d.mapped[1]);
    try std.testing.expectEqualStrings("libxkbfile", d.mapped[2]);
    try std.testing.expectEqualStrings("nss", d.mapped[3]);
    try std.testing.expectEqual(@as(usize, 1), d.unmatched.len);
    try std.testing.expectEqualStrings("libweird9", d.unmatched[0]);
}

test "paths follow the Arch layout" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("usr/bin/foo", (try archPath(a, "./usr/sbin/foo")).?);
    try std.testing.expectEqualStrings("usr/lib/libx.so", (try archPath(a, "./lib/libx.so")).?);
    try std.testing.expectEqualStrings("usr/lib/x/y", (try archPath(a, "./usr/lib64/x/y")).?);
    try std.testing.expectEqualStrings("opt/app/bin/run", (try archPath(a, "./opt/app/bin/run")).?);
    try std.testing.expect(try archPath(a, "./") == null);
    try std.testing.expect(try archPath(a, "./lib/") == null);
    try std.testing.expect(try archPath(a, "./bin") == null);
}

test "maintainer scripts become pacman hooks" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("", try installScript(a, .{}));
    const s = try installScript(a, .{ .postinst = "#!/bin/sh\nln -sf /opt/x/x /usr/bin/x", .postrm = "#!/bin/sh\nrm -f /usr/bin/x\n" });
    try std.testing.expect(std.mem.find(u8, s, "post_install() { _deb_postinst configure; }") != null);
    try std.testing.expect(std.mem.find(u8, s, "post_upgrade() { _deb_postinst configure \"$2\"; }") != null);
    try std.testing.expect(std.mem.find(u8, s, "post_remove() { _deb_postrm remove; }") != null);
    try std.testing.expect(std.mem.find(u8, s, "pre_install") == null);
    try std.testing.expect(std.mem.find(u8, s, "ln -sf /opt/x/x /usr/bin/x\nMALTA_DEB_SCRIPT_END") != null);
}

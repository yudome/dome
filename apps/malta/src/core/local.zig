const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const origins_mod = @import("origins.zig");
const Origins = origins_mod.Origins;
const ui = @import("../ui/mod.zig");
const deb = @import("deb.zig");
const rpm = @import("rpm.zig");

pub const Kind = enum { deb, rpm, appimage, pkg };

pub fn detect(file_name: []const u8, head: []const u8) ?Kind {
    if (std.mem.find(u8, file_name, ".pkg.tar") != null) return .pkg;
    if (std.ascii.endsWithIgnoreCase(file_name, ".deb")) return .deb;
    if (std.ascii.endsWithIgnoreCase(file_name, ".rpm")) return .rpm;
    if (std.ascii.endsWithIgnoreCase(file_name, ".appimage")) return .appimage;
    if (std.mem.startsWith(u8, head, rpm.lead_magic)) return .rpm;
    if (head.len >= 11 and std.mem.eql(u8, head[0..4], "\x7fELF") and head[8] == 'A' and head[9] == 'I') return .appimage;
    if (head.len >= 8 and std.mem.eql(u8, head[0..8], "!<arch>\n")) return .deb;
    return null;
}

pub fn appName(buf: []u8, file_name: []const u8) []const u8 {
    var stem = std.fs.path.basename(file_name);
    if (std.ascii.endsWithIgnoreCase(stem, ".appimage")) stem = stem[0 .. stem.len - ".appimage".len];
    var n: usize = 0;
    var it = std.mem.tokenizeAny(u8, stem, "-_. ");
    while (it.next()) |tok| {
        if (std.ascii.isDigit(tok[0])) break;
        if (tok.len >= 2 and (tok[0] == 'v' or tok[0] == 'V') and std.ascii.isDigit(tok[1])) break;
        const lower_arch = [_][]const u8{ "x86", "x86_64", "amd64", "aarch64", "arm64", "linux", "appimage" };
        var is_arch = false;
        for (lower_arch) |a| if (std.ascii.eqlIgnoreCase(tok, a)) {
            is_arch = true;
        };
        if (is_arch) break;
        if (n > 0 and n < buf.len) {
            buf[n] = '-';
            n += 1;
        }
        for (tok) |c| {
            if (n >= buf.len) break;
            buf[n] = std.ascii.toLower(c);
            n += 1;
        }
    }
    if (n == 0) return "app";
    return buf[0..n];
}

fn readHead(ctx: *const Ctx, path: []const u8, buf: []u8) []const u8 {
    const f = Io.Dir.cwd().openFile(ctx.io, path, .{}) catch return buf[0..0];
    defer f.close(ctx.io);
    const n = f.readPositionalAll(ctx.io, buf, 0) catch return buf[0..0];
    return buf[0..n];
}

pub fn install(ctx: *const Ctx, origins: *Origins, file: []const u8, name_override: ?[]const u8, known: anytype) !void {
    const abs = try Io.Dir.cwd().realPathFileAlloc(ctx.io, file, ctx.arena);
    var head_buf: [16]u8 = undefined;
    const head = readHead(ctx, abs, &head_buf);
    const kind = detect(abs, head) orelse {
        ui.err("{s}: not a .deb, .rpm, AppImage or pacman package", .{file});
        return error.UnknownFileType;
    };
    switch (kind) {
        .pkg => try installPkgFile(ctx, origins, abs, .pkg, abs),
        .deb => try installDeb(ctx, origins, abs, known),
        .rpm => try installRpm(ctx, origins, abs, known),
        .appimage => try installAppImage(ctx, origins, abs, name_override),
    }
}

const PkgMeta = struct { name: []const u8, version: []const u8 };

fn queryPkgFile(ctx: *const Ctx, file: []const u8) !PkgMeta {
    const r = try ctx.capture(&.{ ctx.pacman, "-Qp", file }, null);
    if (r.code != 0) return error.BadPackage;
    var it = std.mem.tokenizeAny(u8, r.stdout, " \n");
    const name = it.next() orelse return error.BadPackage;
    return .{ .name = name, .version = it.next() orelse "" };
}

fn installPkgFile(ctx: *const Ctx, origins: *Origins, file: []const u8, source: origins_mod.Source, original: []const u8) !void {
    const meta: PkgMeta = if (ctx.dry_run) .{ .name = std.fs.path.basename(file), .version = "" } else try queryPkgFile(ctx, file);
    try ctx.runRoot(&.{ ctx.pacman, "-U", "--noconfirm", file });
    if (ctx.dry_run) return;
    try origins.set(.{ .name = meta.name, .source = source, .version = meta.version, .path = original });
    ui.success("installed {s} {s} ({s})", .{ meta.name, meta.version, source.label() });
}

fn installDeb(ctx: *const Ctx, origins: *Origins, file: []const u8, known: anytype) !void {
    const work = try ctx.path("{s}/deb/{s}", .{ ctx.cache_dir, std.fs.path.stem(file) });
    Io.Dir.cwd().deleteTree(ctx.io, work) catch {};
    try Io.Dir.cwd().createDirPath(ctx.io, work);

    ui.info("converting {s} to a pacman package", .{std.fs.path.basename(file)});
    const r = deb.convert(ctx.io, ctx.arena, file, work, known.layout(), known) catch |e| {
        ui.err("could not convert {s} ({s})", .{ file, @errorName(e) });
        return error.BadPackage;
    };
    report(ctx, r, "deb");
    try installPkgFile(ctx, origins, r.path, .deb, file);
}

fn installRpm(ctx: *const Ctx, origins: *Origins, file: []const u8, known: anytype) !void {
    const work = try ctx.path("{s}/rpm/{s}", .{ ctx.cache_dir, std.fs.path.stem(file) });
    Io.Dir.cwd().deleteTree(ctx.io, work) catch {};
    try Io.Dir.cwd().createDirPath(ctx.io, work);

    ui.info("converting {s} to a pacman package", .{std.fs.path.basename(file)});
    const r = rpm.convert(ctx.io, ctx.arena, file, work, known.layout(), known) catch |e| {
        ui.err("could not convert {s} ({s})", .{ file, @errorName(e) });
        return error.BadPackage;
    };
    report(ctx, r, "rpm");
    try installPkgFile(ctx, origins, r.path, .rpm, file);
}

pub fn report(ctx: *const Ctx, r: anytype, from: []const u8) void {
    if (r.depends.len > 0) ui.dim("{s} needs from Arch: {s}", .{ r.name, std.mem.join(ctx.arena, ", ", r.depends) catch "" });
    if (r.unmatched.len > 0)
        ui.warn("no Arch match for: {s} (left out, the app may need them)", .{std.mem.join(ctx.arena, ", ", r.unmatched) catch ""});
    if (r.skipped_scripts.len > 0) ui.warn("skipped {s} scripts that need an interpreter Arch can't run: {s}", .{ from, std.mem.join(ctx.arena, ", ", r.skipped_scripts) catch "" });
    if (r.had_scripts) ui.notice("the .{s}'s install scripts will run as pacman install scripts", .{from});
}

pub const DesktopInfo = struct {
    name: ?[]const u8 = null,
    comment: ?[]const u8 = null,
    icon: ?[]const u8 = null,
    categories: ?[]const u8 = null,
    exec: ?[]const u8 = null,
    terminal: bool = false,
    no_display: bool = false,
    hidden: bool = false,
};

pub fn parseDesktop(text: []const u8) DesktopInfo {
    var d: DesktopInfo = .{};
    var in_entry = false;
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \r");
        if (line.len > 0 and line[0] == '[') {
            in_entry = std.mem.eql(u8, line, "[Desktop Entry]");
            continue;
        }
        if (!in_entry) continue;
        const eq = std.mem.findScalar(u8, line, '=') orelse continue;
        const k = line[0..eq];
        const v = line[eq + 1 ..];
        if (std.mem.eql(u8, k, "Name")) d.name = v;
        if (std.mem.eql(u8, k, "Comment")) d.comment = v;
        if (std.mem.eql(u8, k, "Icon")) d.icon = v;
        if (std.mem.eql(u8, k, "Categories")) d.categories = v;
        if (std.mem.eql(u8, k, "Exec")) d.exec = v;
        if (std.mem.eql(u8, k, "Terminal")) d.terminal = std.mem.eql(u8, v, "true");
        if (std.mem.eql(u8, k, "NoDisplay")) d.no_display = std.mem.eql(u8, v, "true");
        if (std.mem.eql(u8, k, "Hidden")) d.hidden = std.mem.eql(u8, v, "true");
    }
    return d;
}

const AppMeta = struct { desk: DesktopInfo = .{}, icon_file: ?[]const u8 = null };

fn extractMeta(ctx: *const Ctx, appimage: []const u8, work: []const u8) !AppMeta {
    var res: AppMeta = .{};
    const r = ctx.capture(&.{ appimage, "--appimage-extract", "*.desktop" }, work) catch return res;
    if (r.code != 0) return res;
    const root = try ctx.path("{s}/squashfs-root", .{work});
    var dir = Io.Dir.cwd().openDir(ctx.io, root, .{ .iterate = true }) catch return res;
    defer dir.close(ctx.io);
    var it = dir.iterate();
    while (try it.next(ctx.io)) |e| {
        if (!std.mem.endsWith(u8, e.name, ".desktop")) continue;
        const text = dir.readFileAlloc(ctx.io, e.name, ctx.arena, .limited(1 << 16)) catch continue;
        res.desk = parseDesktop(text);
        break;
    }
    if (res.desk.icon) |icon| {
        for ([_][]const u8{ "png", "svg" }) |ext| {
            const pattern = try ctx.path("{s}.{s}", .{ icon, ext });
            _ = ctx.capture(&.{ appimage, "--appimage-extract", pattern }, work) catch continue;
            const f = try ctx.path("{s}/{s}", .{ root, pattern });
            Io.Dir.cwd().access(ctx.io, f, .{}) catch continue;
            res.icon_file = f;
            break;
        }
    }
    return res;
}

fn installAppImage(ctx: *const Ctx, origins: *Origins, src: []const u8, name_override: ?[]const u8) !void {
    var name_buf: [128]u8 = undefined;
    const name = name_override orelse appName(&name_buf, src);
    const dir = try ctx.path("{s}/appimages", .{ctx.data_dir});
    const dest = try ctx.path("{s}/{s}.AppImage", .{ dir, name });
    const link = try ctx.path("{s}/{s}", .{ ctx.bin_dir, name });
    const desktop = try ctx.path("{s}/malta-{s}.desktop", .{ ctx.apps_dir, name });
    const icon_dest = try ctx.path("{s}/icons", .{ctx.data_dir});

    if (ctx.dry_run) {
        ui.dim("would copy {s} -> {s}", .{ src, dest });
        ui.dim("would link {s} and write {s}", .{ link, desktop });
        return;
    }
    for ([_][]const u8{ dir, ctx.bin_dir, ctx.apps_dir, icon_dest }) |d| try Io.Dir.cwd().createDirPath(ctx.io, d);
    try Io.Dir.copyFile(Io.Dir.cwd(), src, Io.Dir.cwd(), dest, ctx.io, .{ .permissions = .fromMode(0o755) });

    Io.Dir.cwd().deleteFile(ctx.io, link) catch {};
    try Io.Dir.cwd().symLink(ctx.io, dest, link, .{});

    const work = try ctx.path("{s}/appimage-meta-{s}", .{ ctx.cache_dir, name });
    Io.Dir.cwd().deleteTree(ctx.io, work) catch {};
    try Io.Dir.cwd().createDirPath(ctx.io, work);
    defer Io.Dir.cwd().deleteTree(ctx.io, work) catch {};
    const meta = try extractMeta(ctx, dest, work);

    var icon: []const u8 = "application-x-executable";
    if (meta.icon_file) |f| {
        const ext = std.fs.path.extension(f);
        const target = try ctx.path("{s}/{s}{s}", .{ icon_dest, name, ext });
        if (Io.Dir.copyFile(Io.Dir.cwd(), f, Io.Dir.cwd(), target, ctx.io, .{})) |_| {
            icon = target;
        } else |_| {}
    }
    const entry = try std.fmt.allocPrint(ctx.arena,
        \\[Desktop Entry]
        \\Type=Application
        \\Name={s}
        \\Comment={s}
        \\Exec="{s}" %U
        \\Icon={s}
        \\Categories={s}
        \\Terminal=false
        \\X-Malta-Source=appimage
        \\
    , .{
        meta.desk.name orelse name,
        meta.desk.comment orelse "Installed by malta",
        dest,
        icon,
        meta.desk.categories orelse "Utility;",
    });
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = desktop, .data = entry });
    try origins.set(.{ .name = name, .source = .appimage, .path = dest });
    ui.success("installed {s} (AppImage). Run it with: {s}", .{ name, name });
    if (!onPath(ctx, ctx.bin_dir)) ui.notice("{s} is not on your PATH yet; add it to run '{s}' from a terminal", .{ ctx.bin_dir, name });
}

fn onPath(ctx: *const Ctx, dir: []const u8) bool {
    const p = ctx.env.get("PATH") orelse return false;
    var it = std.mem.tokenizeScalar(u8, p, ':');
    while (it.next()) |d| if (std.mem.eql(u8, std.mem.trimEnd(u8, d, "/"), std.mem.trimEnd(u8, dir, "/"))) return true;
    return false;
}

pub fn removeAppImage(ctx: *const Ctx, origins: *Origins, name: []const u8) !void {
    const e = origins.get(name) orelse return error.NotInstalled;
    const link = try ctx.path("{s}/{s}", .{ ctx.bin_dir, name });
    const desktop = try ctx.path("{s}/malta-{s}.desktop", .{ ctx.apps_dir, name });
    if (ctx.dry_run) {
        ui.dim("would delete {s}, {s} and {s}", .{ e.path, link, desktop });
        return;
    }
    for ([_][]const u8{ e.path, link, desktop }) |f| Io.Dir.cwd().deleteFile(ctx.io, f) catch {};
    for ([_][]const u8{ ".png", ".svg" }) |ext| {
        Io.Dir.cwd().deleteFile(ctx.io, try ctx.path("{s}/icons/{s}{s}", .{ ctx.data_dir, name, ext })) catch {};
    }
    origins.remove(name);
    ui.success("removed {s} (AppImage)", .{name});
}

test "detect file kinds by name and magic" {
    try std.testing.expectEqual(Kind.pkg, detect("/x/foo-1-1-x86_64.pkg.tar.zst", "").?);
    try std.testing.expectEqual(Kind.deb, detect("code_1.95_amd64.deb", "").?);
    try std.testing.expectEqual(Kind.appimage, detect("Obsidian-1.5.3.AppImage", "").?);
    try std.testing.expectEqual(Kind.appimage, detect("tool", "\x7fELF\x02\x01\x01\x00AI\x02").?);
    try std.testing.expectEqual(Kind.deb, detect("weird", "!<arch>\ndebian").?);
    try std.testing.expectEqual(Kind.rpm, detect("htop-3.3.0-5.fc43.x86_64.rpm", "").?);
    try std.testing.expectEqual(Kind.rpm, detect("download", "\xed\xab\xee\xdb\x03\x00").?);
    try std.testing.expect(detect("notes.txt", "hello world") == null);
}

test "appName strips versions and arch" {
    var buf: [64]u8 = undefined;
    try std.testing.expectEqualStrings("obsidian", appName(&buf, "Obsidian-1.5.3.AppImage"));
    try std.testing.expectEqualStrings("lm-studio", appName(&buf, "/dl/LM_Studio-0.3.5-x86_64.AppImage"));
    try std.testing.expectEqualStrings("nvim", appName(&buf, "nvim.appimage"));
    try std.testing.expectEqualStrings("krita", appName(&buf, "krita-v5.2.6-x86_64.appimage"));
    try std.testing.expectEqualStrings("cursor", appName(&buf, "Cursor-linux-x86_64.AppImage"));
}

test "parseDesktop reads the main entry only" {
    const d = parseDesktop("[Desktop Entry]\nName=Obsidian\nIcon=obsidian\nCategories=Office;\n[Desktop Action new]\nName=New\n");
    try std.testing.expectEqualStrings("Obsidian", d.name.?);
    try std.testing.expectEqualStrings("obsidian", d.icon.?);
    try std.testing.expectEqualStrings("Office;", d.categories.?);
}

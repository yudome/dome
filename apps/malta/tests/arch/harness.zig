const std = @import("std");
const Io = std.Io;
const eql = std.mem.eql;
const startsWith = std.mem.startsWith;
const print = std.debug.print;

const user = "gabe";
const home = "/home/" ++ user;
const port = 8099;
const catalog = "org.gimp.GIMP\t2.10.38\tGIMP\tGNU Image Manipulation Program\ncom.spotify.Client\t1.2.42\tSpotify\tOnline music streaming service\norg.mozilla.firefox\t133.0\tFirefox\tFast, Private & Safe Web Browser";
const real_debs = .{
    .{ "ripgrep.deb", "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep_14.1.1-1_amd64.deb" },
    .{ "bat.deb", "https://github.com/sharkdp/bat/releases/download/v0.24.0/bat_0.24.0_amd64.deb" },
    .{ "fd.deb", "https://github.com/sharkdp/fd/releases/download/v10.2.0/fd_10.2.0_amd64.deb" },
    .{ "gh.rpm", "https://github.com/cli/cli/releases/download/v2.63.2/gh_2.63.2_linux_amd64.rpm" },
    .{ "jcd.rpm", "https://packages.microsoft.com/fedora/42/prod/Packages/j/jcd-1.0.2-0.el8.x86_64.rpm" },
    .{ "libmsquic.rpm", "https://packages.microsoft.com/fedora/42/prod/Packages/l/libmsquic-2.5.12-1.x86_64.rpm" },
};

var io: Io = undefined;
var gpa: std.mem.Allocator = undefined;
var env: *std.process.Environ.Map = undefined;
var pkgs: []std.json.Value = &.{};
var aur_dir: []const u8 = "";
var passed: u32 = 0;
var failed: u32 = 0;

pub fn main(init: std.process.Init) !u8 {
    io = init.io;
    gpa = init.arena.allocator();
    env = init.environ_map;
    const args = try init.minimal.args.toSlice(gpa);
    const name = std.fs.path.basename(args[0]);
    if (eql(u8, name, "rootrun")) {
        if (std.os.linux.setgid(0) != 0 or std.os.linux.setuid(0) != 0) return 1;
        return exec(args[1..]);
    }
    if (eql(u8, name, "fakeroot")) {
        if (args.len > 1 and eql(u8, args[1], "-v")) return say0("fakeroot shim 1.0\n");
        try env.put("FAKEROOTKEY", "malta-test-shim");
        return exec(args[if (args.len > 1 and eql(u8, args[1], "--")) 2 else 1..]);
    }
    if (eql(u8, name, "flatpak")) return flatpak(args[1..]);
    if (eql(u8, name, "testapp") or std.mem.endsWith(u8, name, ".AppImage")) return appimage(args[1..]);
    if (eql(u8, name, "m")) {
        var argv: std.ArrayList([]const u8) = .empty;
        try argv.appendSlice(gpa, &.{ "runuser", "-u", user, "--", "env", fmt("TERM={s}", .{env.get("TERM") orelse "dumb"}), "HOME=" ++ home, "PATH=" ++ home ++ "/.local/bin:/opt/stubs:/usr/local/bin:/usr/bin", fmt("MALTA_AUR_URL={s}", .{env.get("MALTA_AUR_URL") orelse ""}), fmt("MALTA_AUR_MIRROR={s}/mirror/", .{env.get("MALTA_AUR_URL") orelse ""}), "MALTA_SUDO=rootrun", "FLATPAK_STUB_STATE=" ++ home ++ "/.flatpak-stub", "FLATPAK_SYSTEM_DIR=" ++ home ++ "/.flatpak-stub/system", "NO_COLOR=1", "/usr/local/bin/mt" });
        try argv.appendSlice(gpa, args[1..]);
        return exec(argv.items);
    }
    const mode = args[1];
    if (!eql(u8, mode, "run") and !eql(u8, mode, "debs") and !eql(u8, mode, "tui") and !eql(u8, mode, "repos")) return host(mode, args[2], args[3], args[4..]);
    if (eql(u8, mode, "repos")) try repos() else try setup();
    if (eql(u8, mode, "tui")) return exec(if (args.len > 2) args[2..] else &.{"bash"});
    if (eql(u8, mode, "run")) try e2e() else if (eql(u8, mode, "debs")) try debs();
    print("\n\x1b[1m{d} passed, {d} failed\x1b[0m\n", .{ passed, failed });
    return @intFromBool(failed > 0);
}

fn fmt(comptime f: []const u8, args: anytype) []const u8 {
    return std.fmt.allocPrint(gpa, f, args) catch @panic("out of memory");
}

fn read(path: []const u8) []const u8 {
    return Io.Dir.cwd().readFileAlloc(io, path, gpa, .unlimited) catch "";
}

fn write(path: []const u8, data: []const u8) !void {
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = path, .data = data });
}

fn say0(text: []const u8) u8 {
    Io.File.stdout().writeStreamingAll(io, text) catch return 1;
    return 0;
}

fn exec(argv: []const []const u8) u8 {
    const err = std.process.replace(io, .{ .argv = argv, .environ_map = env });
    print("{s}: {s}\n", .{ argv[0], @errorName(err) });
    return 127;
}

const Res = struct { code: u8, out: []const u8 };

fn run(cwd: ?[]const u8, argv: []const []const u8) Res {
    const path = fmt("/tmp/harness-{d}.out", .{std.os.linux.getpid()});
    const f = Io.Dir.cwd().createFile(io, path, .{}) catch return .{ .code = 127, .out = "" };
    defer Io.Dir.cwd().deleteFile(io, path) catch {};
    defer f.close(io);
    var c = std.process.spawn(io, .{
        .argv = argv,
        .cwd = if (cwd) |d| .{ .path = d } else .inherit,
        .stdin = .ignore,
        .stdout = .{ .file = f },
        .stderr = .{ .file = f },
    }) catch return .{ .code = 127, .out = "" };
    const term = c.wait(io) catch return .{ .code = 255, .out = "" };
    return .{ .code = switch (term) {
        .exited => |x| x,
        else => 255,
    }, .out = fmt("\n{s}\n", .{read(path)}) };
}

fn out(argv: []const []const u8) []const u8 {
    return run(null, argv).out;
}

fn code(argv: []const []const u8) u8 {
    return run(null, argv).code;
}

fn must(cwd: ?[]const u8, argv: []const []const u8) !void {
    const r = run(cwd, argv);
    if (r.code == 0) return;
    print("{s} failed:{s}", .{ argv[0], r.out });
    return error.SetupFailed;
}

fn has(text: []const u8, needle: []const u8) bool {
    return std.mem.indexOf(u8, text, needle) != null;
}

fn hasi(text: []const u8, needle: []const u8) bool {
    return has(std.ascii.allocLowerString(gpa, text) catch @panic("out of memory"), std.ascii.allocLowerString(gpa, needle) catch @panic("out of memory"));
}

fn line(text: []const u8, needle: []const u8, last: bool) []const u8 {
    const i = (if (last) std.mem.lastIndexOf(u8, text, needle) else std.mem.indexOf(u8, text, needle)) orelse return "";
    const a = if (std.mem.lastIndexOfScalar(u8, text[0 .. i + 1], '\n')) |n| n + 1 else 0;
    return text[a .. std.mem.indexOfScalarPos(u8, text, a, '\n') orelse text.len];
}

fn word(text: []const u8, w: []const u8) bool {
    var i: usize = 0;
    while (std.mem.indexOfPos(u8, text, i, w)) |j| : (i = j + 1) {
        const before = j == 0 or !isWord(text[j - 1]);
        const after = j + w.len == text.len or !isWord(text[j + w.len]);
        if (before and after) return true;
    }
    return false;
}

fn isWord(c: u8) bool {
    return std.ascii.isAlphanumeric(c) or c == '_';
}

fn span(text: []const u8, comptime key: []const u8) [2]usize {
    const at = (std.mem.indexOf(u8, text, "\n" ++ key ++ "=") orelse 0) + key.len + 2;
    return .{ at, std.mem.indexOfScalarPos(u8, text, at, '\n') orelse text.len };
}

fn setVar(text: []const u8, comptime key: []const u8, val: []const u8) []const u8 {
    const s = span(text, key);
    return fmt("{s}{s}{s}", .{ text[0..s[0]], val, text[s[1]..] });
}

fn say(title: []const u8) void {
    print("\n\x1b[1m== {s}\x1b[0m\n", .{title});
}

fn check(name: []const u8, good: bool) void {
    if (good) passed += 1 else failed += 1;
    print("  {s} {s}\n", .{ if (good) "\x1b[32mok\x1b[0m  " else "\x1b[31mFAIL\x1b[0m", name });
}

fn checkLog(name: []const u8, good: bool, log: []const u8) void {
    check(name, good);
    if (good) return;
    if (log.len <= 4000) return print("{s}\n", .{log});
    print("{s}\n...\n{s}\n", .{ log[0..2000], log[log.len - 2000 ..] });
}

fn flatpak(args: []const []const u8) !u8 {
    const state = env.get("FLATPAK_STUB_STATE") orelse "/tmp/flatpak-stub";
    try Io.Dir.cwd().createDirPath(io, state);
    const apps_path = fmt("{s}/apps", .{state});
    const log_path = fmt("{s}/log", .{state});
    var apps = read(apps_path);
    try write(log_path, fmt("{s}flatpak {s}\n", .{ read(log_path), try std.mem.join(gpa, " ", args) }));
    var pos: std.ArrayList([]const u8) = .empty;
    for (args[1..]) |a| if (!startsWith(u8, a, "-")) try pos.append(gpa, a);
    const p = pos.items;
    const cmd = args[0];
    if (eql(u8, cmd, "list")) return say0(apps);
    if (eql(u8, cmd, "search")) {
        var it = std.mem.splitScalar(u8, catalog, '\n');
        var hits: std.ArrayList(u8) = .empty;
        while (it.next()) |l| if (hasi(l, p[0])) try hits.print(gpa, "{s}\n", .{l});
        return say0(hits.items);
    }
    if (eql(u8, cmd, "install")) {
        for (p[1..]) |id| {
            const l = line(catalog, fmt("{s}\t", .{id}), false);
            if (!startsWith(u8, l, id)) return say0(fmt("error: {s} not found\n", .{id})) + 1;
            apps = fmt("{s}{s}\n", .{ apps, l[0..std.mem.lastIndexOfScalar(u8, l, '\t').?] });
            try write(apps_path, apps);
            try flatpakDeploy(id, true);
            _ = say0(fmt("Installing {s}... done\n", .{id}));
        }
        return 0;
    }
    if (eql(u8, cmd, "uninstall")) {
        for (p) |id| {
            var kept: std.ArrayList(u8) = .empty;
            var it = std.mem.tokenizeScalar(u8, apps, '\n');
            while (it.next()) |l| if (!startsWith(u8, l, fmt("{s}\t", .{id}))) try kept.print(gpa, "{s}\n", .{l});
            apps = kept.items;
            try write(apps_path, apps);
            try flatpakDeploy(id, false);
        }
        return 0;
    }
    if (eql(u8, cmd, "update")) return say0("Nothing to do.\n");
    if (eql(u8, cmd, "remote-ls")) return say0("");
    if (eql(u8, cmd, "info") or eql(u8, cmd, "remote-info")) return say0(fmt("Ref: app/{s}/x86_64/stable\n", .{p[p.len - 1]}));
    return say0(fmt("stub: unsupported {s}\n", .{cmd})) + 1;
}

fn flatpakDeploy(id: []const u8, on: bool) !void {
    const base = env.get("FLATPAK_SYSTEM_DIR") orelse "/var/lib/flatpak";
    const dir = fmt("{s}/app/{s}", .{ base, id });
    if (!on) return Io.Dir.cwd().deleteTree(io, dir);
    try Io.Dir.cwd().createDirPath(io, fmt("{s}/x86_64/stable", .{dir}));
    Io.Dir.cwd().deleteFile(io, fmt("{s}/current", .{dir})) catch {};
    try Io.Dir.cwd().symLink(io, "x86_64/stable", fmt("{s}/current", .{dir}), .{});
}

fn appimage(args: []const []const u8) !u8 {
    if (args.len == 0 or !eql(u8, args[0], "--appimage-extract")) return say0("testapp running\n");
    try Io.Dir.cwd().createDirPath(io, "squashfs-root");
    const what = if (args.len > 1) args[1] else "";
    if (eql(u8, what, "*.desktop")) {
        try write("squashfs-root/testapp.desktop", "[Desktop Entry]\nName=Test App\nComment=A fake AppImage\nIcon=testapp\nCategories=Utility;Development;\n");
    } else if (eql(u8, what, "testapp.png")) {
        try write("squashfs-root/testapp.png", "\x89PNG\r\n\x1a\n");
    } else return 1;
    return 0;
}

fn host(mode: []const u8, malta: []const u8, dir: []const u8, extra: []const []const u8) !u8 {
    const cwd = Io.Dir.cwd();
    const src = try cwd.realPathFileAlloc(io, dir, gpa);
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(gpa, &.{ "docker", "run", "--rm", "--init", "-v", fmt("{s}:/src:ro", .{src}), "-v", fmt("{s}:/out/harness:ro", .{try std.process.executablePathAlloc(io, gpa)}), "-v", fmt("{s}:/out/mt:ro", .{try cwd.realPathFileAlloc(io, malta, gpa)}) });
    if (eql(u8, mode, "e2e-repos")) {
        var it = std.mem.tokenizeScalar(u8, env.get("MALTA_E2E_DOCKER_ARGS") orelse "", ' ');
        while (it.next()) |a| try argv.append(gpa, a);
        try argv.appendSlice(gpa, &.{ "-e", fmt("MALTA_E2E_REPOS={s}", .{env.get("MALTA_E2E_REPOS") orelse "own msrpm ms ubuntu debian fedora"}), "-e", "MALTA_AUR_URL=http://127.0.0.1:1", "archlinux:latest", "/out/harness", "repos" });
    } else if (eql(u8, mode, "e2e-debs")) {
        const dl = env.get("MALTA_REAL_DEBS") orelse "/tmp/malta-real-debs";
        try cwd.createDirPath(io, dl);
        inline for (real_debs) |d| {
            const path = fmt("{s}/{s}", .{ dl, d[0] });
            cwd.access(io, path, .{}) catch try must(null, &.{ "curl", "-sSfL", "-o", path, d[1] });
        }
        try argv.appendSlice(gpa, &.{ "-v", fmt("{s}:/debs:ro", .{dl}), "-e", "MALTA_AUR_URL=http://127.0.0.1:1", "archlinux:latest", "/out/harness", "debs" });
    } else {
        aur_dir = fmt("{s}/aur", .{src});
        pkgs = (try std.json.parseFromSliceLeaky(std.json.Value, gpa, read(fmt("{s}/index.json", .{aur_dir})), .{})).array.items;
        const addr = try Io.net.IpAddress.parse("0.0.0.0", port);
        const server = try gpa.create(Io.net.Server);
        server.* = try addr.listen(io, .{ .reuse_address = true });
        (try std.Thread.spawn(.{}, serve, .{server})).detach();
        const ip = std.mem.trim(u8, out(&.{ "docker", "network", "inspect", "bridge", "-f", "{{(index .IPAM.Config 0).Gateway}}" }), "\n");
        if (eql(u8, mode, "try")) try argv.appendSlice(gpa, &.{ "-it", "-e", fmt("TERM={s}", .{env.get("TERM") orelse "xterm-256color"}) });
        try argv.appendSlice(gpa, &.{ "-e", fmt("MALTA_AUR_URL=http://{s}:{d}", .{ ip, port }), "archlinux:latest", "/out/harness", if (eql(u8, mode, "try")) "tui" else "run" });
        try argv.appendSlice(gpa, extra);
    }
    var c = try std.process.spawn(io, .{ .argv = argv.items });
    return switch (try c.wait(io)) {
        .exited => |x| x,
        else => 1,
    };
}

fn serve(server: *Io.net.Server) void {
    while (true) {
        const s = server.accept(io) catch continue;
        const t = std.Thread.spawn(.{}, handle, .{s}) catch {
            s.close(io);
            continue;
        };
        t.detach();
    }
}

fn handle(s: Io.net.Stream) void {
    defer s.close(io);
    var rb: [16384]u8 = undefined;
    var wb: [16384]u8 = undefined;
    var r = s.reader(io, &rb);
    var w = s.writer(io, &wb);
    var http = std.http.Server.init(&r.interface, &w.interface);
    while (true) {
        var req = http.receiveHead() catch return;
        const body = route(req.head.target) catch null;
        req.respond(body orelse "not found", .{ .status = if (body == null) .not_found else .ok }) catch return;
    }
}

fn decode(s: []const u8) []const u8 {
    return std.Uri.percentDecodeInPlace(gpa.dupe(u8, s) catch @panic("out of memory"));
}

fn param(query: []const u8, key: []const u8) ?[]const u8 {
    var it = std.mem.splitScalar(u8, query, '&');
    while (it.next()) |kv| {
        const e = std.mem.indexOfScalar(u8, kv, '=') orelse continue;
        if (eql(u8, decode(kv[0..e]), key)) return decode(kv[e + 1 ..]);
    }
    return null;
}

fn str(p: std.json.Value, key: []const u8) []const u8 {
    return switch (p.object.get(key) orelse .null) {
        .string => |s| s,
        else => "",
    };
}

fn find(name: []const u8) ?*std.json.Value {
    for (pkgs) |*p| if (eql(u8, str(p.*, "Name"), name)) return p;
    return null;
}

fn route(target: []const u8) !?[]const u8 {
    const q = std.mem.indexOfScalar(u8, target, '?') orelse target.len;
    const path = target[0..q];
    const query = target[@min(q + 1, target.len)..];
    var hits: std.ArrayList(std.json.Value) = .empty;
    if (eql(u8, path, "/rpc/v5/info")) {
        var it = std.mem.splitScalar(u8, query, '&');
        while (it.next()) |kv| {
            const e = std.mem.indexOfScalar(u8, kv, '=') orelse continue;
            if (eql(u8, decode(kv[0..e]), "arg[]")) if (find(decode(kv[e + 1 ..]))) |p| try hits.append(gpa, p.*);
        }
        return rpc(hits.items, "multiinfo");
    }
    if (startsWith(u8, path, "/rpc/v5/search/")) {
        const term = try std.ascii.allocLowerString(gpa, decode(path["/rpc/v5/search/".len..]));
        const by_provides = eql(u8, param(query, "by") orelse "name-desc", "provides");
        for (pkgs) |p| {
            var hit = false;
            if (by_provides) {
                hit = eql(u8, str(p, "Name"), term);
                if (p.object.get("Provides")) |pv| for (pv.array.items) |x| {
                    hit = hit or eql(u8, x.string[0 .. std.mem.indexOfScalar(u8, x.string, '=') orelse x.string.len], term);
                };
            } else hit = hasi(str(p, "Name"), term) or hasi(str(p, "Description"), term);
            if (hit) try hits.append(gpa, p);
        }
        return rpc(hits.items, "search");
    }
    if (eql(u8, path, "/packages-meta-v1.json.gz")) {
        var gz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
        var buf: [std.compress.flate.max_window_len]u8 = undefined;
        var z = try std.compress.flate.Compress.init(&gz.writer, &buf, .gzip, .default);
        try z.writer.print("{f}", .{std.json.fmt(pkgs, .{})});
        try z.finish();
        return gz.written();
    }
    if (startsWith(u8, path, "/cgit/aur.git/snapshot/") and std.mem.endsWith(u8, path, ".tar.gz")) return snapshot(path["/cgit/aur.git/snapshot/".len .. path.len - ".tar.gz".len]);
    if (startsWith(u8, path, "/mirror/")) return snapshot(path["/mirror/".len..]);
    if (eql(u8, path, "/_set")) {
        const p = find(param(query, "name") orelse "") orelse return null;
        (p.object.getPtr("Version") orelse return null).* = .{ .string = param(query, "version") orelse return null };
        return "ok";
    }
    return null;
}

fn rpc(results: []const std.json.Value, kind: []const u8) []const u8 {
    return fmt("{{\"version\":5,\"type\":\"{s}\",\"resultcount\":{d},\"results\":{f}}}", .{ kind, results.len, std.json.fmt(results, .{}) });
}

fn snapshot(base: []const u8) !?[]const u8 {
    const p = for (pkgs) |p| {
        if (eql(u8, str(p, "PackageBase"), base)) break p;
    } else return null;
    const text = read(fmt("{s}/{s}/PKGBUILD", .{ aur_dir, base }));
    if (text.len == 0) return null;
    const v = str(p, "Version");
    const dash = std.mem.lastIndexOfScalar(u8, v, '-') orelse return null;
    var tgz: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    var buf: [std.compress.flate.max_window_len]u8 = undefined;
    var gz = try std.compress.flate.Compress.Raw.init(&tgz.writer, &buf, .gzip);
    var tar: std.tar.Writer = .{ .underlying_writer = &gz.writer };
    try tar.writeDir(base, .{ .mode = 0o755 });
    try tar.writeFileBytes(fmt("{s}/PKGBUILD", .{base}), setVar(setVar(text, "pkgver", v[0..dash]), "pkgrel", v[dash + 1 ..]), .{ .mode = 0o644 });
    var si: std.ArrayList(u8) = .empty;
    try si.print(gpa, "pkgbase = {s}\n\tpkgver = {s}\n\tpkgrel = {s}\n", .{ base, v[0..dash], v[dash + 1 ..] });
    for ([_][]const u8{ "Depends", "MakeDepends" }) |k| for ((p.object.get(k) orelse continue).array.items) |d| try si.print(gpa, "\t{s} = {s}\n", .{ if (eql(u8, k, "Depends")) "depends" else "makedepends", d.string });
    try si.print(gpa, "\npkgname = {s}\n", .{str(p, "Name")});
    for ((p.object.get("Provides") orelse std.json.Value{ .array = .init(gpa) }).array.items) |d| try si.print(gpa, "\tprovides = {s}\n", .{d.string});
    try tar.writeFileBytes(fmt("{s}/.SRCINFO", .{base}), si.items, .{ .mode = 0o644 });
    try gz.finish();
    return tgz.written();
}

fn edit(path: []const u8, extra: []const u8) !void {
    var text: std.ArrayList(u8) = .empty;
    var skip = false;
    var it = std.mem.splitScalar(u8, read(path), '\n');
    while (it.next()) |l| {
        if (eql(u8, l, "[core]") or eql(u8, l, "[extra]")) skip = true;
        if (!skip) try text.print(gpa, "{s}\n", .{if (startsWith(u8, l, "OPTIONS=(")) "OPTIONS=(!strip docs !libtool !staticlibs emptydirs zipman purge !debug !lto)" else l});
        if (startsWith(u8, l, "Include")) skip = false;
    }
    try text.appendSlice(gpa, extra);
    try write(path, text.items);
}

fn recipe(name: []const u8) []const u8 {
    return read(fmt("/src/repo/{s}/PKGBUILD", .{name}));
}

fn buildPkg(name: []const u8, pkgbuild: []const u8, dest: []const u8) ![]const u8 {
    const d = fmt("/tmp/build/{s}", .{name});
    try Io.Dir.cwd().createDirPath(io, d);
    try write(fmt("{s}/PKGBUILD", .{d}), pkgbuild);
    try must(null, &.{ "chown", "-R", user, "/tmp/build" });
    try must(d, &.{ "runuser", "-u", user, "--", "makepkg", "-fd" });
    const s = span(pkgbuild, "pkgver");
    const file = fmt("{s}-{s}-1-any.pkg.tar.zst", .{ name, pkgbuild[s[0]..s[1]] });
    try must(d, &.{ "cp", file, dest });
    return fmt("{s}/{s}", .{ dest, file });
}

fn prepare() !void {
    say("setting up the container");
    try must(null, &.{ "useradd", "-m", user });
    try must(null, &.{ "install", "-m", "4755", "/out/harness", "/usr/local/bin/rootrun" });
    try must(null, &.{ "install", "-m", "755", "/out/harness", "/out/mt", "/usr/local/bin/" });
    try must(null, &.{ "ln", "-s", "mt", "/usr/local/bin/malta" });
    try must(null, &.{ "install", "-m", "755", "-o", user, "/out/harness", home ++ "/TestApp-2.3.1-x86_64.AppImage" });
    try Io.Dir.cwd().createDirPath(io, "/opt/stubs");
    inline for (.{ "/usr/local/bin/m", "/usr/local/bin/fakeroot", "/opt/stubs/flatpak" }) |l| try Io.Dir.symLinkAbsolute(io, "/usr/local/bin/harness", l, .{});
    try must(null, &.{ "install", "-d", "-o", user, home ++ "/.config", home ++ "/.config/malta" });
    try settings("default_repos = no\n");
}

fn settings(text: []const u8) !void {
    try write(home ++ "/.config/malta/settings", text);
}

fn setup() !void {
    try prepare();
    const root = Io.Dir.cwd();
    try edit("/etc/makepkg.conf", "PACMAN_AUTH=(rootrun)\n");
    try root.createDirPath(io, "/srv/repo");
    try root.createDirPath(io, "/srv/debpkg");
    const lib = try buildPkg("libdep-malta", recipe("libdep-malta"), "/srv/repo");
    const hello = try buildPkg("hello-malta", recipe("hello-malta"), "/srv/repo");
    _ = try buildPkg("deb-hello", recipe("deb-hello"), "/srv/debpkg");
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", lib, hello });
    try edit("/etc/pacman.conf", "\n[maltatest]\nSigLevel = Optional TrustAll\nServer = file:///srv/repo\n");
    try must(null, &.{ "pacman", "-Sy", "--noconfirm" });
    try mkdeb("/tmp/debsrc", &.{
        .{ "control/control", "Package: deb-hello\nVersion: 1.0-1\nArchitecture: amd64\nMaintainer: Test <test@example.invalid>\nInstalled-Size: 4\nDepends: libc6 (>= 2.34), libdep-malta (>= 1.0), libweird9\nDescription: hello from a .deb\n A tiny test package.\n" },
        .{ "control/postinst", "#!/bin/sh\necho postinst ran > /tmp/postinst-ran\n" },
        .{ "control/postrm", "#!/bin/sh\necho \"$1\" > /tmp/postrm-ran\n" },
        .{ "data/bin/deb-hello", "#!/bin/sh\necho deb-hello\n" },
        .{ "data/usr/share/doc/deb-hello/README", "readme\n" },
    }, home ++ "/hello_1.0_amd64.deb");
    try must(null, &.{ "chown", user, home ++ "/hello_1.0_amd64.deb" });
    try std.process.setCurrentPath(io, home);
}

fn mkdeb(d: []const u8, files: []const [2][]const u8, dest: []const u8) !void {
    const root = Io.Dir.cwd();
    root.deleteTree(io, d) catch {};
    var control: std.ArrayList([]const u8) = .empty;
    try control.appendSlice(gpa, &.{ "tar", "-C", fmt("{s}/control", .{d}), "--owner=0", "--group=0", "-czf", fmt("{s}/control.tar.gz", .{d}) });
    try root.createDirPath(io, fmt("{s}/data", .{d}));
    for (files) |f| {
        const p = fmt("{s}/{s}", .{ d, f[0] });
        try root.createDirPath(io, std.fs.path.dirname(p).?);
        try write(p, f[1]);
        if (startsWith(u8, f[1], "#!")) try must(null, &.{ "chmod", "755", p });
        if (startsWith(u8, f[0], "control/")) try control.append(gpa, fmt("./{s}", .{f[0]["control/".len..]}));
    }
    try write(fmt("{s}/debian-binary", .{d}), "2.0\n");
    try must(null, control.items);
    try must(null, &.{ "tar", "-C", fmt("{s}/data", .{d}), "--owner=0", "--group=0", "-cJf", fmt("{s}/data.tar.xz", .{d}), "." });
    var ar: std.ArrayList(u8) = .empty;
    try ar.appendSlice(gpa, "!<arch>\n");
    inline for (.{ "debian-binary", "control.tar.gz", "data.tar.xz" }) |n| {
        const data = read(fmt("{s}/{s}", .{ d, n }));
        try ar.print(gpa, "{s:<16}{s:<12}{s:<6}{s:<6}{s:<8}{d:<10}`\n{s}", .{ n, "0", "0", "0", "100644", data.len, data });
        if (data.len % 2 == 1) try ar.append(gpa, '\n');
    }
    try write(dest, ar.items);
}

fn e2e() !void {
    say("basics");
    check("version prints", has(out(&.{ "m", "--version" }), "\nmt "));
    check("malta is an alias of mt", has(out(&.{ "malta", "--version" }), "\nmt "));
    check("help lists install", has(out(&.{ "m", "help" }), "mt install"));
    check("unknown command exits 2", code(&.{ "m", "frobnicate" }) == 2);
    check("unknown command suggests install", has(out(&.{ "m", "firefoxx" }), "mt install firefoxx"));

    say("search and info");
    check("search finds the repo package", has(out(&.{ "m", "search", "hello" }), "maltatest/hello-malta 1.0-1"));
    var o = out(&.{ "m", "search", "malta-aur" });
    check("search finds AUR packages", has(o, "aur/malta-aur-lib 1.0-1"));
    check("AUR results sorted by popularity", has(line(o, "\naur/", false), "malta-aur-lib"));
    check("search finds Flatpak apps", has(out(&.{ "m", "search", "gimp" }), "flatpak/org.gimp.GIMP"));
    check("search for nothing exits 1", code(&.{ "m", "search", "zzzznothinghere", "--no-aur", "--no-flatpak" }) == 1);
    check("AUR index refreshes from the metadata dump", code(&.{ "m", "refresh-aur-index" }) == 0);
    check("AUR search works offline from the index", has(out(&.{ "env", "MALTA_AUR_URL=http://127.0.0.1:1", "m", "search", "--aur", "malta-aur" }), "aur/malta-aur-lib 1.0-1"));
    const appstream = home ++ "/.local/share/flatpak/appstream/flathub/x86_64/active";
    try must(null, &.{ "runuser", "-u", user, "--", "mkdir", "-p", appstream });
    try write(appstream ++ "/appstream.xml", "<components><component type=\"desktop-application\"><id>org.example.Appstreamy</id><name>Appstreamy</name><summary>Reads &amp; writes</summary><releases><release version=\"3.1\"/></releases></component></components>\n");
    check("Flathub search reads the appstream data", has(out(&.{ "m", "search", "--flatpak", "appstreamy" }), "flatpak/org.example.Appstreamy 3.1\n    Appstreamy - Reads & writes"));
    try Io.Dir.cwd().deleteTree(io, home ++ "/.local/share/flatpak");
    o = out(&.{ "m", "info", "hello-malta" });
    check("info shows repo source", has(o, "repo (maltatest)"));
    check("info shows provides", has(o, "hello-virtual"));
    check("info for AUR shows orphaned", has(out(&.{ "m", "info", "malta-aur-prov" }), "orphaned"));

    say("dry run changes nothing");
    const dry = out(&.{ "m", "-y", "--dry-run", "install", "hello-malta" });
    checkLog("dry run shows the pacman command", has(dry, "rootrun pacman -U --needed --noconfirm " ++ home ++ "/.cache/malta/pkg/libdep-malta-1.0-1-any.pkg.tar.zst " ++ home ++ "/.cache/malta/pkg/hello-malta-1.0-1-any.pkg.tar.zst"), dry);
    check("dry run installed nothing", code(&.{ "pacman", "-Q", "hello-malta" }) != 0);

    say("install from the repo");
    _ = out(&.{ "m", "-y", "install", "hello-malta" });
    check("hello-malta installed", code(&.{ "pacman", "-Q", "hello-malta" }) == 0);
    check("its dependency came along", code(&.{ "pacman", "-Q", "libdep-malta" }) == 0);
    check("dependency marked as dependency", has(out(&.{ "pacman", "-Qi", "libdep-malta" }), "Installed as a dependency"));
    check("hello-malta runs", has(out(&.{"hello-malta"}), "v1.0"));
    o = out(&.{ "m", "list" });
    var cols = std.mem.tokenizeScalar(u8, line(o, "\nhello-malta ", false), ' ');
    _ = cols.next();
    check("list shows it, tagged maltatest", eql(u8, cols.next() orelse "", "1.0-1") and startsWith(u8, cols.next() orelse "", "maltatest"));
    check("list hides dependencies", !has(o, "\nlibdep-malta"));
    check("list --all shows dependencies", has(out(&.{ "m", "list", "--all" }), "\nlibdep-malta"));
    check("install by provides name works", has(out(&.{ "m", "-y", "--dry-run", "install", "hello-virtual" }), "pacman -S --needed --noconfirm hello-virtual"));

    say("install from the AUR (with AUR deps and a provides)");
    const aur = out(&.{ "m", "-y", "install", "malta-aur-app" });
    check("malta-aur-app installed", code(&.{ "pacman", "-Q", "malta-aur-app" }) == 0);
    check("AUR dep malta-aur-lib installed", code(&.{ "pacman", "-Q", "malta-aur-lib" }) == 0);
    check("libthing came from malta-aur-prov", code(&.{ "pacman", "-Q", "malta-aur-prov" }) == 0);
    check("app is explicit", has(out(&.{ "pacman", "-Qi", "malta-aur-app" }), "Explicitly installed"));
    check("AUR deps are dependencies", has(out(&.{ "pacman", "-Qi", "malta-aur-lib" }), "Installed as a dependency"));
    check("deps built before the app", has(line(aur, "building", true), "malta-aur-app"));
    check("app runs", has(out(&.{"malta-aur-app"}), "aur app 1.0"));
    check("list --source aur shows the app", has(out(&.{ "m", "list", "--source", "aur" }), "\nmalta-aur-app"));
    check("installed packages are skipped", has(out(&.{ "m", "-y", "install", "malta-aur-lib" }), "already installed"));
    _ = out(&.{ "pacman", "-Rdd", "--noconfirm", "malta-aur-lib" });
    check("root can't build AUR packages", has(out(&.{ "env", "HOME=/root", "/usr/local/bin/mt", "-y", "install", "--aur", "malta-aur-lib" }), "as root"));
    check("second install reuses the build without the network", has(out(&.{ "env", "MALTA_AUR_URL=http://127.0.0.1:1", "m", "-y", "install", "malta-aur-lib" }), "already built"));
    _ = out(&.{ "pacman", "-D", "--asdeps", "malta-aur-lib" });
    check("AUR typo explains and suggests", has(out(&.{ "m", "-y", "install", "hello-maltaa" }), "isn't in the repos or the AUR"));

    say("install local files");
    _ = out(&.{ "m", "-y", "install", "./TestApp-2.3.1-x86_64.AppImage" });
    check("AppImage copied", code(&.{ "test", "-x", home ++ "/.local/share/malta/appimages/testapp.AppImage" }) == 0);
    check("AppImage linked on PATH", code(&.{ "test", "-L", home ++ "/.local/bin/testapp" }) == 0);
    check("AppImage runs by name", has(out(&.{ "runuser", "-u", user, "--", home ++ "/.local/bin/testapp" }), "testapp running"));
    const desktop = fmt("\n{s}", .{read(home ++ "/.local/share/applications/malta-testapp.desktop")});
    check("desktop entry uses embedded name", has(desktop, "\nName=Test App\n"));
    check("desktop entry uses embedded icon", has(desktop, "\nIcon=" ++ home ++ "/.local/share/malta/icons/testapp.png\n"));
    const deb = out(&.{ "m", "-y", "install", "--local", "./hello_1.0_amd64.deb" });
    check(".deb converted and installed", code(&.{ "pacman", "-Q", "deb-hello" }) == 0);
    check("list --source deb shows it", has(out(&.{ "m", "list", "--source", "deb" }), "\ndeb-hello"));
    check(".deb binary moved to /usr/bin", has(out(&.{"deb-hello"}), "deb-hello") and code(&.{ "pacman", "-Qo", "/usr/bin/deb-hello" }) == 0);
    check(".deb docs kept in the package", has(out(&.{ "pacman", "-Ql", "deb-hello" }), "/usr/share/doc/deb-hello/README"));
    const depends = line(out(&.{ "pacman", "-Qi", "deb-hello" }), "\nDepends On", false);
    check(".deb deps mapped (libdep-malta)", has(depends, "libdep-malta"));
    check(".deb libc6 mapped to glibc", has(depends, "glibc"));
    check("unmatched .deb dep is warned", has(deb, "libweird9"));
    check(".deb postinst ran on install", has(read("/tmp/postinst-ran"), "postinst ran") and has(deb, "install scripts"));
    try must(null, &.{ "install", "-m", "644", "-o", user, "/srv/debpkg/deb-hello-1.0-1-any.pkg.tar.zst", home });
    _ = out(&.{ "m", "-y", "rm", "deb-hello" });
    check(".deb postrm ran on remove", has(fmt("\n{s}", .{read("/tmp/postrm-ran")}), "\nremove\n"));
    _ = out(&.{ "m", "-y", "install", "./deb-hello-1.0-1-any.pkg.tar.zst" });
    check("pacman package file installed", code(&.{ "pacman", "-Q", "deb-hello" }) == 0);
    check("recorded as a pkg file", has(out(&.{ "m", "list", "--source", "pkg" }), "\ndeb-hello"));
    try write("/tmp/x.txt", "hi\n");
    check("not-a-package file is refused", has(out(&.{ "m", "-y", "install", "--local", "/tmp/x.txt" }), "not a .deb"));

    say("install from Flathub");
    _ = out(&.{ "m", "-y", "install", "org.gimp.GIMP" });
    check("flatpak install called with remote", has(read(home ++ "/.flatpak-stub/log"), "flatpak install -y --noninteractive flathub org.gimp.GIMP"));
    check("list shows the Flatpak app", has(out(&.{ "m", "list", "--source", "flatpak" }), "\norg.gimp.GIMP"));
    o = out(&.{ "m", "list" });
    _ = out(&.{ "pacman", "-R", "--noconfirm", "hello-malta" });
    const both = out(&.{ "m", "-y", "install", "hello-malta", "com.spotify.Client" });
    check("repo and Flathub install together", has(both, "Installing com.spotify.Client... done") and has(read(home ++ "/.flatpak-stub/apps"), "com.spotify.Client"));
    _ = out(&.{ "m", "-y", "rm", "com.spotify.Client" });
    check("list shows every source at once", has(o, " maltatest\n") and has(o, " aur\n") and has(o, " appimage\n") and has(o, " pkg\n") and has(o, " flatpak\n"));

    say("updates across sources");
    check("nothing to update at first", has(out(&.{ "m", "update", "--check" }), "up to date"));
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", try buildPkg("hello-malta", setVar(recipe("hello-malta"), "pkgver", "1.1"), "/srv/repo") });
    try must(null, &.{ "pacman", "-Sy" });
    check("a package command refreshes the sync cache", code(&.{ "m", "list", "--names" }) == 0);
    try must(null, &.{ "curl", "-fsS", fmt("{s}/_set?name=malta-aur-lib&version=1.1-1", .{env.get("MALTA_AUR_URL").?}) });
    o = out(&.{ "m", "update", "--check" });
    check("check sees the repo update", has(o, "  hello-malta") and has(o, "1.0-1  →  1.1-1"));
    check("check leaves the AUR out unless asked", !has(o, "  malta-aur-lib"));
    o = out(&.{ "m", "update", "--check", "--with-aur" });
    check("check refreshes the AUR index and sees the AUR update", has(o, "  aur 1\n  malta-aur-lib") and has(o, "1.0-1  →  1.1-1"));
    o = out(&.{ "m", "update", "--check", "--aur" });
    check("check --aur selects only the AUR", has(o, "  malta-aur-lib") and !has(o, "  hello-malta"));
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", try buildPkg("libdep-malta", setVar(recipe("libdep-malta"), "pkgver", "1.1"), "/srv/repo") });
    o = out(&.{ "m", "-y", "update" });
    const list_at = std.mem.indexOf(u8, o, "  hello-malta") orelse o.len;
    const sync_at = std.mem.indexOf(u8, o, "syncing repos") orelse 0;
    checkLog("the update list is shown after the sync", list_at > sync_at, o);
    checkLog("updates found after sync are in the same list", has(o, "  libdep-malta") and !has(o, "more after sync") and !has(o, "1 more after sync"), o);
    checkLog("the summary names each source", has(o, "updated 2 pacman, 1 aur"), o);
    check("repo package updated", has(out(&.{ "pacman", "-Q", "hello-malta" }), "1.1-1"));
    check("the update found only after sync was installed", has(out(&.{ "pacman", "-Q", "libdep-malta" }), "1.1-1"));
    check("AUR package rebuilt and updated", has(out(&.{ "pacman", "-Q", "malta-aur-lib" }), "1.1-1"));
    check("update kept it a dependency", has(out(&.{ "pacman", "-Qi", "malta-aur-lib" }), "Installed as a dependency"));
    check("flatpak update ran", has(read(home ++ "/.flatpak-stub/log"), "flatpak update -y"));
    check("all up to date afterwards", has(out(&.{ "m", "update", "--check", "--with-aur" }), "up to date"));
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", try buildPkg("hello-malta", setVar(recipe("hello-malta"), "pkgver", "1.2"), "/srv/repo") });
    try must(null, &.{ "pacman", "-Sy" });
    check("a package command refreshes the sync cache after the bump", code(&.{ "m", "list", "--names" }) == 0);
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", try buildPkg("hello-malta", setVar(recipe("hello-malta"), "pkgver", "1.3"), "/srv/repo") });
    try must(null, &.{ "repo-add", "-q", "/srv/repo/maltatest.db.tar.gz", try buildPkg("libdep-malta", setVar(recipe("libdep-malta"), "pkgver", "1.2"), "/srv/repo") });
    o = out(&.{ "m", "-y", "update", "hello-malta" });
    checkLog("a post-sync version bump is shown", has(o, "1.1-1  →  1.3-1") and !has(o, "more after sync") and !has(o, "1 more after sync"), o);
    checkLog("a named update leaves other packages alone", has(o, "updated 1 pacman; skipped 1 pacman"), o);
    check("the bumped version was installed", has(out(&.{ "pacman", "-Q", "hello-malta" }), "1.3-1"));
    check("the unnamed package stayed put", has(out(&.{ "pacman", "-Q", "libdep-malta" }), "1.1-1"));
    o = out(&.{ "m", "-y", "update", "--repo" });
    checkLog("update --repo only updates repo packages", has(o, "updated 1 pacman") and !has(o, "  aur"), o);
    check("the remaining repo package updated", has(out(&.{ "pacman", "-Q", "libdep-malta" }), "1.2-1"));
    check("all up to date after the bump", has(out(&.{ "m", "update", "--check", "--with-aur" }), "up to date"));

    say("remove from every source");
    check("removing something absent explains", has(out(&.{ "m", "-y", "remove", "not-installed-thing" }), "isn't installed"));
    _ = out(&.{ "m", "-y", "uninstall", "testapp", "org.gimp.GIMP", "malta-aur-app", "deb-hello", "hello-malta" });
    check("AppImage files gone", code(&.{ "test", "-e", home ++ "/.local/bin/testapp" }) != 0 and code(&.{ "test", "-e", home ++ "/.local/share/applications/malta-testapp.desktop" }) != 0);
    check("Flatpak removed", !has(read(home ++ "/.flatpak-stub/apps"), "gimp"));
    check("AUR app removed", code(&.{ "pacman", "-Q", "malta-aur-app" }) != 0);
    check("unused AUR deps removed too", code(&.{ "pacman", "-Q", "malta-aur-lib" }) != 0 and code(&.{ "pacman", "-Q", "malta-aur-prov" }) != 0);
    check("repo package and its dep removed", code(&.{ "pacman", "-Q", "hello-malta" }) != 0 and code(&.{ "pacman", "-Q", "libdep-malta" }) != 0);
    const origins = read(home ++ "/.local/state/malta/origins.tsv");
    check("origins record cleaned up", !has(origins, "testapp") and !has(origins, "malta-aur-app") and !has(origins, "deb-hello"));
}

fn debs() !void {
    inline for (real_debs) |d| try must(null, &.{ "install", "-m", "644", "-o", user, "/debs/" ++ d[0], home });

    say("command-line tools");
    var warned = false;
    inline for (.{ .{ "ripgrep", "rg" }, .{ "bat", "bat" }, .{ "fd", "fd" } }) |t| {
        const log = out(&.{ "m", "-y", "install", "--local", "./" ++ t[0] ++ ".deb" });
        warned = warned or hasi(log, "\nwarning");
        check(t[0] ++ " installed", code(&.{ "pacman", "-Q", t[0] }) == 0);
        check(t[1] ++ " runs", code(&.{ t[1], "--version" }) == 0);
        check(t[1] ++ " has no missing shared libraries", !has(out(&.{ "ldd", "/usr/bin/" ++ t[1] }), "not found"));
        check(t[0] ++ " man page packaged", has(out(&.{ "pacman", "-Ql", t[0] }), "/usr/share/man/"));
    }
    check("pacman had no warnings", !warned);
    const bat = out(&.{ "pacman", "-Qi", "bat" });
    const owner = std.mem.trim(u8, out(&.{ "pacman", "-Qoq", "/usr/lib/libgcc_s.so.1" }), " \n");
    check("bat's shared libraries became the Arch packages that ship them", owner.len > 0 and has(bat, owner) and has(bat, "glibc"));
    const o = out(&.{ "m", "list", "--source", "deb" });
    check("list --source deb shows all three", std.mem.count(u8, o, "\nripgrep ") + std.mem.count(u8, o, "\nbat ") + std.mem.count(u8, o, "\nfd ") == 3);
    _ = out(&.{ "m", "-y", "uninstall", "ripgrep", "bat", "fd" });
    check("tools removed", code(&.{ "pacman", "-Q", "ripgrep" }) != 0 and code(&.{ "pacman", "-Q", "bat" }) != 0 and code(&.{ "pacman", "-Q", "fd" }) != 0);

    say("rpm files");
    _ = out(&.{ "m", "-y", "install", "--local", "./gh.rpm" });
    check("gh rpm installed", code(&.{ "pacman", "-Q", "gh" }) == 0);
    check("gh from the rpm runs", has(out(&.{ "gh", "--version" }), "2.63.2"));
    _ = out(&.{ "m", "-y", "install", "--local", "./jcd.rpm" });
    check("jcd rpm installed with its files", code(&.{ "pacman", "-Q", "jcd" }) == 0 and has(out(&.{ "pacman", "-Ql", "jcd" }), "/usr/"));
    const quic = out(&.{ "m", "-y", "install", "--local", "./libmsquic.rpm" });
    check("libmsquic rpm installed", code(&.{ "pacman", "-Q", "libmsquic" }) == 0);
    const lib = std.mem.trim(u8, out(&.{ "sh", "-c", "pacman -Qlq libmsquic | grep -m1 'libmsquic.so'" }), " \n");
    const ldd = out(&.{ "ldd", lib });
    var named = lib.len > 0;
    var lines = std.mem.tokenizeScalar(u8, ldd, '\n');
    while (lines.next()) |l| if (has(l, "not found")) {
        named = named and has(quic, std.mem.trim(u8, l[0 .. std.mem.find(u8, l, " =>") orelse l.len], " \t"));
    };
    check("every library libmsquic lacks is named in the warning", named);
    const quic_info = out(&.{ "pacman", "-Qi", "libmsquic" });
    check("libmsquic depends on glibc through its sonames", has(quic_info, "glibc"));
    check("rpm conversion reports what it could not match", has(quic, "needs from Arch") or has(quic, "no Arch match"));
    const ro = out(&.{ "m", "list", "--source", "rpm" });
    check("list --source rpm shows all three", has(ro, "gh ") and has(ro, "jcd ") and has(ro, "libmsquic "));
    _ = out(&.{ "m", "-y", "uninstall", "gh", "jcd", "libmsquic" });
    check("rpm packages removed", code(&.{ "pacman", "-Q", "gh" }) != 0 and code(&.{ "pacman", "-Q", "jcd" }) != 0 and code(&.{ "pacman", "-Q", "libmsquic" }) != 0);
}

const Deb = struct { name: []const u8, ver: []const u8, arch: []const u8, deps: []const u8 = "", provides: []const u8 = "", files: []const [2][]const u8 };

const chain = [_]Deb{
    .{ .name = "maltachain", .ver = "1.0-1", .arch = "amd64", .deps = "maltachain-virtual, libc6 (>= 2.34)", .files = &.{.{ "data/usr/bin/maltachain", "#!/bin/sh\nexec /usr/lib/maltachain/greet\n" }} },
    .{ .name = "maltachain-lib", .ver = "1.4-1", .arch = "amd64", .deps = "maltachain-data (>= 2)", .provides = "maltachain-virtual", .files = &.{.{ "data/usr/lib/maltachain/greet", "#!/bin/sh\ncat /usr/share/maltachain/words\n" }} },
    .{ .name = "maltachain-data", .ver = "2.1", .arch = "all", .files = &.{ .{ "data/usr/share/maltachain/words", "hello from the chain\n" }, .{ "data/usr/share/terminfo/x/xterm", "not a terminfo entry\n" } } },
};

const far = "Valid-Until: Fri, 01 Jan 2100 00:00:00 UTC\n";
const ms_key = "https://packages.microsoft.com/keys/microsoft.asc";

fn sha(data: []const u8) []const u8 {
    var d: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(data, &d, .{});
    return fmt("{s}", .{std.fmt.bytesToHex(d, .lower)});
}

fn gpg(dir: []const u8, args: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(gpa, &.{ "env", fmt("GNUPGHOME={s}", .{dir}), "gpg", "--batch", "--yes", "--quiet", "--pinentry-mode", "loopback", "--passphrase", "" });
    try argv.appendSlice(gpa, args);
    try must(null, argv.items);
}

fn gpgKey(dir: []const u8, name: []const u8, dest: []const u8) !void {
    try Io.Dir.cwd().createDirPath(io, dir);
    try must(null, &.{ "chmod", "700", dir });
    try gpg(dir, &.{ "--quick-gen-key", fmt("{s} <test@example.invalid>", .{name}), "ed25519", "sign", "never" });
    try gpg(dir, &.{ "--armor", "--export", "-o", dest });
}

fn aptRepo(dir: []const u8, key: []const u8, valid: []const u8) !void {
    const root = Io.Dir.cwd();
    root.deleteTree(io, dir) catch {};
    try root.createDirPath(io, fmt("{s}/pool", .{dir}));
    var list: std.ArrayList(u8) = .empty;
    for (chain) |d| {
        var files: std.ArrayList([2][]const u8) = .empty;
        const deps = if (d.deps.len > 0) fmt("Depends: {s}\n", .{d.deps}) else "";
        const provides = if (d.provides.len > 0) fmt("Provides: {s}\n", .{d.provides}) else "";
        try files.append(gpa, .{ "control/control", fmt("Package: {s}\nVersion: {s}\nArchitecture: {s}\nMaintainer: Test <test@example.invalid>\n{s}{s}Description: {s} for the chain test\n", .{ d.name, d.ver, d.arch, deps, provides, d.name }) });
        try files.appendSlice(gpa, d.files);
        const rel = fmt("pool/{s}_{s}_{s}.deb", .{ d.name, d.ver, d.arch });
        try mkdeb(fmt("/tmp/mkdeb-{s}", .{d.name}), files.items, fmt("{s}/{s}", .{ dir, rel }));
        const data = read(fmt("{s}/{s}", .{ dir, rel }));
        try list.print(gpa, "Package: {s}\nVersion: {s}\nArchitecture: {s}\n", .{ d.name, d.ver, d.arch });
        if (d.deps.len > 0) try list.print(gpa, "Depends: {s}\n", .{d.deps});
        if (d.provides.len > 0) try list.print(gpa, "Provides: {s}\n", .{d.provides});
        try list.print(gpa, "Filename: {s}\nSize: {d}\nSHA256: {s}\nDescription: {s} for the chain test\n\n", .{ rel, data.len, sha(data), d.name });
    }
    var sums: std.ArrayList(u8) = .empty;
    const p = "main/binary-amd64/Packages";
    const full = fmt("{s}/dists/stable/{s}", .{ dir, p });
    try root.createDirPath(io, std.fs.path.dirname(full).?);
    try write(full, list.items);
    try must(null, &.{ "gzip", "-nkf", full });
    for ([_][]const u8{ "", ".gz" }) |ext| {
        const data = read(fmt("{s}{s}", .{ full, ext }));
        try sums.print(gpa, " {s} {d} {s}{s}\n", .{ sha(data), data.len, p, ext });
    }
    try sign(dir, key, fmt("Origin: malta\nSuite: stable\nCodename: stable\nDate: Thu, 26 Nov 2026 00:00:00 UTC\n{s}Architectures: amd64\nComponents: main\nSHA256:\n{s}", .{ valid, sums.items }));
}

fn sign(dir: []const u8, key: []const u8, release: []const u8) !void {
    const r = fmt("{s}/dists/stable/Release", .{dir});
    try write(r, release);
    try gpg(key, &.{ "--clearsign", "-o", fmt("{s}/dists/stable/InRelease", .{dir}), r });
    try gpg(key, &.{ "--detach-sign", "-o", fmt("{s}/dists/stable/Release.gpg", .{dir}), r });
}

fn replace(path: []const u8, old: []const u8, new: []const u8) !void {
    const data = read(path);
    if (std.mem.indexOf(u8, data, old) == null) return error.SetupFailed;
    try write(path, try std.mem.replaceOwned(u8, gpa, data, old, new));
}

fn copy(from: []const u8, to: []const u8) !void {
    Io.Dir.cwd().deleteTree(io, to) catch {};
    try must(null, &.{ "cp", "-a", from, to });
}

fn added(name: []const u8) bool {
    return has(out(&.{ "m", "repo", "list" }), fmt("\n{s}  ", .{name}));
}

fn refused(name: []const u8, url: []const u8, key: []const u8, args: []const []const u8, why: []const u8) bool {
    var argv: std.ArrayList([]const u8) = .empty;
    argv.appendSlice(gpa, &.{ "m", "-y", "repo", "add", name, url }) catch return false;
    argv.appendSlice(gpa, args) catch return false;
    argv.appendSlice(gpa, &.{ "--key", key }) catch return false;
    const r = run(null, argv.items);
    return r.code != 0 and has(r.out, why) and !added(name) and code(&.{ "test", "-e", fmt(home ++ "/.local/state/malta/repos/{s}.key", .{name}) }) != 0;
}

fn none(names: []const []const u8) bool {
    for (names) |n| if (code(&.{ "pacman", "-Q", n }) == 0) return false;
    return true;
}

fn all(names: []const []const u8) bool {
    for (names) |n| if (code(&.{ "pacman", "-Q", n }) != 0) return false;
    return true;
}

fn repos() !void {
    try prepare();
    try std.process.setCurrentPath(io, home);
    const want = env.get("MALTA_E2E_REPOS") orelse "own msrpm ms ubuntu debian fedora";
    _ = code(&.{ "pacman-key", "--init" });
    _ = code(&.{ "pacman-key", "--populate", "archlinux" });
    print("  Arch sync databases: {s}\n", .{if (code(&.{ "pacman", "-Sy", "--noconfirm" }) == 0) "yes" else "unavailable, only the installed system counts"});
    if (word(want, "own")) try ownApt();
    if (word(want, "msrpm")) try msRpm();
    if (word(want, "ms")) msApt();
    if (word(want, "own")) try fileRepos();
    try builtIn();
    if (word(want, "ubuntu")) distro("ubuntu", "/usr/games/", "fortunes-min");
    if (word(want, "debian")) distro("debian", "/usr/games/", "fortunes-min");
    if (word(want, "fedora")) distro("fedora", "/usr/bin/", "recode");
}

fn fileRepos() !void {
    say("repos listed in ~/.config/malta/repos");
    const list = home ++ "/.config/malta/repos";
    try must(null, &.{ "cp", "/srv/a.asc", home ++ "/.config/malta/a.asc" });
    try write(list, "# my repos\nfiled  apt  file:///srv/apt/  stable main  key=a.asc\n");
    var o = out(&.{ "m", "repo", "list" });
    check("repo list shows a repo from the repos file", has(o, "filed  deb  file:///srv/apt stable main") and has(o, "from your repos file"));
    o = out(&.{ "m", "repo", "sync", "filed" });
    check("it syncs with the key the file names", has(o, "synced filed (3 packages)"));
    check("search finds its packages", has(out(&.{ "m", "search", "maltachain-lib", "--no-aur", "--no-flatpak" }), "filed/maltachain-lib"));
    const st = fmt(home ++ "/.cache/malta/repos/filed.tdb", .{});
    const before = out(&.{ "stat", "-c", "%Y %i", st });
    o = out(&.{ "m", "repo", "sync", "filed" });
    check("an unchanged signed index skips the rebuild", has(o, "synced filed (3 packages)") and std.mem.eql(u8, before, out(&.{ "stat", "-c", "%Y %i", st })));
    o = out(&.{ "m", "repo", "remove", "filed" });
    check("remove points to the repos file instead", has(o, "filed comes from " ++ home ++ "/.config/malta/repos") and added("filed"));
    check("add refuses a name the repos file uses", has(out(&.{ "m", "-y", "repo", "add", "filed", "file:///srv/apt", "stable", "main", "--key", "/srv/a.asc" }), "comes from"));
    try write(list, "filed  apt  file:///srv/apt  stable main  key=b.asc\n");
    try must(null, &.{ "cp", "/srv/b.asc", home ++ "/.config/malta/b.asc" });
    try must(null, &.{ "rm", "-f", home ++ "/.cache/malta/repos/filed/stamp" });
    check("the wrong key in the repos file is refused", has(out(&.{ "m", "repo", "sync", "filed" }), "doesn't match its key"));
    try write(list, "filed apt file:///srv/apt\n");
    o = out(&.{ "m", "repo", "list" });
    check("a broken line in the repos file is reported", has(o, "has a line malta can't read"));
    try must(null, &.{ "rm", "-f", list });
    check("deleting the line forgets the repo", !added("filed"));
}

fn builtIn() !void {
    say("Debian, Ubuntu and Fedora built in");
    check("built-in repos are off with default_repos = no", !has(out(&.{ "m", "repo", "list" }), "built in"));
    try settings("# malta\ndefault_repos = yes\n");
    const o = out(&.{ "m", "repo", "list" });
    check("default_repos = yes lists debian, ubuntu and fedora", has(o, "debian  deb  https://deb.debian.org/debian stable main") and has(o, "ubuntu  deb  http://archive.ubuntu.com/ubuntu stonking main universe") and has(o, "fedora  rpm") and has(o, "built in"));
    check("they say they need a sync first", has(o, "not synced yet: debian, ubuntu, fedora"));
    check("remove explains how to turn them off", has(out(&.{ "m", "repo", "remove", "debian" }), "default_repos = no"));
    check("add refuses a built-in name", has(out(&.{ "m", "-y", "repo", "add", "ubuntu", "http://x.invalid", "noble", "main", "--key", "/srv/a.asc" }), "comes built in"));
}

fn ownApt() !void {
    say("a signed apt repo of our own");
    try gpgKey("/tmp/gpg-a", "malta test", "/srv/a.asc");
    try gpgKey("/tmp/gpg-b", "someone else", "/srv/b.asc");
    try aptRepo("/srv/apt", "/tmp/gpg-a", far);
    var o = out(&.{ "m", "-y", "repo", "add", "own", "file:///srv/apt", "stable", "main", "--key", "/srv/a.asc" });
    check("repo added with its 3 packages after the signature check", has(o, "3 packages"));
    check("the key's fingerprint is shown before trusting it", has(o, "fingerprint") and has(o, "malta test"));
    check("repo list shows it", has(out(&.{ "m", "repo", "list" }), "own  deb  file:///srv/apt stable main  (3 packages)"));
    o = out(&.{ "m", "search", "maltachain", "--no-aur", "--no-flatpak" });
    check("search finds all three packages", has(o, "maltachain ") and has(o, "maltachain-lib") and has(o, "maltachain-data"));
    o = out(&.{ "m", "-y", "install", "maltachain" });
    check("the plan holds the whole chain", has(o, "3 packages") and has(o, "(deb repo)"));
    checkLog("app, library and data installed", all(&.{ "maltachain", "maltachain-lib", "maltachain-data" }), o);
    check("a dependency leaves out a file the system already has", has(o, "maltachain-data: left out 1 file") and has(out(&.{ "pacman", "-Qoq", "/usr/share/terminfo/x/xterm" }), "\nncurses\n"));
    check("the app runs through its chain", has(out(&.{"maltachain"}), "hello from the chain"));
    check("the virtual package went to the library that provides it", has(out(&.{ "pacman", "-Qi", "maltachain" }), "maltachain-"));
    check("the chain is installed as dependencies", has(out(&.{ "pacman", "-Qi", "maltachain-lib" }), "Installed as a dependency") and has(out(&.{ "pacman", "-Qi", "maltachain-data" }), "Installed as a dependency"));
    check("the app is installed explicitly", has(out(&.{ "pacman", "-Qi", "maltachain" }), "Explicitly installed"));
    check("list shows the app came from a .deb", has(out(&.{ "m", "list", "--source", "deb" }), "maltachain"));
    check("installing again skips it", has(out(&.{ "m", "-y", "install", "maltachain" }), "already installed"));
    _ = out(&.{ "m", "-y", "uninstall", "maltachain" });
    check("uninstall removes the chain", none(&.{ "maltachain", "maltachain-lib", "maltachain-data" }));

    say("tampered apt repos are refused");
    try copy("/srv/apt", "/srv/t1");
    try write("/srv/t1/dists/stable/main/binary-amd64/Packages", fmt("{s}Package: evil\nVersion: 9\nArchitecture: amd64\nFilename: pool/evil.deb\nSize: 1\nSHA256: 00\n\n", .{read("/srv/t1/dists/stable/main/binary-amd64/Packages")}));
    try must(null, &.{ "gzip", "-nkf", "/srv/t1/dists/stable/main/binary-amd64/Packages" });
    check("a package list changed after signing", refused("t1", "file:///srv/t1", "/srv/a.asc", &.{ "stable", "main" }, "doesn't match the checksum"));
    try copy("/srv/apt", "/srv/t2");
    try replace("/srv/t2/dists/stable/InRelease", "Origin: malta", "Origin: evil!");
    check("a changed InRelease", refused("t2", "file:///srv/t2", "/srv/a.asc", &.{ "stable", "main" }, "signature doesn't match"));
    check("a repo signed by another key", refused("t3", "file:///srv/apt", "/srv/b.asc", &.{ "stable", "main" }, "signature doesn't match"));
    try copy("/srv/apt", "/srv/t4");
    try Io.Dir.cwd().deleteFile(io, "/srv/t4/dists/stable/InRelease");
    try replace("/srv/t4/dists/stable/Release", "Origin: malta", "Origin: evil!");
    check("a changed Release with a detached signature", refused("t4", "file:///srv/t4", "/srv/a.asc", &.{ "stable", "main" }, "signature doesn't match"));
    try aptRepo("/srv/t5", "/tmp/gpg-a", "Valid-Until: Sat, 01 Jan 2000 00:00:00 UTC\n");
    check("an expired index", refused("t5", "file:///srv/t5", "/srv/a.asc", &.{ "stable", "main" }, "has expired"));
    try copy("/srv/apt", "/srv/t6");
    try write("/srv/t6/dists/stable/InRelease", fmt("{s}Package: evil\n", .{read("/srv/t6/dists/stable/InRelease")}));
    check("text added after the signed block", refused("t6", "file:///srv/t6", "/srv/a.asc", &.{ "stable", "main" }, "signature doesn't match"));
    check("a key that isn't a key", refused("t7", "file:///srv/apt", "/srv/apt/dists/stable/Release", &.{ "stable", "main" }, "isn't an OpenPGP public key"));
    try copy("/srv/apt", "/srv/detached");
    try Io.Dir.cwd().deleteFile(io, "/srv/detached/dists/stable/InRelease");
    check("Release with Release.gpg works without InRelease", has(out(&.{ "m", "-y", "repo", "add", "detached", "file:///srv/detached", "stable", "main", "--key", "/srv/a.asc" }), "3 packages"));
    _ = out(&.{ "m", "-y", "repo", "remove", "detached" });
    check("repo remove forgets it", !added("detached"));

    say("a tampered sync or package changes nothing");
    try write("/srv/apt/dists/stable/main/binary-amd64/Packages", fmt("{s}Package: evil\n", .{read("/srv/apt/dists/stable/main/binary-amd64/Packages")}));
    try must(null, &.{ "gzip", "-nkf", "/srv/apt/dists/stable/main/binary-amd64/Packages" });
    check("sync keeps the copy that matches the signed index", code(&.{ "m", "repo", "sync", "own" }) == 0);
    try must(null, &.{ "rm", home ++ "/.cache/malta/repos/own/main_binary-amd64_Packages.gz", home ++ "/.cache/malta/repos/own/stamp" });
    const sync = run(null, &.{ "m", "repo", "sync", "own" });
    check("sync refuses the changed package list", sync.code != 0 and has(sync.out, "doesn't match the checksum"));
    check("the old index still works after a refused sync", has(out(&.{ "m", "search", "maltachain-lib", "--no-aur", "--no-flatpak" }), "maltachain-lib"));
    try aptRepo("/srv/apt", "/tmp/gpg-a", far);
    check("sync takes the newly signed index", code(&.{ "m", "repo", "sync", "own" }) == 0);
    try must(null, &.{ "cp", "/srv/apt/pool/maltachain-lib_1.4-1_amd64.deb", "/srv/apt/pool/maltachain-data_2.1_all.deb" });
    try must(null, &.{ "rm", "-rf", home ++ "/.cache/malta/repos/own/pkgs" });
    const swap = run(null, &.{ "m", "-y", "install", "maltachain" });
    check("a swapped .deb stops the install", swap.code != 0 and has(swap.out, "maltachain-data doesn't match the checksum"));
    check("nothing from the chain was installed", none(&.{ "maltachain", "maltachain-lib", "maltachain-data" }));
}

fn fetchTo(url: []const u8, dest: []const u8) !void {
    try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(dest).?);
    try must(null, &.{ "curl", "-fsSL", "--retry", "3", "-o", dest, url });
}

fn rpmTamper(dir: []const u8, rpms: []const []const u8, header: bool) !void {
    try copy("/srv/msrpm", dir);
    try Io.Dir.cwd().deleteFile(io, fmt("{s}/repodata/repomd.xml.asc", .{dir}));
    const md_path = fmt("{s}/repodata/repomd.xml", .{dir});
    const md = read(md_path);
    const at = std.mem.indexOf(u8, md, "type=\"primary\"").?;
    const h = std.mem.indexOfPos(u8, md, at, "href=\"").? + 6;
    const primary = fmt("{s}/{s}", .{ dir, md[h..std.mem.indexOfScalarPos(u8, md, h, '"').?] });
    var xml = out(&.{ "gzip", "-dc", primary });
    xml = xml[1 .. xml.len - 1];
    for (rpms) |rel| {
        const p = fmt("{s}/{s}", .{ dir, rel });
        var data = try gpa.dupe(u8, read(p));
        const old = sha(data);
        const n1 = std.mem.readInt(u32, data[96 + 8 ..][0..4], .big);
        const s1 = std.mem.readInt(u32, data[96 + 12 ..][0..4], .big);
        const main_at = 96 + std.mem.alignForward(usize, 16 + 16 * n1 + s1, 8);
        const n2 = std.mem.readInt(u32, data[main_at + 8 ..][0..4], .big);
        const at_byte = if (header) main_at + 16 + 16 * n2 + 40 else data.len - 64;
        data[at_byte] ^= 0x20;
        try write(p, data);
        xml = try std.mem.replaceOwned(u8, gpa, xml, old, sha(data));
    }
    const plain = fmt("{s}/primary.xml", .{dir});
    try write(plain, xml);
    try must(null, &.{ "gzip", "-nf", plain });
    try must(null, &.{ "mv", fmt("{s}.gz", .{plain}), primary });
    const gz = read(primary);
    const sum_at = std.mem.indexOfPos(u8, md, at, "<checksum type=\"sha256\">").? + 24;
    const size_at = std.mem.indexOfPos(u8, md, at, "<size>").? + 6;
    const size_end = std.mem.indexOfScalarPos(u8, md, size_at, '<').?;
    try write(md_path, fmt("{s}{s}{s}{d}{s}", .{ md[0..sum_at], sha(gz), md[sum_at + 64 .. size_at], gz.len, md[size_end..] }));
}

fn msRpm() !void {
    say("an rpm repo copied from Microsoft");
    const src = "https://packages.microsoft.com/fedora/42/prod";
    try fetchTo(src ++ "/repodata/repomd.xml", "/srv/msrpm/repodata/repomd.xml");
    try fetchTo(src ++ "/repodata/repomd.xml.asc", "/srv/msrpm/repodata/repomd.xml.asc");
    try fetchTo(ms_key, "/srv/ms.asc");
    const md = read("/srv/msrpm/repodata/repomd.xml");
    const at = std.mem.indexOf(u8, md, "type=\"primary\"").?;
    const h = std.mem.indexOfPos(u8, md, at, "href=\"").? + 6;
    const primary = md[h..std.mem.indexOfScalarPos(u8, md, h, '"').?];
    try fetchTo(fmt("{s}/{s}", .{ src, primary }), fmt("/srv/msrpm/{s}", .{primary}));
    const xml = out(&.{ "gzip", "-dc", fmt("/srv/msrpm/{s}", .{primary}) });
    var rpms: std.ArrayList([]const u8) = .empty;
    var i: usize = 0;
    while (std.mem.indexOfPos(u8, xml, i, "href=\"Packages/j/jcd-")) |j| : (i = j + 1) {
        const rel = xml[j + 6 .. std.mem.indexOfScalarPos(u8, xml, j + 6, '"').?];
        try rpms.append(gpa, rel);
        try fetchTo(fmt("{s}/{s}", .{ src, rel }), fmt("/srv/msrpm/{s}", .{rel}));
    }
    var o = out(&.{ "m", "-y", "repo", "add", "msrpm", "file:///srv/msrpm", "--key", "/srv/ms.asc" });
    check("Microsoft's signed rpm index is accepted", has(o, "rpm repo") and has(o, "packages"));
    o = out(&.{ "m", "-y", "install", "msrpm/jcd" });
    check("jcd installed from the rpm repo", code(&.{ "pacman", "-Q", "jcd" }) == 0 and has(o, "(rpm repo)"));
    check("jcd's files are in place", has(out(&.{ "pacman", "-Ql", "jcd" }), "/usr/"));
    check("list shows it came from an .rpm", has(out(&.{ "m", "list", "--source", "rpm" }), "jcd"));
    _ = out(&.{ "m", "-y", "uninstall", "jcd" });
    check("jcd removed", code(&.{ "pacman", "-Q", "jcd" }) != 0);

    say("tampered rpm repos are refused");
    try copy("/srv/msrpm", "/srv/r1");
    try replace("/srv/r1/repodata/repomd.xml", "<revision>", "<revision>9");
    check("a changed repomd.xml", refused("r1", "file:///srv/r1", "/srv/ms.asc", &.{}, "signature doesn't match"));
    check("an rpm repo signed by another key", refused("r2", "file:///srv/msrpm", "/srv/a.asc", &.{}, "signature doesn't match"));
    try copy("/srv/msrpm", "/srv/r3");
    const p3 = fmt("/srv/r3/{s}", .{primary});
    try write(p3, fmt("{s}x", .{read(p3)}));
    check("a changed primary.xml", refused("r3", "file:///srv/r3", "/srv/ms.asc", &.{}, "doesn't match the checksum"));
    try rpmTamper("/srv/r4", rpms.items, true);
    o = out(&.{ "m", "-y", "repo", "add", "r4", "file:///srv/r4", "--key", "/srv/ms.asc" });
    check("an unsigned index is allowed with a notice", has(o, "doesn't sign its index") and added("r4") and !has(o, "signature checked"));
    var r = run(null, &.{ "m", "-y", "install", "r4/jcd" });
    check("an rpm with a changed header fails its signature", r.code != 0 and has(r.out, "package signature didn't check out") and code(&.{ "pacman", "-Q", "jcd" }) != 0);
    try rpmTamper("/srv/r5", rpms.items, false);
    _ = out(&.{ "m", "-y", "repo", "add", "r5", "file:///srv/r5", "--key", "/srv/ms.asc" });
    r = run(null, &.{ "m", "-y", "install", "r5/jcd" });
    check("an rpm with a changed payload is refused", r.code != 0 and has(r.out, "jcd") and code(&.{ "pacman", "-Q", "jcd" }) != 0);
}

fn msApt() void {
    say("Microsoft's apt repo");
    var o = out(&.{ "m", "-y", "repo", "add", "ms", "https://packages.microsoft.com/ubuntu/24.04/prod", "noble", "main", "--key", ms_key });
    check("added after the signature check", has(o, "added ms (deb repo") and has(o, "packages"));
    check("search shows moby-engine from it", has(out(&.{ "m", "search", "moby-engine", "--no-aur", "--no-flatpak" }), "moby-engine"));
    o = out(&.{ "m", "-y", "install", "moby-engine" });
    const moby = [_][]const u8{ "moby-engine", "moby-containerd", "moby-runc", "moby-tini" };
    checkLog("moby-engine pulls its chain of four from the repo", all(&moby), o);
    check("dockerd runs", has(out(&.{ "dockerd", "--version" }), "Docker version"));
    check("containerd's binaries are in place", code(&.{ "test", "-x", "/usr/bin/containerd" }) == 0 and code(&.{ "test", "-x", "/usr/bin/ctr" }) == 0);
    check("runc runs", has(out(&.{ "runc", "--version" }), "runc version"));
    check("no binary misses a shared library", !has(out(&.{ "sh", "-c", "ldd /usr/bin/dockerd /usr/bin/containerd /usr/bin/runc" }), "not found"));
    _ = out(&.{ "m", "-y", "uninstall", "moby-engine" });
    check("uninstall removes the chain", none(&moby));
}

fn distro(name: []const u8, games: []const u8, data: []const u8) void {
    say(fmt("{s}'s own repo, built in", .{name}));
    var o = out(&.{ "m", "repo", "sync", name });
    check(fmt("{s} synced with its built-in key", .{name}), has(o, fmt("synced {s} ", .{name})) and has(o, "packages") and !has(o, "signature checked"));
    if (eql(u8, name, "fedora")) check("fedora says its index is unsigned", has(o, "doesn't sign its index"));
    print("{s}\n", .{line(o, "synced ", true)});
    o = out(&.{ "m", "-y", "install", fmt("{s}/fortune-mod", .{name}), fmt("{s}/{s}", .{ name, data }) });
    checkLog(fmt("{s} fortune-mod installed with its chain", .{name}), all(&.{ "fortune-mod", data }) and has(o, " packages"), o);
    const fortune = fmt("{s}fortune", .{games});
    const f = run(null, &.{fortune});
    check(fmt("{s}'s fortune runs and prints a fortune", .{name}), f.code == 0 and std.mem.trim(u8, f.out, " \n").len > 0);
    check(fmt("{s}'s fortune misses no shared library", .{name}), !has(out(&.{ "ldd", fortune }), "not found"));
    o = out(&.{ "m", "-y", "install", fmt("{s}/sl", .{name}) });
    const sl_installed = code(&.{ "pacman", "-Q", "sl" }) == 0;
    if (eql(u8, name, "ubuntu")) {
        checkLog("ubuntu's sl is refused because Arch's libtinfo lacks NCURSES6_TINFO_6.6.current", !sl_installed and has(o, "can't install sl") and has(o, "libtinfo.so.6") and has(o, "NCURSES6_TINFO_6.6.current") and has(o, "ncurses") and has(o, "newer than Arch") and code(&.{ "pacman", "-Q", "libncurses6" }) != 0, o);
    } else {
        checkLog(fmt("{s} sl installed", .{name}), sl_installed, o);
        var mixed = false;
        for ([_][]const u8{ "debian", "ubuntu", "fedora" }) |other| mixed = mixed or (!std.mem.eql(u8, other, name) and (has(o, fmt("{s} (deb repo)", .{other})) or has(o, fmt("{s} (rpm repo)", .{other}))));
        check(fmt("{s}'s chain takes nothing from the other distros", .{name}), !mixed);
        const missed = out(&.{ "ldd", fmt("{s}sl", .{games}) });
        checkLog(fmt("{s}'s sl misses no shared library", .{name}), !has(missed, "not found"), missed);
        const started = run(null, &.{ "env", "TERM=xterm-256color", "script", "-qec", fmt("timeout 1 {s}sl", .{games}), "/dev/null" });
        checkLog(fmt("{s}'s sl starts (exit {d})", .{ name, started.code }), started.code == 124, started.out);
    }
    if (eql(u8, name, "ubuntu")) {
        _ = out(&.{ "m", "-y", "uninstall", "fortune-mod", data });
        check(fmt("{s} packages removed", .{name}), none(&.{ "fortune-mod", data }));
    } else {
        _ = out(&.{ "m", "-y", "uninstall", "fortune-mod", data, "sl" });
        check(fmt("{s} packages removed", .{name}), none(&.{ "fortune-mod", data, "sl" }));
    }
}

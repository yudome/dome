const std = @import("std");
const gv = @import("gvariant");
const Io = std.Io;
const linux = std.os.linux;
const eql = std.mem.eql;
const has = std.mem.containsAtLeast;
const print = std.debug.print;

const port = 8095;
const remote = "malta";
const repo = "/srv/repo";
const gnupg = "/srv/gpg";
const ref_user = "b";
const native_user = "c";
const fp_user = "d";
const packages = .{ "flatpak", "ostree", "gnupg", "dbus", "desktop-file-utils", "gtk-update-icon-cache", "hicolor-icon-theme", "shared-mime-info" };

var io: Io = undefined;
var gpa: std.mem.Allocator = undefined;
var env: *std.process.Environ.Map = undefined;
var passed: u32 = 0;
var failed: u32 = 0;
var log: std.ArrayList(u8) = .empty;
var log_mu: Io.Mutex = .init;
var t0: Io.Timestamp = undefined;
var key: []const u8 = "";

pub fn main(init: std.process.Init) !u8 {
    io = init.io;
    gpa = init.arena.allocator();
    env = init.environ_map;
    const args = try init.minimal.args.toSlice(gpa);
    if (args.len > 1 and eql(u8, args[1], "inside")) return inside();
    return host(args[1]);
}

fn fmt(comptime f: []const u8, args: anytype) []const u8 {
    return std.fmt.allocPrint(gpa, f, args) catch @panic("out of memory");
}

fn read(path: []const u8) []const u8 {
    return Io.Dir.cwd().readFileAlloc(io, path, gpa, .unlimited) catch "";
}

fn put(path: []const u8, data: []const u8, mode: linux.mode_t) !void {
    try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(path).?);
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = path, .data = data });
    _ = linux.chmod(try gpa.dupeSentinel(u8, path, 0), mode);
}

fn link(target: []const u8, path: []const u8) !void {
    try Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(path).?);
    try Io.Dir.cwd().symLink(io, target, path, .{});
}

const Res = struct { code: u8, out: []const u8, ms: u64 };

fn run(argv: []const []const u8) Res {
    const path = fmt("/tmp/fph-{d}.out", .{linux.getpid()});
    const f = Io.Dir.cwd().createFile(io, path, .{}) catch return .{ .code = 127, .out = "", .ms = 0 };
    defer Io.Dir.cwd().deleteFile(io, path) catch {};
    defer f.close(io);
    const start = Io.Timestamp.now(io, .awake);
    var c = std.process.spawn(io, .{ .argv = argv, .stdin = .ignore, .stdout = .{ .file = f }, .stderr = .{ .file = f } }) catch return .{ .code = 127, .out = "", .ms = 0 };
    const term = c.wait(io) catch return .{ .code = 255, .out = "", .ms = 0 };
    const ms: u64 = @intCast(@divTrunc(start.untilNow(io, .awake).toNanoseconds(), std.time.ns_per_ms));
    return .{ .code = switch (term) {
        .exited => |x| x,
        else => 255,
    }, .out = read(path), .ms = ms };
}

fn must(argv: []const []const u8) !void {
    const r = run(argv);
    if (r.code == 0) return;
    print("{s} failed:\n{s}\n", .{ try std.mem.join(gpa, " ", argv), r.out });
    return error.SetupFailed;
}

fn as(user: []const u8, argv: []const []const u8) []const []const u8 {
    const pre = [_][]const u8{ "runuser", "-u", user, "--", "env", "-i", fmt("HOME=/home/{s}", .{user}), fmt("USER={s}", .{user}), "PATH=/usr/local/bin:/usr/bin:/bin", "LANG=de_DE.UTF-8", "NO_COLOR=1", "MALTA_NO_TUI=1", "MALTA_FLATPAK_USER=1", "MALTA_FLATPAK_REMOTE=" ++ remote, "MALTA_DBPATH=/srv/pacdb", "MALTA_PACMAN_CONF=/srv/pacman.conf", fmt("MALTA_CACHE_DIR=/tmp/mt-{s}/cache", .{user}), fmt("MALTA_STATE_DIR=/tmp/mt-{s}/state", .{user}) };
    return std.mem.concat(gpa, []const u8, &.{ &pre, argv }) catch @panic("out of memory");
}

fn say(title: []const u8) void {
    print("\n\x1b[1m== {s}\x1b[0m\n", .{title});
}

fn check(name: []const u8, good: bool) void {
    if (good) passed += 1 else failed += 1;
    print("  {s} {s}\n", .{ if (good) "\x1b[32mok\x1b[0m  " else "\x1b[31mFAIL\x1b[0m", name });
}

fn host(malta: []const u8) !u8 {
    const cwd = Io.Dir.cwd();
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(gpa, &.{ "docker", "run", "--rm", "--init", "--privileged", "-v", fmt("{s}:/out/harness:ro", .{try std.process.executablePathAlloc(io, gpa)}), "-v", fmt("{s}:/out/mt:ro", .{try cwd.realPathFileAlloc(io, malta, gpa)}) });
    if (env.get("MALTA_FLATPAK_HOLD") != null) try argv.appendSlice(gpa, &.{ "-e", "MALTA_FLATPAK_HOLD=1", "--name", "malta-flatpak" });
    if (env.get("HTTPS_PROXY") orelse env.get("https_proxy")) |p| {
        try argv.appendSlice(gpa, &.{ "--network", "host", "-e", fmt("https_proxy={s}", .{p}) });
        if (env.get("SSL_CERT_FILE")) |ca| try argv.appendSlice(gpa, &.{ "-v", fmt("{s}:/ca.crt:ro", .{ca}) });
    }
    try argv.appendSlice(gpa, &.{ env.get("MALTA_FLATPAK_IMAGE") orelse "archlinux:latest", "/out/harness", "inside" });
    var c = try std.process.spawn(io, .{ .argv = argv.items });
    return switch (try c.wait(io)) {
        .exited => |x| x,
        else => 1,
    };
}

fn installPackages() !void {
    const proxy = env.get("https_proxy");
    if (exists("/usr/bin/flatpak")) return;
    const ca = exists("/ca.crt");
    if (Io.Dir.cwd().access(io, "/usr/bin/pacman", .{})) |_| {
        if (ca) try must(&.{ "cp", "/ca.crt", "/etc/ssl/certs/ca-certificates.crt" });
        try must(&(.{ "pacman", "-Sy", "--noconfirm", "--needed", "busybox" } ++ packages));
    } else |_| {
        if (proxy) |p| {
            try must(&.{ "sed", "-i", "s|http://|https://|g", "/etc/apt/sources.list.d/ubuntu.sources" });
            try put("/etc/apt/apt.conf.d/90proxy", fmt("Acquire::Retries \"5\";\nAcquire::https::Proxy \"{s}\";\n{s}", .{ p, if (ca) "Acquire::https::CaInfo \"/ca.crt\";\n" else "" }), 0o644);
        }
        try must(&.{ "apt-get", "update", "-q" });
        try must(&(.{ "env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", "-q", "--no-install-recommends", "busybox-static" } ++ packages));
    }
}

fn png(comptime w: u32, comptime h: u32) ![]const u8 {
    var raw: [h * (1 + w * 4)]u8 = undefined;
    for (0..h) |y| {
        const row = raw[y * (1 + w * 4) ..][0 .. 1 + w * 4];
        row[0] = 0;
        for (0..w) |x| @memcpy(row[1 + x * 4 ..][0..4], &[4]u8{ @intCast(x * 4), @intCast(y * 4), 0x80, 0xff });
    }
    var z: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    var buf: [std.compress.flate.max_window_len]u8 = undefined;
    var c = try std.compress.flate.Compress.init(&z.writer, &buf, .zlib, .default);
    try c.writer.writeAll(&raw);
    try c.finish();
    var o: std.ArrayList(u8) = .empty;
    try o.appendSlice(gpa, "\x89PNG\r\n\x1a\n");
    var ihdr: [13]u8 = undefined;
    std.mem.writeInt(u32, ihdr[0..4], w, .big);
    std.mem.writeInt(u32, ihdr[4..8], h, .big);
    @memcpy(ihdr[8..], &[5]u8{ 8, 6, 0, 0, 0 });
    for ([_][2][]const u8{ .{ "IHDR", &ihdr }, .{ "IDAT", z.written() }, .{ "IEND", "" } }) |ch| {
        try o.print(gpa, "{s}{s}{s}", .{ &std.mem.toBytes(std.mem.nativeToBig(u32, @intCast(ch[1].len))), ch[0], ch[1] });
        var crc = std.hash.Crc32.init();
        crc.update(ch[0]);
        crc.update(ch[1]);
        try o.appendSlice(gpa, &std.mem.toBytes(std.mem.nativeToBig(u32, crc.final())));
    }
    return o.items;
}

fn gzip(data: []const u8) ![]const u8 {
    var z: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
    var buf: [std.compress.flate.max_window_len]u8 = undefined;
    var c = try std.compress.flate.Compress.init(&z.writer, &buf, .gzip, .default);
    try c.writer.writeAll(data);
    try c.finish();
    return z.written();
}

fn export_(dir: []const u8, branch: []const u8, extra: []const []const u8) !void {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(gpa, &.{ "flatpak", "build-export", "--no-update-summary", fmt("--gpg-sign={s}", .{key}), "--gpg-homedir=" ++ gnupg });
    try argv.appendSlice(gpa, extra);
    try argv.appendSlice(gpa, &.{ repo, dir, branch });
    try must(argv.items);
}

fn buildRepo() !void {
    try Io.Dir.cwd().createDirPath(io, gnupg);
    _ = linux.chmod(gnupg, 0o700);
    try must(&.{ "gpg", "--homedir", gnupg, "--batch", "--passphrase", "", "--quick-gen-key", "Malta Test <test@malta.invalid>", "ed25519", "sign", "never" });
    const keys = run(&.{ "gpg", "--homedir", gnupg, "--list-keys", "--with-colons" }).out;
    const fpr = std.mem.indexOf(u8, keys, "\nfpr:::::::::").? + "\nfpr:::::::::".len;
    key = keys[fpr .. fpr + 40];
    try must(&.{ "sh", "-c", "gpg --homedir " ++ gnupg ++ " --export > /srv/key.gpg" });

    const rt = "/srv/build/platform";
    try put(rt ++ "/metadata", "[Runtime]\nname=org.malta.Platform\nruntime=org.malta.Platform/x86_64/1\nsdk=org.malta.Platform/x86_64/1\n", 0o644);
    try Io.Dir.cwd().createDirPath(io, rt ++ "/files");
    const bb = std.mem.trim(u8, run(&.{ "sh", "-c", "command -v busybox" }).out, "\n");
    try must(&.{ "install", "-D", "-m", "755", bb, rt ++ "/usr/bin/busybox" });
    var libs = std.mem.tokenizeAny(u8, run(&.{ "ldd", bb }).out, " \t\n");
    while (libs.next()) |l| if (l[0] == '/') try must(&.{ "install", "-D", "-m", "755", l, fmt(rt ++ "/usr/{s}", .{if (has(u8, l, 1, "ld-linux")) "lib64/ld-linux-x86-64.so.2" else fmt("lib/{s}", .{std.fs.path.basename(l)})}) });
    inline for (.{ "sh", "echo", "cat", "ls", "id", "env", "stat" }) |c| try link("busybox", rt ++ "/usr/bin/" ++ c);
    try put(rt ++ "/usr/etc/os-release", "NAME=Malta Test Platform\nID=org.malta.Platform\nVERSION_ID=1\n", 0o644);
    try export_(rt, "1", &.{"--runtime"});

    const app = "/srv/build/hello";
    const f = app ++ "/files";
    const e = app ++ "/export/share";
    try put(app ++ "/metadata", "[Application]\nname=org.malta.Hello\nruntime=org.malta.Platform/x86_64/1\nsdk=org.malta.Platform/x86_64/1\ncommand=hello\n\n[Context]\nshared=network;\nsockets=wayland;\nfilesystems=xdg-download;\n\n[Session Bus Policy]\norg.malta.Other=talk\n", 0o644);
    try put(f ++ "/bin/hello", "#!/bin/sh\necho \"hello from the sandbox $(id -u) $*\"\n", 0o755);
    try link("hello", f ++ "/bin/hello-link");
    try put(f ++ "/share/hello/private", "secret\n", 0o600);
    try put(f ++ "/share/hello/setuid", "odd\n", 0o4751);
    try put(f ++ "/share/hello/readonly", "ro\n", 0o444);
    try put(f ++ "/share/hello/group-write", "gw\n", 0o664);
    try put(f ++ "/share/hello/same-a", "same content\n", 0o644);
    try put(f ++ "/share/hello/same-b", "same content\n", 0o644);
    try put(f ++ "/share/hello/empty", "", 0o644);
    try Io.Dir.cwd().createDirPath(io, f ++ "/share/hello/emptydir");
    _ = linux.chmod(f ++ "/share/hello/emptydir", 0o700);
    const big = try gpa.alloc(u8, 3 << 20);
    var prng = std.Random.DefaultPrng.init(42);
    prng.random().bytes(big);
    try put(f ++ "/share/hello/big.bin", big, 0o644);
    const desktop = "[Desktop Entry]\nType=Application\nName=Hello\nName[de]=Hallo\nComment=Says hello\nExec=hello --flag %U\nTryExec=hello\nIcon=org.malta.Hello\nCategories=Utility;\nMimeType=application/x-malta-hello;\nActions=new;\nDBusActivatable=false\nX-Custom-Key=kept\n\n[Desktop Action new]\nName=New Hello\nExec=/app/bin/hello --new\n";
    try put(f ++ "/share/applications/org.malta.Hello.desktop", desktop, 0o644);
    try put(f ++ "/share/icons/hicolor/64x64/apps/org.malta.Hello.png", try png(64, 64), 0o644);
    try put(f ++ "/share/icons/hicolor/scalable/apps/org.malta.Hello.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"><rect width=\"16\" height=\"16\" fill=\"red\"/></svg>\n", 0o644);
    try put(f ++ "/share/metainfo/org.malta.Hello.metainfo.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<component type=\"desktop-application\">\n  <id>org.malta.Hello</id>\n  <name>Hello</name>\n  <summary>Says hello</summary>\n  <metadata_license>CC0-1.0</metadata_license>\n  <project_license>MIT</project_license>\n  <launchable type=\"desktop-id\">org.malta.Hello.desktop</launchable>\n  <releases><release version=\"1.2.3\" date=\"2026-11-01\"/></releases>\n  <content_rating type=\"oars-1.1\"><content_attribute id=\"violence-cartoon\">mild</content_attribute></content_rating>\n</component>\n", 0o644);
    try put(f ++ "/share/dbus-1/services/org.malta.Hello.service", "[D-BUS Service]\nName=org.malta.Hello\nExec=/app/bin/hello --dbus\n", 0o644);
    try put(f ++ "/share/mime/packages/org.malta.Hello.xml", "<?xml version=\"1.0\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n  <mime-type type=\"application/x-malta-hello\">\n    <comment>Hello file</comment>\n    <glob pattern=\"*.mhello\"/>\n    <glob pattern=\"*.mhello2\" weight=\"90\"/>\n    <magic priority=\"80\"><match type=\"string\" offset=\"0\" value=\"MHELLO\"/></magic>\n  </mime-type>\n</mime-info>\n", 0o644);
    try put(f ++ "/share/app-info/xmls/org.malta.Hello.xml.gz", try gzip("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<components version=\"0.8\" origin=\"flatpak\">\n  <component type=\"desktop\">\n    <id>org.malta.Hello</id>\n    <name>Hello</name>\n    <summary>Says hello</summary>\n    <project_license>MIT</project_license>\n    <releases>\n      <release timestamp=\"1793491200\" version=\"1.2.3\"/>\n    </releases>\n    <content_rating type=\"oars-1.1\">\n      <content_attribute id=\"violence-cartoon\">mild</content_attribute>\n    </content_rating>\n    <icon type=\"cached\" height=\"64\" width=\"64\">org.malta.Hello.png</icon>\n    <bundle type=\"flatpak\" runtime=\"org.malta.Platform/x86_64/1\" sdk=\"org.malta.Platform/x86_64/1\">app/org.malta.Hello/x86_64/stable</bundle>\n  </component>\n</components>\n"), 0o644);
    try put(f ++ "/share/app-info/icons/flatpak/64x64/org.malta.Hello.png", try png(64, 64), 0o644);
    try must(&.{ "flatpak", "build-finish", app });
    try put(e ++ "/applications/org.malta.Hello.Extra.desktop", "[Desktop Entry]\nType=Application\nName=Hello Extra\nExec=hello --extra\nIcon=org.malta.Hello\n", 0o644);
    try put(e ++ "/icons/hicolor/128x128/apps/org.malta.Hello.png", try png(64, 64), 0o644);
    try export_(app, "stable", &.{});

    const two = "/srv/build/two";
    const loc = "/srv/build/two-locale";
    try put(two ++ "/metadata", "[Application]\nname=org.malta.Two\nruntime=org.malta.Platform/x86_64/1\nsdk=org.malta.Platform/x86_64/1\ncommand=two\n\n[Extension org.malta.Two.Locale]\ndirectory=share/runtime/locale\nautodelete=true\nlocale-subset=true\n", 0o644);
    try put(two ++ "/files/bin/two", "#!/bin/sh\ncat /app/share/locale/*/LC_MESSAGES/two.mo\n", 0o755);
    try Io.Dir.cwd().createDirPath(io, two ++ "/files/share/runtime/locale");
    try put(loc ++ "/metadata", "[Runtime]\nname=org.malta.Two.Locale\n\n[ExtensionOf]\nref=app/org.malta.Two/x86_64/stable\n", 0o644);
    inline for (.{ "de", "en", "fr" }) |l| {
        try put(loc ++ "/files/" ++ l ++ "/share/" ++ l ++ "/LC_MESSAGES/two.mo", "msg " ++ l ++ "\n", 0o644);
        try link("../../share/runtime/locale/" ++ l ++ "/share/" ++ l, two ++ "/files/share/locale/" ++ l);
    }
    try must(&.{ "flatpak", "build-finish", two });
    try export_(two, "stable", &.{});
    try export_(loc, "stable", &.{ "--runtime", "--files=files" });
    try must(&.{ "flatpak", "build-update-repo", fmt("--gpg-sign={s}", .{key}), "--gpg-homedir=" ++ gnupg, "--generate-static-deltas", "--title=Malta Test", repo });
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
    var wb: [65536]u8 = undefined;
    var r = s.reader(io, &rb);
    var w = s.writer(io, &wb);
    var http = std.http.Server.init(&r.interface, &w.interface);
    while (true) {
        var req = http.receiveHead() catch return;
        var notes: std.ArrayList(u8) = .empty;
        var inm: []const u8 = "";
        var ims: []const u8 = "";
        var it = req.iterateHeaders();
        while (it.next()) |h| {
            if (std.ascii.eqlIgnoreCase(h.name, "if-none-match")) inm = h.value;
            if (std.ascii.eqlIgnoreCase(h.name, "if-modified-since")) ims = h.value;
            if (std.ascii.eqlIgnoreCase(h.name, "user-agent")) notes.print(gpa, " ua=\"{s}\"", .{h.value}) catch {};
            if (std.ascii.eqlIgnoreCase(h.name, "range") or std.ascii.eqlIgnoreCase(h.name, "if-none-match") or std.ascii.eqlIgnoreCase(h.name, "if-modified-since")) notes.print(gpa, " {s}={s}", .{ h.name, h.value }) catch {};
        }
        const target = req.head.target;
        const clean = target[0 .. std.mem.indexOfScalar(u8, target, '?') orelse target.len];
        const path = if (std.mem.startsWith(u8, clean, "/bad-")) fmt("/srv{s}", .{clean}) else fmt("{s}{s}", .{ repo, clean });
        var stx: linux.Statx = undefined;
        const found = !has(u8, path, 1, "..") and linux.statx(linux.AT.FDCWD, gpa.dupeSentinel(u8, path, 0) catch return, 0, .BASIC_STATS, &stx) == 0 and stx.mode & linux.S.IFMT == linux.S.IFREG;
        const etag = fmt("\"{x}-{x}\"", .{ stx.size, stx.mtime.sec });
        const lm = httpDate(if (found) stx.mtime.sec else 0);
        const fresh = found and ((inm.len > 0 and eql(u8, inm, etag)) or (inm.len == 0 and eql(u8, ims, lm)));
        const body = if (found and !fresh) read(path) else "";
        const status: std.http.Status = if (!found) .not_found else if (fresh) .not_modified else .ok;
        const ms = @divTrunc(t0.untilNow(io, .awake).toNanoseconds(), std.time.ns_per_ms);
        log_mu.lockUncancelable(io);
        const start = log.items.len;
        log.print(gpa, "  {d:>6}ms {s} {s} {d} {d}B{s}\n", .{ ms, @tagName(req.head.method), target, @backingInt(status), body.len, notes.items }) catch {};
        if (env.get("MALTA_FLATPAK_HOLD") != null) print("{s}", .{log.items[start..]});
        log_mu.unlock(io);
        req.respond(body, .{ .status = status, .extra_headers = if (found) &.{ .{ .name = "etag", .value = etag }, .{ .name = "last-modified", .value = lm } } else &.{} }) catch return;
    }
}

fn httpDate(sec: i64) []const u8 {
    const es: std.time.epoch.EpochSeconds = .{ .secs = @intCast(sec) };
    const day = es.getEpochDay();
    const yd = day.calculateYearDay();
    const md = yd.calculateMonthDay();
    const ds = es.getDaySeconds();
    const wd = [_][]const u8{ "Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed" };
    const mo = [_][]const u8{ "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" };
    return fmt("{s}, {d:0>2} {s} {d} {d:0>2}:{d:0>2}:{d:0>2} GMT", .{ wd[day.day % 7], md.day_index + 1, mo[md.month.numeric() - 1], yd.year, ds.getHoursIntoDay(), ds.getMinutesIntoHour(), ds.getSecondsIntoMinute() });
}

fn step(title: []const u8, user: []const u8, argv: []const []const u8) Res {
    log_mu.lockUncancelable(io);
    log.clearRetainingCapacity();
    log_mu.unlock(io);
    t0 = Io.Timestamp.now(io, .awake);
    const r = run(as(user, argv));
    say(fmt("{s} ({d} ms, exit {d})", .{ title, r.ms, r.code }));
    print("  $ {s}\n{s}", .{ join(argv), log.items });
    if (r.code != 0) print("{s}\n", .{r.out});
    return r;
}

fn join(argv: []const []const u8) []const u8 {
    return std.mem.join(gpa, " ", argv) catch "";
}

fn lessThan(_: void, a: []const u8, b: []const u8) bool {
    return std.mem.lessThan(u8, a, b);
}

fn snapshot(user: []const u8) ![]const []const u8 {
    const home = fmt("/home/{s}", .{user});
    const uid = try std.fmt.parseInt(u32, std.mem.trim(u8, run(&.{ "id", "-u", user }).out, "\n"), 10);
    var dir = try Io.Dir.openDirAbsolute(io, home, .{ .iterate = true });
    defer dir.close(io);
    var walker = try dir.walk(gpa);
    var paths: std.ArrayList([]const u8) = .empty;
    while (try walker.next(io)) |e| try paths.append(gpa, try gpa.dupe(u8, e.path));
    std.mem.sort([]const u8, paths.items, {}, lessThan);
    var first: std.AutoHashMap(u64, []const u8) = .init(gpa);
    var lines: std.ArrayList([]const u8) = .empty;
    for (paths.items) |p| {
        const abs = try gpa.dupeSentinel(u8, fmt("{s}/{s}", .{ home, p }), 0);
        var st: linux.Statx = undefined;
        if (linux.statx(linux.AT.FDCWD, abs, 0x100, .BASIC_STATS, &st) != 0) continue;
        var l: std.ArrayList(u8) = .empty;
        const kind: u8 = switch (st.mode & linux.S.IFMT) {
            linux.S.IFDIR => 'd',
            linux.S.IFLNK => 'l',
            linux.S.IFREG => 'f',
            else => '?',
        };
        try l.print(gpa, "{s} {c} {o:0>4} {s}", .{ normalise(p), kind, st.mode & 0o7777, if (st.uid == uid and st.gid == uid) "user" else fmt("{d}:{d}", .{ st.uid, st.gid }) });
        if (kind == 'f') {
            const data = std.mem.replaceOwned(u8, gpa, read(abs), home, "~") catch "";
            var sum: [32]u8 = undefined;
            std.crypto.hash.sha2.Sha256.hash(data, &sum, .{});
            try l.print(gpa, " {d} {x}", .{ st.size, sum });
            if (st.nlink > 1) {
                const g = try first.getOrPut(st.ino);
                if (!g.found_existing) g.value_ptr.* = normalise(p);
                try l.print(gpa, " nlink={d}{s}", .{ st.nlink, if (g.found_existing) fmt(" =={s}", .{g.value_ptr.*}) else "" });
            }
        }
        if (st.mtime.sec == 0 and kind != 'l') try l.appendSlice(gpa, " mtime=0");
        if (kind == 'l') {
            var buf: [4096]u8 = undefined;
            const n = linux.readlink(abs, &buf, buf.len);
            try l.print(gpa, " -> {s}", .{normalise(std.mem.replaceOwned(u8, gpa, buf[0..n], home, "~") catch "")});
        }
        var names: [4096]u8 = undefined;
        const nl = linux.llistxattr(abs, &names, names.len);
        if (nl > 0 and nl < names.len) {
            var it = std.mem.tokenizeScalar(u8, names[0..nl], 0);
            while (it.next()) |name| {
                var val: [256]u8 = undefined;
                const vl = linux.lgetxattr(abs, try gpa.dupeSentinel(u8, name, 0), &val, val.len);
                try l.print(gpa, " xattr:{s}={x}", .{ name, if (vl <= val.len) val[0..vl] else "" });
            }
        }
        try lines.append(gpa, l.items);
    }
    return lines.items;
}

fn normalise(p: []const u8) []const u8 {
    var o: std.ArrayList(u8) = .empty;
    var it = std.mem.splitScalar(u8, p, '/');
    var i: usize = 0;
    while (it.next()) |part| : (i += 1) {
        if (i > 0) o.append(gpa, '/') catch {};
        const dash = std.mem.lastIndexOfScalar(u8, part, '-') orelse 0;
        const volatile_tmp = (std.mem.startsWith(u8, part, "flatpak-") or std.mem.startsWith(u8, part, "ostree-") or std.mem.startsWith(u8, part, "tmp")) and part.len - dash == 7;
        o.appendSlice(gpa, if (volatile_tmp) fmt("{s}-XXXXXX", .{part[0..dash]}) else part) catch {};
    }
    return o.items;
}

fn dump(lines: []const []const u8) void {
    for (lines) |l| print("    {s}\n", .{l});
}

fn diff(a: []const []const u8, b: []const []const u8) bool {
    var i: usize = 0;
    var j: usize = 0;
    var same = true;
    while (i < a.len or j < b.len) {
        if (j == b.len or (i < a.len and std.mem.lessThan(u8, a[i], b[j]))) {
            print("    \x1b[31m- {s}\x1b[0m\n", .{a[i]});
            i += 1;
            same = false;
        } else if (i == a.len or std.mem.lessThan(u8, b[j], a[i])) {
            print("    \x1b[32m+ {s}\x1b[0m\n", .{b[j]});
            j += 1;
            same = false;
        } else {
            i += 1;
            j += 1;
        }
    }
    return same;
}

fn noDeploy(lines: []const []const u8) []const []const u8 {
    var o: std.ArrayList([]const u8) = .empty;
    for (lines) |l| if (!std.mem.startsWith(u8, l, ".cache/.flatpak/") and (!has(u8, l, 1, "/deploy f ") or has(u8, l, 1, "/files/"))) o.append(gpa, l) catch {};
    return o.items;
}

fn sameDeploy(what: []const u8, want: []const u8, got: []const u8) void {
    var order = true;
    const same = cmpDeploy(want, got, &order) catch false;
    check(fmt("{s} deploy file decodes to the same values as flatpak's", .{what}), same);
    print("        dict order {s}\n", .{if (order) "matches" else "differs"});
}

fn cmpDeploy(want: []const u8, got: []const u8, order: *bool) !bool {
    const w: gv.Value = .{ .type = "(ssasta{sv})", .data = want };
    const g: gv.Value = .{ .type = "(ssasta{sv})", .data = got };
    for (0..4) |i| if (!eql(u8, (try w.child(i)).data, (try g.child(i)).data)) return false;
    const wd = try w.child(4);
    const gd = try g.child(4);
    if (try wd.len() != try gd.len()) return false;
    for (0..try wd.len()) |i| {
        const k = try (try (try wd.child(i)).child(0)).get([]const u8);
        const v = try (try (try wd.child(i)).child(1)).child(0);
        const x = (try gd.lookup(k)) orelse return false;
        if (!eql(u8, v.type, x.type) or !eql(u8, v.data, x.data)) return false;
        order.* = order.* and eql(u8, k, try (try (try gd.child(i)).child(0)).get([]const u8));
    }
    return true;
}

fn exists(path: []const u8) bool {
    return if (Io.Dir.cwd().access(io, path, .{})) |_| true else |_| false;
}

fn inside() !u8 {
    say("setting up the container");
    try installPackages();
    print("  {s}", .{run(&.{ "flatpak", "--version" }).out});
    try Io.Dir.cwd().createDirPath(io, "/run/dbus");
    try must(&.{ "dbus-daemon", "--system", "--fork" });
    try must(&.{ "useradd", "-m", ref_user });
    try must(&.{ "useradd", "-m", native_user });
    try must(&.{ "useradd", "-m", fp_user });
    try Io.Dir.cwd().createDirPath(io, "/srv/pacdb/local");
    try put("/srv/pacman.conf", "[options]\n", 0o644);
    try must(&.{ "install", "-m", "755", "/out/mt", "/usr/local/bin/mt" });
    try buildRepo();
    const addr = try Io.net.IpAddress.parse("127.0.0.1", port);
    if (addr.connect(io, .{ .mode = .stream })) |c| {
        c.close(io);
        return error.PortInUse;
    } else |_| {}
    const server = try gpa.create(Io.net.Server);
    server.* = try addr.listen(io, .{ .reuse_address = true });
    (try std.Thread.spawn(.{}, serve, .{server})).detach();

    const b = ref_user;
    const hb = "/home/" ++ b ++ "/.local/share/flatpak";
    const add = [_][]const u8{ "flatpak", "remote-add", "--user", "--gpg-import=/srv/key.gpg", remote, fmt("http://127.0.0.1:{d}/", .{port}) };
    const install = [_][]const u8{ "flatpak", "install", "--user", "-y", "--noninteractive", remote };
    var snap = try snapshot(b);
    check("remote-add", step("remote-add", b, &add).code == 0);
    var prev = snap;
    snap = try snapshot(b);
    _ = diff(prev, snap);

    var r = step("install org.malta.Hello (runtime missing)", b, &(install ++ .{"org.malta.Hello"}));
    check("flatpak installs Hello and its runtime", r.code == 0 and exists(hb ++ "/app/org.malta.Hello/current/active/files/bin/hello") and exists(hb ++ "/runtime/org.malta.Platform/x86_64/1/active/files/bin/busybox"));
    const reference = try snapshot(b);
    print("  manifest of /home/{s} after flatpak install:\n", .{b});
    dump(reference);
    check("desktop file exported and rewritten", has(u8, read(hb ++ "/exports/share/applications/org.malta.Hello.desktop"), 1, "Exec=/usr/bin/flatpak run"));
    r = run(as(b, &.{ "flatpak", "run", "org.malta.Hello", "x" }));
    check("flatpak run Hello runs a shell in the sandbox", has(u8, r.out, 1, "hello from the sandbox"));
    if (r.code != 0) print("{s}\n", .{r.out});

    prev = try snapshot(b);
    r = step("install org.malta.Two (runtime installed, .Locale related ref)", b, &(install ++ .{"org.malta.Two"}));
    check("Two and its Locale extension installed", r.code == 0 and exists(hb ++ "/runtime/org.malta.Two.Locale/x86_64/stable/active/files"));
    snap = try snapshot(b);
    _ = diff(prev, snap);
    check("Two reads its de locale", has(u8, run(as(b, &.{ "flatpak", "run", "org.malta.Two" })).out, 1, "msg de"));

    prev = try snapshot(b);
    r = step("uninstall org.malta.Hello", b, &.{ "flatpak", "uninstall", "--user", "-y", "--noninteractive", "org.malta.Hello" });
    check("Hello uninstalled", r.code == 0 and !exists(hb ++ "/app/org.malta.Hello"));
    snap = try snapshot(b);
    _ = diff(prev, snap);

    prev = snap;
    r = step("reinstall org.malta.Hello after uninstall", b, &(install ++ .{"org.malta.Hello"}));
    check("Hello reinstalled", r.code == 0 and exists(hb ++ "/app/org.malta.Hello/current/active/files/bin/hello"));
    snap = try snapshot(b);
    _ = diff(prev, snap);

    _ = step("uninstall org.malta.Two", b, &.{ "flatpak", "uninstall", "--user", "-y", "--noninteractive", "org.malta.Two" });
    r = step("pull org.malta.Two without deploying", b, &(install ++ .{ "--no-deploy", "org.malta.Two" }));
    prev = try snapshot(b);
    r = step("install org.malta.Two with objects already local", b, &(install ++ .{"org.malta.Two"}));
    check("install from local objects fetches only commitmeta and the delta index", r.code == 0 and !has(u8, log.items, 1, ".filez ") and !has(u8, log.items, 1, ".dirtree ") and !has(u8, log.items, 1, "/deltas/"));
    snap = try snapshot(b);
    _ = diff(prev, snap);

    prev = snap;
    r = step("uninstall everything", b, &.{ "flatpak", "uninstall", "--user", "-y", "--noninteractive", "--all" });
    check("nothing left deployed", r.code == 0 and !exists(hb ++ "/app/org.malta.Two") and !exists(hb ++ "/runtime/org.malta.Platform"));
    snap = try snapshot(b);
    _ = diff(prev, snap);

    prev = snap;
    r = step("update appstream", b, &.{ "flatpak", "update", "--user", "--appstream", remote });
    check("appstream2 checked out", r.code == 0 and exists(hb ++ "/appstream/" ++ remote ++ "/x86_64/active/appstream.xml.gz"));
    snap = try snapshot(b);
    _ = diff(prev, snap);

    say("mt install --flatpak compared with flatpak install");
    const mt = [_][]const u8{ "mt", "-v", "-y", "install", "--flatpak" };
    const runtime = install ++ .{"runtime/org.malta.Platform/x86_64/1"};
    {
        const c = native_user;
        const d = fp_user;
        const hc = "/home/" ++ c ++ "/.local/share/flatpak";
        const hd = "/home/" ++ d ++ "/.local/share/flatpak";
        for ([_][]const u8{ c, d }) |u| {
            check(fmt("remote-add for {s}", .{u}), step("remote-add", u, &add).code == 0);
            check(fmt("flatpak installs the runtime for {s}", .{u}), step("flatpak install the runtime", u, &runtime).code == 0);
        }
        var times: [2][2]u64 = undefined;
        inline for (.{ "org.malta.Hello", "org.malta.Two" }, 0..) |app, i| {
            const fr = step("flatpak install " ++ app, d, &(install ++ .{app}));
            check("flatpak installs " ++ app, fr.code == 0);
            const before = try snapshot(c);
            const dr = run(as(c, &.{ "mt", "--dry-run", "-y", "install", "--flatpak", app }));
            check("mt --dry-run says what it would deploy for " ++ app ++ " and writes nothing", dr.code == 0 and has(u8, dr.out, 1, "would pull and deploy app/" ++ app) and diff(before, try snapshot(c)));
            check("mt's plan shows " ++ app ++ "'s download size from the summary", has(u8, dr.out, 1, app ++ "  ") and (has(u8, dr.out, 1, " KB") or has(u8, dr.out, 1, " MB")) and has(u8, dr.out, 1, "Flathub"));
            const mr = step("mt install --flatpak " ++ app, c, &(mt ++ .{app}));
            check("mt installs " ++ app ++ " without the flatpak CLI", mr.code == 0 and has(u8, mr.out, 1, "without the flatpak CLI") and !has(u8, mr.out, 1, "$ flatpak"));
            if (mr.code != 0 or has(u8, mr.out, 1, "$ flatpak")) print("{s}\n", .{mr.out});
            const again = run(as(c, &(mt ++ .{app})));
            check("mt skips " ++ app ++ " once it's installed", again.code == 0 and has(u8, again.out, 1, "already installed") and !has(u8, again.out, 1, "$ flatpak"));
            print("  diff flatpak -> mt (deploy files compared below):\n", .{});
            check("mt leaves the same files as flatpak for " ++ app, diff(noDeploy(try snapshot(d)), noDeploy(try snapshot(c))));
            times[i] = .{ mr.ms, fr.ms };
        }
        sameDeploy("Hello", read(hd ++ "/app/org.malta.Hello/current/active/deploy"), read(hc ++ "/app/org.malta.Hello/current/active/deploy"));
        sameDeploy("Two", read(hd ++ "/app/org.malta.Two/current/active/deploy"), read(hc ++ "/app/org.malta.Two/current/active/deploy"));
        sameDeploy("Two.Locale", read(hd ++ "/runtime/org.malta.Two.Locale/x86_64/stable/active/deploy"), read(hc ++ "/runtime/org.malta.Two.Locale/x86_64/stable/active/deploy"));
        check("ostree fsck passes after mt install", run(as(c, &.{ "ostree", "fsck", "--repo=" ++ hc ++ "/repo" })).code == 0);
        check("flatpak list sees the mt installs", has(u8, run(as(c, &.{ "flatpak", "list", "--user", "--columns=application" })).out, 1, "org.malta.Hello\norg.malta.Platform\norg.malta.Two"));
        r = run(as(c, &.{ "flatpak", "info", "--user", "org.malta.Hello" }));
        check("flatpak info reads the deploy", r.code == 0 and has(u8, r.out, 1, "Version: 1.2.3") and has(u8, r.out, 1, "Runtime: org.malta.Platform/x86_64/1"));
        check("flatpak run Hello works", has(u8, run(as(c, &.{ "flatpak", "run", "org.malta.Hello", "x" })).out, 1, "hello from the sandbox"));
        check("flatpak run Two reads its de locale", has(u8, run(as(c, &.{ "flatpak", "run", "org.malta.Two" })).out, 1, "msg de"));
        r = run(as(c, &.{ "flatpak", "update", "--user", "-y", "--noninteractive" }));
        check("flatpak update finds nothing to do", r.code == 0 and has(u8, r.out, 1, "Nothing to do"));
        r = step("uninstall everything installed by mt", c, &.{ "flatpak", "uninstall", "--user", "-y", "--noninteractive", "--all" });
        check("flatpak uninstall removes it cleanly", r.code == 0 and !exists(hc ++ "/app/org.malta.Hello") and !exists(hc ++ "/runtime/org.malta.Two.Locale") and !exists(hc ++ "/exports/bin/org.malta.Hello") and run(as(c, &.{ "flatpak", "list", "--user" })).out.len == 0);
        print("  wall time: Hello mt {d} ms vs flatpak {d} ms; Two+Locale mt {d} ms vs flatpak {d} ms\n", .{ times[0][0], times[0][1], times[1][0], times[1][1] });
    }

    say("mt install --flatpak falls back to flatpak when the runtime is missing");
    {
        const u = "fb";
        const h = "/home/" ++ u ++ "/.local/share/flatpak";
        try must(&.{ "useradd", "-m", u });
        try must(as(u, &add));
        r = run(as(u, &.{ "mt", "--dry-run", "-y", "install", "--flatpak", "org.malta.Hello" }));
        check("mt's plan lists the missing runtime with its size", has(u8, r.out, 1, "org.malta.Platform  1") and (has(u8, r.out, 1, " KB") or has(u8, r.out, 1, " MB")));
        r = step("mt install --flatpak org.malta.Hello", u, &(mt ++ .{"org.malta.Hello"}));
        check("mt hands the install to flatpak", r.code == 0 and has(u8, r.out, 1, "$ flatpak install"));
        check("flatpak installed Hello and its runtime", exists(h ++ "/app/org.malta.Hello/current/active/files/bin/hello") and exists(h ++ "/runtime/org.malta.Platform/x86_64/1/active/files/bin/busybox"));
        check("flatpak run Hello works", has(u8, run(as(u, &.{ "flatpak", "run", "org.malta.Hello", "x" })).out, 1, "hello from the sandbox"));
    }

    say("tampered data makes mt fail without installing anything");
    {
        try must(&.{ "cp", "-a", repo, "/srv/bad-object" });
        try must(&.{ "cp", "-a", repo, "/srv/bad-sig" });
        const big = std.mem.trim(u8, run(&.{ "sh", "-c", "ls -S /srv/bad-object/objects/*/*.filez | head -1" }).out, "\n");
        const z = read(big);
        const hl = std.mem.readInt(u32, z[0..4], .big);
        var w: Io.Writer.Allocating = try .initCapacity(gpa, 4096);
        try w.writer.writeAll(z[0 .. 8 + hl]);
        var buf: [std.compress.flate.max_window_len]u8 = undefined;
        var comp = try std.compress.flate.Compress.init(&w.writer, &buf, .raw, .default);
        try comp.writer.splatByteAll(0, std.mem.readInt(u64, z[8..16], .big));
        try comp.finish();
        try put(big, w.written(), 0o644);
        const commit = std.mem.trim(u8, read("/srv/bad-sig/refs/heads/app/org.malta.Hello/x86_64/stable"), "\n");
        const meta = fmt("/srv/bad-sig/objects/{s}/{s}.commitmeta", .{ commit[0..2], commit[2..] });
        const m = @constCast(read(meta));
        m[0x10 + 100] ^= 0xff;
        try put(meta, m, 0o644);
        inline for (.{ .{ "bo", "bad-object", "checksum" }, .{ "bs", "bad-sig", "signature" } }) |t| {
            const u = t[0];
            const h = "/home/" ++ u ++ "/.local/share/flatpak";
            try must(&.{ "useradd", "-m", u });
            try must(as(u, &add));
            try must(as(u, &runtime));
            try must(as(u, &.{ "sed", "-i", fmt("s|^url=.*|url=http://127.0.0.1:{d}/{s}/|", .{ port, t[1] }), h ++ "/repo/config" }));
            r = step("mt install --flatpak org.malta.Hello from " ++ t[1], u, &(mt ++ .{"org.malta.Hello"}));
            check("mt fails on a bad " ++ t[2] ++ " without handing over to flatpak", r.code != 0 and has(u8, r.out, 1, "couldn't install") and !has(u8, r.out, 1, "$ flatpak"));
            check("nothing of Hello is installed after a bad " ++ t[2], !exists(h ++ "/app/org.malta.Hello") and !exists(h ++ "/exports/bin/org.malta.Hello") and !exists(h ++ "/repo/refs/heads/deploy/app"));
        }
    }

    say("mt install --flatpak falls back to flatpak when the runtime is outdated");
    {
        const u = "fo";
        const h = "/home/" ++ u ++ "/.local/share/flatpak";
        try must(&.{ "useradd", "-m", u });
        try must(as(u, &add));
        try must(as(u, &runtime));
        try put("/srv/build/platform/usr/etc/v2", "v2\n", 0o644);
        try export_("/srv/build/platform", "1", &.{"--runtime"});
        try must(&.{ "flatpak", "build-update-repo", fmt("--gpg-sign={s}", .{key}), "--gpg-homedir=" ++ gnupg, "--generate-static-deltas", "--title=Malta Test", repo });
        r = step("mt install --flatpak org.malta.Hello", u, &(mt ++ .{"org.malta.Hello"}));
        check("mt hands the install to flatpak", r.code == 0 and has(u8, r.out, 1, "$ flatpak install"));
        check("flatpak installed Hello", exists(h ++ "/app/org.malta.Hello/current/active/files/bin/hello"));
        check("flatpak updated the runtime too", exists(h ++ "/runtime/org.malta.Platform/x86_64/1/active/files/etc/v2"));
        check("flatpak run Hello works", has(u8, run(as(u, &.{ "flatpak", "run", "org.malta.Hello", "x" })).out, 1, "hello from the sandbox"));
    }

    print("\n\x1b[1m{d} passed, {d} failed\x1b[0m\n", .{ passed, failed });
    if (env.get("MALTA_FLATPAK_HOLD") != null) {
        print("holding: docker exec -it malta-flatpak bash (repo {s}, server http://127.0.0.1:{d}/)\n", .{ repo, port });
        while (true) try io.sleep(.fromSeconds(3600), .awake);
    }
    return @intFromBool(failed > 0);
}

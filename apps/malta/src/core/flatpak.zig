const std = @import("std");
const builtin = @import("builtin");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const Ctx = @import("../ctx.zig").Ctx;
const runCapture = @import("../ctx.zig").runCapture;
const exitCode = @import("../ctx.zig").exitCode;
const alpmdb = @import("alpmdb.zig");
const unpack = @import("unpack.zig");
const ostree = @import("ostree.zig");
const fpdeploy = @import("fpdeploy.zig");
const gv = @import("gvariant.zig");
const ui = @import("../ui/mod.zig");
const Kf = fpdeploy.Kf;
const eql = std.mem.eql;
const startsWith = std.mem.startsWith;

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

pub fn updates(ctx: *const Ctx) ![]App {
    if (ctx.dry_run or !available(ctx)) return &.{};
    const r = ctx.capture(&.{ "flatpak", "remote-ls", "--updates", "--app", "--columns=application" }, null) catch return &.{};
    if (r.code != 0) return &.{};
    const apps = try parseColumns(ctx.arena, r.stdout, false);
    savePending(ctx, apps);
    return apps;
}

fn pendingPath(ctx: *const Ctx) ![]const u8 {
    return ctx.path("{s}/flatpak.pending", .{ctx.cache_dir});
}

pub fn pendingUpdates(ctx: *const Ctx) []const App {
    const text = Io.Dir.cwd().readFileAlloc(ctx.io, pendingPath(ctx) catch return &.{}, ctx.arena, .limited(1 << 20)) catch return &.{};
    return parsePending(ctx.arena, text) catch &.{};
}

pub fn parsePending(gpa: Allocator, text: []const u8) ![]App {
    var out: std.ArrayList(App) = .empty;
    var it = std.mem.tokenizeScalar(u8, text, '\n');
    while (it.next()) |line| {
        const id = std.mem.trim(u8, line, " \t\r");
        if (id.len == 0) continue;
        try out.append(gpa, .{ .id = id });
    }
    return out.toOwnedSlice(gpa);
}

fn savePending(ctx: *const Ctx, apps: []const App) void {
    const path = pendingPath(ctx) catch return;
    var text: std.ArrayList(u8) = .empty;
    for (apps) |a| text.print(ctx.arena, "{s}\n", .{a.id}) catch return;
    if (std.fs.path.dirname(path)) |d| Io.Dir.cwd().createDirPath(ctx.io, d) catch return;
    const tmp = ctx.path("{s}.{d}.tmp", .{ path, std.os.linux.getpid() }) catch return;
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = tmp, .data = text.items }) catch return;
    Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), path, ctx.io) catch {};
}

pub fn clearPending(ctx: *const Ctx) void {
    savePending(ctx, &.{});
}

pub fn removePending(ctx: *const Ctx, done: []const []const u8) void {
    if (done.len == 0) return;
    const cur = pendingUpdates(ctx);
    var keep: std.ArrayList(App) = .empty;
    for (cur) |a| {
        var hit = false;
        for (done) |d| if (std.mem.eql(u8, a.id, d)) {
            hit = true;
            break;
        };
        if (!hit) keep.append(ctx.arena, a) catch return;
    }
    savePending(ctx, keep.items);
}

pub fn searchArgv(term: []const u8) [4][]const u8 {
    return .{ "flatpak", "search", "--columns=application,version,name,description", term };
}

pub const index_magic = "#malta-flathub 1 ";

pub fn loadIndex(ctx: *const Ctx) ?alpmdb.Index {
    const user = userDir(ctx, ctx.arena) catch return null;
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

pub fn userDir(ctx: *const Ctx, a: Allocator) ![]const u8 {
    return ctx.env.get("FLATPAK_USER_DIR") orelse std.fmt.allocPrint(a, "{s}/flatpak", .{std.fs.path.dirname(ctx.data_dir) orelse "."});
}

pub const Native = enum { done, fallback };

pub fn installed(ctx: *const Ctx, id: []const u8) bool {
    const user = userDir(ctx, ctx.arena) catch return false;
    const system = ctx.env.get("FLATPAK_SYSTEM_DIR") orelse "/var/lib/flatpak";
    for ([_][]const u8{ user, system }) |base| {
        const p = ctx.path("{s}/app/{s}/current", .{ base, id }) catch return false;
        Io.Dir.cwd().access(ctx.io, p, .{}) catch continue;
        return true;
    }
    return false;
}

pub const Size = struct { ref: []const u8, download: u64, dep: bool };

pub const Prepared = struct {
    arena: std.heap.ArenaAllocator,
    plan: Plan,
    ids: []const []const u8,
    err: ?anyerror = null,

    pub fn init(self: *Prepared, ctx: *const Ctx, ids: []const []const u8) void {
        self.* = .{ .arena = .init(ctx.gpa), .plan = .{ .ctx = ctx, .a = undefined }, .ids = ids };
        self.plan.a = self.arena.allocator();
    }

    pub fn load(self: *Prepared) void {
        self.plan.prepare(self.ids) catch |e| {
            self.err = e;
        };
    }

    pub fn sizes(self: *const Prepared) []const Size {
        return self.plan.sizes.items;
    }

    pub fn finish(self: *Prepared) !Native {
        if (self.err) |e| return self.plan.outcome(self.ids, e);
        self.plan.finish() catch |e| return self.plan.outcome(self.ids, e);
        return .done;
    }

    pub fn install(self: *Prepared, argv: []const []const u8) !void {
        if (try self.finish() == .fallback) try self.plan.ctx.run(argv);
    }

    pub fn deinit(self: *Prepared) void {
        self.plan.close();
        self.arena.deinit();
    }
};

pub const Row = struct { id: []const u8, version: []const u8 = "", size: u64 = 0, dep: bool = false };

pub fn planRows(ctx: *const Ctx, prep: *const Prepared, ids: []const []const u8) ![]Row {
    const idx = loadIndex(ctx);
    var out: std.ArrayList(Row) = .empty;
    var seen: std.StringHashMapUnmanaged(void) = .empty;
    for (prep.sizes()) |s| if (s.dep and !seen.contains(s.ref)) {
        try seen.put(ctx.arena, s.ref, {});
        const r = fpdeploy.Ref.parse(s.ref) catch continue;
        try out.append(ctx.arena, .{ .id = try ctx.arena.dupe(u8, r.id), .version = try ctx.arena.dupe(u8, r.branch), .size = s.download, .dep = true });
    };
    for (ids) |id| {
        var row: Row = .{ .id = id };
        if (idx) |x| if (x.get(id)) |p| {
            row.version = p.version;
        };
        for (prep.sizes()) |s| if (!s.dep) if (fpdeploy.Ref.parse(s.ref)) |r| {
            if (eql(u8, r.id, id)) row.size = s.download;
        } else |_| {};
        try out.append(ctx.arena, row);
    }
    return out.items;
}

pub fn installNative(ctx: *const Ctx, ids: []const []const u8) !Native {
    var p: Prepared = undefined;
    p.init(ctx, ids);
    defer p.deinit();
    p.load();
    return p.finish();
}

const Step = struct { ref: []const u8, commit: ostree.Csum, subpaths: []const []const u8 = &.{}, err: ?anyerror = null };

const Plan = struct {
    ctx: *const Ctx,
    a: Allocator,
    F: Io.Dir = undefined,
    arch: []const u8 = "",
    cfg: Kf = .{},
    summary: ostree.Summary = undefined,
    names: []const []const u8 = &.{},
    steps: std.ArrayList(Step) = .empty,
    why: []const u8 = "",
    started: bool = false,
    fdir: []const u8 = "",
    repo: ostree.Repo = undefined,
    open_dir: bool = false,
    open_repo: bool = false,
    sizes: std.ArrayList(Size) = .empty,

    fn no(p: *Plan, why: []const u8) error{Fallback} {
        p.why = why;
        return error.Fallback;
    }

    fn outcome(p: *Plan, ids: []const []const u8, e: anyerror) !Native {
        const ctx = p.ctx;
        const fatal = switch (e) {
            error.BadSignature, error.BadChecksum, error.BadDelta, error.RefMismatch, error.BadObject, error.BadCommit => true,
            else => p.started,
        };
        if (!fatal) {
            if (ctx.verbose or ctx.dry_run) ui.dim("handing {s} to flatpak: {s}", .{ std.mem.join(p.a, ", ", ids) catch ids[0], if (e == error.Fallback) p.why else @errorName(e) });
            return .fallback;
        }
        ui.err("couldn't install {s} from {s}: {s}", .{ std.mem.join(p.a, ", ", ids) catch ids[0], remote(ctx), switch (e) {
            error.BadSignature => "a signature doesn't match the remote's key, nothing was installed",
            error.BadChecksum, error.BadDelta, error.BadObject, error.BadCommit => "downloaded data doesn't match its checksum, nothing was installed",
            error.RefMismatch => "the remote served a commit for another app, nothing was installed",
            else => @errorName(e),
        } });
        return error.FlatpakFailed;
    }

    fn prepare(p: *Plan, ids: []const []const u8) !void {
        const ctx = p.ctx;
        const io = ctx.io;
        if (ctx.env.get("MALTA_FLATPAK_USER") == null) return p.no("system installations go through flatpak");
        p.arch = switch (builtin.cpu.arch) {
            .x86_64 => "x86_64",
            .aarch64 => "aarch64",
            .x86 => "i386",
            .arm => "arm",
            else => return p.no("unknown architecture"),
        };
        p.fdir = try userDir(ctx, p.a);
        p.F = Io.Dir.cwd().openDir(io, p.fdir, .{}) catch return p.no("no user installation yet");
        p.open_dir = true;
        const rname = remote(ctx);
        p.cfg = try Kf.parse(p.a, try p.F.readFileAlloc(io, "repo/config", p.a, .limited(1 << 20)));
        const group = try std.fmt.allocPrint(p.a, "remote \"{s}\"", .{rname});
        const url = p.cfg.get(group, "url") orelse return p.no("the remote isn't configured");
        if (!startsWith(u8, url, "http://") and !startsWith(u8, url, "https://")) return p.no("the remote isn't plain http");
        for ([_][]const u8{ "xa.filter", "xa.authenticator-name", "xa.nodeps", "xa.disable" }) |k| if (p.cfg.get(group, k)) |v| if (v.len > 0 and !eql(u8, v, "false")) return p.no("the remote has settings mt doesn't handle");
        p.repo = try ostree.Repo.open(io, ctx.gpa, p.a, ctx.env, try std.fmt.allocPrint(p.a, "{s}/repo", .{p.fdir}), rname);
        p.open_repo = true;
        if (!p.repo.verify or !p.repo.verify_summary or p.repo.keyring.len == 0) return p.no("the remote isn't signature-checked");
        p.repo.read_only = ctx.dry_run;
        p.summary = try ostree.Summary.load(&p.repo, p.a, p.arch);
        p.names = try p.summary.names(p.a);
        for (ids) |id| try p.app(id);
    }

    fn finish(p: *Plan) !void {
        const ctx = p.ctx;
        const io = ctx.io;
        const rname = remote(ctx);
        const fdir = p.fdir;
        if (ctx.dry_run) {
            for (p.steps.items) |s| ui.dim("would pull and deploy {s} {s}", .{ s.ref, try std.mem.join(p.a, ",", s.subpaths) });
            return;
        }
        var g: Io.Group = .init;
        for (p.steps.items) |*s| g.async(io, pull, .{ &p.repo, s });
        try g.await(io);
        for (p.steps.items) |s| if (s.err) |e| return e;
        p.started = true;
        for (p.steps.items, 0..) |s, i| fpdeploy.deploy(io, ctx.gpa, fdir, s.ref, &ostree.hex(s.commit), rname, s.subpaths) catch |e| {
            var j = if (e == error.AlreadyDeployed) i else i + 1;
            while (j > 0) : (j -= 1) fpdeploy.undeploy(io, fdir, p.steps.items[j - 1].ref);
            return e;
        };
        try fpdeploy.triggers(io, ctx.gpa, fdir, ctx.env.get("FLATPAK_TRIGGERSDIR") orelse "/usr/share/flatpak/triggers");
        if (ctx.env.get("XDG_CACHE_HOME") orelse if (ctx.env.get("HOME")) |h| try std.fmt.allocPrint(p.a, "{s}/.cache", .{h}) else null) |c| Io.Dir.cwd().createDir(io, c, .fromMode(0o700)) catch {};
        if (ctx.verbose) for (p.steps.items) |s| ui.dim("installed {s} without the flatpak CLI", .{s.ref});
    }

    fn close(p: *Plan) void {
        if (p.open_repo) p.repo.deinit();
        if (p.open_dir) p.F.close(p.ctx.io);
        p.open_repo = false;
        p.open_dir = false;
    }

    fn pull(r: *ostree.Repo, s: *Step) void {
        ostree.pull(r, s.ref, s.commit, s.subpaths) catch |e| {
            s.err = e;
        };
    }

    fn exists(p: *Plan, path: []const u8) bool {
        p.F.access(p.ctx.io, path, .{ .follow_symlinks = false }) catch return false;
        return true;
    }

    fn app(p: *Plan, id: []const u8) !void {
        const prefix = try std.fmt.allocPrint(p.a, "app/{s}/{s}/", .{ id, p.arch });
        var found: ?[]const u8 = null;
        for (p.names) |n| if (startsWith(u8, n, prefix)) {
            if (found != null) return p.no("the app has several branches");
            found = n;
        };
        const ref = found orelse return p.no("the app isn't on the remote");
        const r = try fpdeploy.Ref.parse(ref);
        for (p.steps.items) |s| if (eql(u8, s.ref, ref)) return p.no("the app is named twice");
        if (p.exists(try std.fmt.allocPrint(p.a, "app/{s}", .{id}))) return p.no("the app is already installed");
        const info = (try p.summary.lookup(ref)).?;
        try p.sizes.append(p.a, .{ .ref = ref, .download = info.download, .dep = false });
        if (info.other > 0) return p.no("the app has summary data mt doesn't handle");
        const meta = Kf.parse(p.a, info.metadata) catch return p.no("the app's metadata can't be read");
        if (meta.find("Extra Data") != null or meta.get("Application", "required-flatpak") != null) return p.no("the app needs flatpak itself");
        const rt = try std.fmt.allocPrint(p.a, "runtime/{s}", .{meta.get("Application", "runtime") orelse return p.no("the app names no runtime")});
        const rinfo = try p.summary.lookup(rt) orelse return p.no("the runtime isn't on the remote");
        if (!try p.deployedAt(rt, rinfo.commit, &.{})) {
            try p.sizes.append(p.a, .{ .ref = rt, .download = rinfo.download, .dep = true });
            return p.no("the runtime isn't installed or isn't up to date");
        }
        const rmeta = Kf.parse(p.a, p.F.readFileAlloc(p.ctx.io, try std.fmt.allocPrint(p.a, "{s}/active/metadata", .{rt}), p.a, .limited(1 << 20)) catch "") catch return p.no("the runtime's metadata can't be read");
        try p.extensions(rmeta, try fpdeploy.Ref.parse(rt), null);
        try p.extensions(meta, r, id);
        try p.steps.append(p.a, .{ .ref = ref, .commit = info.commit });
    }

    fn extensions(p: *Plan, meta: Kf, r: fpdeploy.Ref, app_id: ?[]const u8) !void {
        for (meta.groups.items) |*g| {
            if (!startsWith(u8, g.name, "Extension ")) continue;
            const name = g.name["Extension ".len..];
            const versions = g.get("versions") orelse g.get("version") orelse r.branch;
            const subdirs = eql(u8, g.get("subdirectories") orelse "", "true");
            for (p.names) |n| {
                const x = fpdeploy.Ref.parse(n) catch continue;
                if (!eql(u8, x.kind, "runtime") or !eql(u8, x.arch, p.arch)) continue;
                if (!eql(u8, x.id, name) and !(subdirs and x.id.len > name.len and startsWith(u8, x.id, name) and x.id[name.len] == '.')) continue;
                var vit = std.mem.tokenizeAny(u8, versions, "; ");
                while (vit.next()) |v| {
                    if (eql(u8, v, x.branch)) break;
                } else continue;
                try p.extension(g, n, x.id, name, app_id);
            }
        }
    }

    fn extension(p: *Plan, g: *const Kf.Group, ref: []const u8, id: []const u8, name: []const u8, app_id: ?[]const u8) !void {
        const info = (try p.summary.lookup(ref)).?;
        const locale = eql(u8, g.get("locale-subset") orelse "", "true") or std.mem.endsWith(u8, name, ".Locale");
        const sub = if (locale) try p.languages() else &.{};
        if (try p.deployedAt(ref, info.commit, sub)) return;
        if (g.get("download-if")) |c| {
            if (try p.condition(c, id, name)) return p.no(try std.fmt.allocPrint(p.a, "{s} might be installed too", .{ref}));
            return;
        }
        if (eql(u8, g.get("no-autodownload") orelse "", "true") or eql(u8, g.get("autodownload") orelse "", "false")) return;
        const own = if (app_id) |a| locale and info.other == 0 and eql(u8, id, name) and eql(u8, name, try std.fmt.allocPrint(p.a, "{s}.Locale", .{a})) and !p.exists(ref) else false;
        if (!own) return p.no(try std.fmt.allocPrint(p.a, "{s} would be installed or updated too", .{ref}));
        try p.steps.append(p.a, .{ .ref = ref, .commit = info.commit, .subpaths = sub });
    }

    fn condition(p: *Plan, c: []const u8, id: []const u8, name: []const u8) !bool {
        var it = std.mem.tokenizeAny(u8, c, "; ");
        while (it.next()) |one| if (try p.cond(one, id, name)) return true;
        return false;
    }

    fn cond(p: *Plan, c: []const u8, id: []const u8, name: []const u8) !bool {
        if (eql(u8, c, "active-gl-driver")) return p.glDriver(id, name);
        if (eql(u8, c, "have-intel-gpu")) return p.module("i915") or p.module("xe");
        if (startsWith(u8, c, "have-kernel-module-")) return p.module(c["have-kernel-module-".len..]);
        if (eql(u8, c, "active-gtk-theme")) return p.gtkTheme(id, name);
        return true;
    }

    fn module(p: *Plan, m: []const u8) bool {
        var buf: [256]u8 = undefined;
        const path = std.fmt.bufPrint(&buf, "/sys/module/{s}", .{m}) catch return true;
        Io.Dir.cwd().access(p.ctx.io, path, .{}) catch |e| return e != error.FileNotFound;
        return true;
    }

    fn glDriver(p: *Plan, id: []const u8, name: []const u8) !bool {
        if (p.ctx.env.get("FLATPAK_GL_DRIVERS") != null or id.len <= name.len) return true;
        const drv = id[name.len + 1 ..];
        if (eql(u8, drv, "default") or startsWith(u8, drv, "host")) return true;
        var buf: [64]u8 = undefined;
        const v = Io.Dir.cwd().readFile(p.ctx.io, "/sys/module/nvidia/version", &buf) catch |e| return e != error.FileNotFound;
        const want = try std.fmt.allocPrint(p.a, "nvidia-{s}", .{std.mem.trim(u8, v, " \n")});
        std.mem.replaceScalar(u8, want, '.', '-');
        return eql(u8, drv, want);
    }

    fn gtkTheme(p: *Plan, id: []const u8, name: []const u8) !bool {
        if (p.ctx.env.get("GTK_THEME") != null or id.len <= name.len) return true;
        Io.Dir.cwd().access(p.ctx.io, "/usr/share/glib-2.0/schemas/org.gnome.desktop.interface.gschema.xml", .{}) catch |e| return e != error.FileNotFound;
        const r = runCapture(p.ctx.io, p.a, &.{ "gsettings", "get", "org.gnome.desktop.interface", "gtk-theme" }, null, 4096) catch return true;
        if (r.code != 0) return true;
        const theme = std.mem.trim(u8, r.stdout, " \n'");
        return eql(u8, id[name.len + 1 ..], theme);
    }

    fn languages(p: *Plan) ![]const []const u8 {
        var set: std.ArrayList([]const u8) = .empty;
        if (p.cfg.get("core", "xa.languages")) |l| try p.langs(&set, l, ';') else {
            try p.langs(&set, p.ctx.env.get("LANGUAGE") orelse "", ':');
            for ([_][]const u8{ "LC_ALL", "LC_MESSAGES", "LANG" }) |k| if (p.ctx.env.get(k)) |v| if (v.len > 0) {
                try p.langs(&set, v, ':');
                break;
            };
        }
        if (p.cfg.get("core", "xa.extra-languages")) |l| try p.langs(&set, l, ';');
        if (set.items.len == 0) return &.{};
        if (set.items.len != 1) return p.no("can't tell which languages flatpak would pick");
        return p.a.dupe([]const u8, &.{try std.fmt.allocPrint(p.a, "/{s}", .{set.items[0]})});
    }

    fn langs(p: *Plan, set: *std.ArrayList([]const u8), text: []const u8, sep: u8) !void {
        var it = std.mem.tokenizeScalar(u8, text, sep);
        while (it.next()) |l| {
            if (eql(u8, l, "C") or eql(u8, l, "POSIX") or startsWith(u8, l, "C.")) continue;
            const code = l[0 .. std.mem.indexOfAny(u8, l, "_.@") orelse l.len];
            for (code) |ch| if (!std.ascii.isLower(ch)) return p.no("can't tell which languages flatpak would pick");
            if (code.len < 2 or code.len > 3 or (sep == ';' and code.len != l.len)) return p.no("can't tell which languages flatpak would pick");
            for (set.items) |s| {
                if (eql(u8, s, code)) break;
            } else try set.append(p.a, code);
        }
    }

    fn deployedAt(p: *Plan, ref: []const u8, commit: ostree.Csum, sub: []const []const u8) !bool {
        const data = p.F.readFileAlloc(p.ctx.io, try std.fmt.allocPrint(p.a, "{s}/active/deploy", .{ref}), p.a, .limited(1 << 20)) catch return false;
        const d: gv.Value = .{ .type = "(ssasta{sv})", .data = data };
        if (!eql(u8, try (try d.child(0)).get([]const u8), remote(p.ctx)) or !eql(u8, try (try d.child(1)).get([]const u8), &ostree.hex(commit))) return false;
        const s = try d.child(2);
        if (try s.len() != sub.len) return false;
        for (sub, 0..) |x, i| if (!eql(u8, try (try s.child(i)).get([]const u8), x)) return false;
        return true;
    }
};

pub fn installArgv(ctx: *const Ctx, ids: []const []const u8) ![]const []const u8 {
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "install", "-y", "--noninteractive" });
    if (ctx.env.get("MALTA_FLATPAK_USER") != null) try argv.append(ctx.arena, "--user");
    try argv.append(ctx.arena, remote(ctx));
    try argv.appendSlice(ctx.arena, ids);
    return argv.items;
}

pub fn remove(ctx: *const Ctx, ids: []const []const u8) !void {
    var cli: std.ArrayList([]const u8) = .empty;
    for (ids) |id| if (!fastRemove(ctx, id)) try cli.append(ctx.arena, id);
    if (cli.items.len == 0) return;
    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ "flatpak", "uninstall", "-y" });
    try argv.appendSlice(ctx.arena, cli.items);
    try ctx.run(argv.items);
}

fn fastRemove(ctx: *const Ctx, id: []const u8) bool {
    if (ctx.dry_run or ctx.env.get("MALTA_FLATPAK_USER") == null) return false;
    const io = ctx.io;
    const a = ctx.arena;
    const fdir = userDir(ctx, a) catch return false;
    const F = Io.Dir.cwd().openDir(io, fdir, .{}) catch return false;
    defer F.close(io);

    var path: [Io.Dir.max_path_bytes]u8 = undefined;
    var target: [Io.Dir.max_path_bytes]u8 = undefined;
    const cur = std.fmt.bufPrint(&path, "app/{s}/current", .{id}) catch return false;
    const n = F.readLink(io, cur, &target) catch return false;
    const branch = target[0..n];
    const slash = std.mem.findScalar(u8, branch, '/') orelse return false;

    var app_path: [Io.Dir.max_path_bytes]u8 = undefined;
    var ad = F.openDir(io, std.fmt.bufPrint(&app_path, "app/{s}", .{id}) catch return false, .{ .iterate = true }) catch return false;
    defer ad.close(io);
    var arches: usize = 0;
    var ai = ad.iterate();
    while (ai.next(io) catch return false) |e| if (e.kind == .directory) {
        arches += 1;
    };
    if (arches != 1) return false;
    var bd = ad.openDir(io, branch[0..slash], .{ .iterate = true }) catch return false;
    defer bd.close(io);
    var branches: usize = 0;
    var bi = bd.iterate();
    while (bi.next(io) catch return false) |e| if (e.kind == .directory) {
        branches += 1;
    };
    if (branches != 1 or hasRelatedRefs(ctx, F, id)) return false;

    var refs: std.ArrayList([]const u8) = .empty;
    var remotes = F.openDir(io, "repo/refs/remotes", .{ .iterate = true }) catch return false;
    defer remotes.close(io);
    var ri = remotes.iterate();
    while (ri.next(io) catch return false) |e| {
        if (e.kind != .directory) continue;
        const p = std.fmt.allocPrint(a, "repo/refs/remotes/{s}/app/{s}/{s}", .{ e.name, id, branch }) catch return false;
        F.access(io, p, .{}) catch continue;
        refs.append(a, p) catch return false;
    }
    if (refs.items.len == 0) return false;

    const ref = std.fmt.allocPrint(a, "app/{s}/{s}", .{ id, branch }) catch return false;
    fpdeploy.undeploy(io, fdir, ref);
    F.access(io, cur, .{}) catch {
        var freed = false;
        for (refs.items) |p| {
            F.deleteFile(io, p) catch continue;
            freed = true;
        }
        fpdeploy.triggers(io, ctx.gpa, fdir, ctx.env.get("FLATPAK_TRIGGERSDIR") orelse "/usr/share/flatpak/triggers") catch {};
        if (freed) markGc(ctx);
        return true;
    };
    return false;
}

fn hasRelatedRefs(ctx: *const Ctx, F: Io.Dir, id: []const u8) bool {
    const io = ctx.io;
    const a = ctx.arena;
    var remotes = F.openDir(io, "repo/refs/remotes", .{ .iterate = true }) catch return true;
    defer remotes.close(io);
    var it = remotes.iterate();
    while (it.next(io) catch return true) |e| {
        if (e.kind != .directory) continue;
        for ([_][]const u8{ "app", "runtime" }) |kind| {
            var d = F.openDir(io, std.fmt.allocPrint(a, "repo/refs/remotes/{s}/{s}", .{ e.name, kind }) catch return true, .{ .iterate = true }) catch continue;
            defer d.close(io);
            var di = d.iterate();
            while (di.next(io) catch return true) |r| {
                if (r.name.len > id.len and startsWith(u8, r.name, id) and r.name[id.len] == '.') return true;
            }
        }
    }
    return false;
}

fn markGc(ctx: *const Ctx) void {
    const p = ctx.path("{s}/flatpak-gc", .{ctx.state_dir}) catch return;
    if (std.fs.path.dirname(p)) |d| Io.Dir.cwd().createDirPath(ctx.io, d) catch {};
    Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = p, .data = "1\n" }) catch {};
}

pub fn gcIfNeeded(ctx: *const Ctx) void {
    const marker = ctx.path("{s}/flatpak-gc", .{ctx.state_dir}) catch return;
    Io.Dir.cwd().access(ctx.io, marker, .{}) catch return;
    const fdir = userDir(ctx, ctx.arena) catch return;
    const repo = std.fmt.allocPrint(ctx.arena, "--repo={s}/repo", .{fdir}) catch return;
    var child = std.process.spawn(ctx.io, .{ .argv = &.{ "ostree", repo, "prune", "--refs-only" }, .stdout = .ignore, .stderr = .ignore }) catch return;
    const term = child.wait(ctx.io) catch return;
    if (exitCode(term) == 0) Io.Dir.cwd().deleteFile(ctx.io, marker) catch {};
}

pub fn update(ctx: *const Ctx) !void {
    try ctx.run(&.{ "flatpak", "update", "-y", "--noninteractive" });
    gcIfNeeded(ctx);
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

test "parsePending keeps one app id per line" {
    const apps = try parsePending(std.testing.allocator, "org.gimp.GIMP\n\ncom.spotify.Client \r\n");
    defer std.testing.allocator.free(apps);
    try std.testing.expectEqual(@as(usize, 2), apps.len);
    try std.testing.expectEqualStrings("org.gimp.GIMP", apps[0].id);
    try std.testing.expectEqualStrings("com.spotify.Client", apps[1].id);
}

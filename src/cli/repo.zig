const std = @import("std");
const Io = std.Io;
const mem = std.mem;
const Ctx = @import("../ctx.zig").Ctx;
const ui = @import("../ui/mod.zig");
const tui = @import("../tui/mod.zig");
const pgp = @import("../core/pgp.zig");
const repo = @import("../repos/repo.zig");

const usage =
    \\  mt repo add <name> <url> <suite> <components...> --key <file|url>   an apt repo
    \\  mt repo add <name> <url> --key <file|url>                           a dnf repo
    \\  mt repo list | sync [name] | remove <name>
    \\  or list repos in ~/.config/malta/repos, one per line:  name apt <url> <suite> <components...> key=<file>
    \\  Debian, Ubuntu and Fedora come built in; turn them off with  default_repos = no  in ~/.config/malta/settings
;

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) return list(ctx);
    const sub = args[0];
    if (mem.eql(u8, sub, "add")) return add(ctx, args[1..]);
    if (mem.eql(u8, sub, "list") or mem.eql(u8, sub, "ls")) return list(ctx);
    if (mem.eql(u8, sub, "sync") or mem.eql(u8, sub, "refresh")) return syncAll(ctx, args[1..]);
    if (mem.eql(u8, sub, "remove") or mem.eql(u8, sub, "rm")) return remove(ctx, args[1..]);
    ui.err("unknown repo command: {s}", .{sub});
    ui.plain("{s}", .{usage});
    return error.BadArgs;
}

fn add(ctx: *const Ctx, args: []const []const u8) !void {
    var pos: std.ArrayList([]const u8) = .empty;
    var key_src: ?[]const u8 = null;
    var kind: ?repo.Kind = null;
    var i: usize = 0;
    while (i < args.len) : (i += 1) {
        if (mem.eql(u8, args[i], "--key") and i + 1 < args.len) {
            i += 1;
            key_src = args[i];
        } else if (mem.eql(u8, args[i], "--deb") or mem.eql(u8, args[i], "--apt")) {
            kind = .deb;
        } else if (mem.eql(u8, args[i], "--rpm") or mem.eql(u8, args[i], "--dnf")) {
            kind = .rpm;
        } else try pos.append(ctx.arena, args[i]);
    }
    if (pos.items.len < 2 or key_src == null) {
        ui.err("a repo needs a name, a url and its signing key", .{});
        ui.plain("{s}", .{usage});
        return error.BadArgs;
    }
    const name = pos.items[0];
    const url = mem.trimEnd(u8, pos.items[1], "/");
    if (!repo.validName(name)) {
        ui.err("repo names use letters, digits, '-', '_' and '.': {s}", .{name});
        return error.BadArgs;
    }
    if (!mem.startsWith(u8, url, "https://") and !mem.startsWith(u8, url, "http://") and !mem.startsWith(u8, url, "file:///")) {
        ui.err("the repo url should start with https://", .{});
        return error.BadArgs;
    }
    const k = kind orelse if (pos.items.len >= 3) repo.Kind.deb else repo.Kind.rpm;
    if (k == .deb and pos.items.len < 4) {
        ui.err("an apt repo needs a suite and at least one component, e.g.  mt repo add ms {s} noble main --key ...", .{url});
        return error.BadArgs;
    }
    const existing = try repo.load(ctx);
    for (existing) |r| if (mem.eql(u8, r.name, name)) {
        ui.err("there's already a repo called {s}; {s}", .{ name, try whereFrom(ctx, r) });
        return error.BadArgs;
    };

    const ks = key_src.?;
    const raw = if (mem.startsWith(u8, ks, "https://") or mem.startsWith(u8, ks, "http://")) blk: {
        const tmp = try ctx.path("{s}/repos/{s}.key.download", .{ ctx.cache_dir, name });
        repo.fetch(ctx, ks, tmp) catch {
            ui.err("couldn't download the key from {s}", .{ks});
            return error.NetworkFailed;
        };
        defer Io.Dir.cwd().deleteFile(ctx.io, tmp) catch {};
        break :blk try Io.Dir.cwd().readFileAlloc(ctx.io, tmp, ctx.arena, .limited(1 << 20));
    } else Io.Dir.cwd().readFileAlloc(ctx.io, ks, ctx.arena, .limited(1 << 20)) catch {
        ui.err("can't read the key file {s}", .{ks});
        return error.BadArgs;
    };
    const ring = repo.keyring(ctx.arena, raw) catch {
        ui.err("{s} isn't an OpenPGP public key", .{ks});
        return error.BadArgs;
    };
    const sum = pgp.summary(ring) catch {
        ui.err("{s} isn't an OpenPGP public key", .{ks});
        return error.BadArgs;
    };
    const fpr = std.fmt.bytesToHex(sum.fpr, .upper);
    ui.info("key for {s}: {s}", .{ name, sum.uid });
    ui.plain("    fingerprint {s} {s} {s} {s} {s}  {s} {s} {s} {s} {s}", .{ fpr[0..4], fpr[4..8], fpr[8..12], fpr[12..16], fpr[16..20], fpr[20..24], fpr[24..28], fpr[28..32], fpr[32..36], fpr[36..40] });
    ui.plain("    check it against the fingerprint the publisher lists on their site", .{});
    if (!ctx.confirm("Trust this key for packages from {s}?", .{url}, false)) return;

    const r: repo.Repo = .{ .name = name, .kind = k, .url = url, .suite = if (k == .deb) pos.items[2] else "", .components = if (k == .deb) try mem.join(ctx.arena, " ", pos.items[3..]) else "" };
    const key_path = try repo.keyPath(ctx, name);
    try Io.Dir.cwd().createDirPath(ctx.io, std.fs.path.dirname(key_path).?);
    try Io.Dir.cwd().writeFile(ctx.io, .{ .sub_path = key_path, .data = ring });
    const n = repo.sync(ctx, r) catch |e| {
        Io.Dir.cwd().deleteFile(ctx.io, key_path) catch {};
        explain(r, e);
        return e;
    };
    var all: std.ArrayList(repo.Repo) = .empty;
    try all.appendSlice(ctx.arena, existing);
    try all.append(ctx.arena, r);
    try repo.save(ctx, all.items);
    ui.success("added {s} ({s} repo, {d} packages)", .{ name, @tagName(k), n });
}

fn explain(r: repo.Repo, e: anyerror) void {
    switch (e) {
        error.BadSignature => ui.err("{s}'s index signature doesn't match its key, nothing was trusted", .{r.name}),
        error.BadChecksum => ui.err("{s}'s package list doesn't match the checksum in its signed index", .{r.name}),
        error.ExpiredRelease => ui.err("{s}'s signed index has expired (Valid-Until is in the past)", .{r.name}),
        error.NetworkFailed => ui.err("couldn't reach {s} at {s}", .{ r.name, r.url }),
        error.EmptyRepo => ui.err("{s} has no packages for this machine", .{r.name}),
        else => ui.err("couldn't sync {s} ({s})", .{ r.name, @errorName(e) }),
    }
}

fn whereFrom(ctx: *const Ctx, r: repo.Repo) ![]const u8 {
    return switch (r.from) {
        .added => ctx.path("remove it first with: mt repo remove {s}", .{r.name}),
        .file => ctx.path("{s} comes from {s}, edit or delete its line there", .{ r.name, try repo.listPath(ctx) }),
        .default => ctx.path("{s} comes built in, turn the built-in repos off with  default_repos = no  in {s}/settings", .{ r.name, ctx.config_dir }),
        .auto => ctx.path("{s} follows the newest release; mt update refreshes it", .{r.name}),
    };
}

pub const Sync = struct {
    ctx: *const Ctx,
    arena: std.heap.ArenaAllocator,
    filter: ?[]const u8 = null,
    repos: []const repo.Repo = &.{},
    jobs: []Job = &.{},
    workers: []std.Thread = &.{},
    coordinator: ?std.Thread = null,
    captured: bool = false,
    finished: bool = false,
    failed: bool = false,
    next: std.atomic.Value(usize) = .init(0),

    pub fn start(ctx: *const Ctx, filter: ?[]const u8) !*Sync {
        const self = try ctx.arena.create(Sync);
        self.* = .{ .ctx = ctx, .arena = .init(ctx.gpa), .filter = filter };
        errdefer self.arena.deinit();
        try self.prepare();
        if (self.repos.len == 0) {
            if (filter) |f| ui.err("no repo to sync called {s}", .{f}) else ui.err("no repo to sync", .{});
            return error.NotFound;
        }
        if (tui.screenAvailable(ctx)) {
            ui.startCapture();
            self.captured = true;
        } else ui.info("syncing repos", .{});
        self.launch();
        return self;
    }

    pub fn startBackground(ctx: *const Ctx) !*Sync {
        const self = try ctx.arena.create(Sync);
        self.* = .{ .ctx = ctx, .arena = .init(ctx.gpa) };
        if (tui.screenAvailable(ctx)) {
            ui.startCapture();
            self.captured = true;
        }
        self.coordinator = std.Thread.spawn(.{}, load, .{self}) catch {
            load(self);
            return self;
        };
        return self;
    }

    fn load(self: *Sync) void {
        self.prepare() catch return;
        if (self.repos.len == 0) return;
        self.launch();
    }

    fn prepare(self: *Sync) !void {
        var c = self.ctx.*;
        c.arena = self.arena.allocator();
        repo.refreshLatest(&c);
        const all = try repo.load(&c);
        var keep: std.ArrayList(repo.Repo) = .empty;
        for (all) |r| {
            if (self.filter) |f| if (!mem.eql(u8, f, r.name)) continue;
            try keep.append(self.arena.allocator(), r);
        }
        self.repos = keep.items;
        const a = self.arena.allocator();
        self.jobs = try a.alloc(Job, self.repos.len);
        self.workers = try a.alloc(std.Thread, @min(self.repos.len, 4));
        for (self.repos, self.jobs) |r, *j| {
            j.* = .{ .arena = .init(self.ctx.gpa), .ctx = c, .r = r };
            j.ctx.arena = j.arena.allocator();
            j.ctx.notes = &j.notes;
        }
    }

    fn launch(self: *Sync) void {
        if (self.repos.len == 0) return;
        var spawned: usize = 0;
        for (self.workers) |*t| {
            t.* = std.Thread.spawn(.{}, work, .{self}) catch break;
            spawned += 1;
        }
        self.workers = self.workers[0..spawned];
        if (spawned == 0) work(self);
    }

    pub fn waitBar(self: *Sync) void {
        if (self.repos.len == 0) return;
        var p = tui.Progress.begin(self.ctx, "syncing repos", self.repos.len);
        p.label = "syncing repos";
        while (true) {
            p.done = self.done();
            p.tick();
            if (p.done >= self.repos.len) break;
            Io.sleep(self.ctx.io, .fromMilliseconds(50), .awake) catch {};
        }
        p.end();
    }

    fn done(self: *const Sync) usize {
        var n: usize = 0;
        for (self.jobs) |*j| n += @intFromBool(j.done.load(.acquire));
        return n;
    }

    pub fn finish(self: *Sync) bool {
        if (self.finished) return self.failed;
        self.finished = true;
        if (self.coordinator) |t| t.join();
        self.coordinator = null;
        for (self.workers) |t| t.join();
        self.workers = &.{};
        if (self.captured) ui.endCapture();
        var names: std.ArrayList([]const u8) = .empty;
        var total: usize = 0;
        for (self.repos, self.jobs) |r, *j| {
            if (j.fail) |e| {
                explain(r, e);
                self.failed = true;
            } else {
                names.append(self.ctx.arena, r.name) catch {};
                total += j.count;
            }
            for (j.notes.items) |n| ui.dim("    {s}", .{n});
            j.arena.deinit();
        }
        if (names.items.len > 0) ui.success("{s}", .{summary(self.ctx.arena, names.items, total) catch ""});
        self.arena.deinit();
        return self.failed;
    }
};

const Job = struct {
    arena: std.heap.ArenaAllocator,
    ctx: Ctx,
    r: repo.Repo,
    notes: std.ArrayList([]const u8) = .empty,
    done: std.atomic.Value(bool) = .init(false),
    count: usize = 0,
    fail: ?anyerror = null,
};

fn work(self: *Sync) void {
    while (true) {
        const i = self.next.fetchAdd(1, .monotonic);
        if (i >= self.jobs.len) return;
        const j = &self.jobs[i];
        if (repo.sync(&j.ctx, j.r)) |n| j.count = n else |e| j.fail = e;
        j.done.store(true, .release);
    }
}

fn summary(gpa: std.mem.Allocator, names: []const []const u8, total: usize) ![]const u8 {
    return std.fmt.allocPrint(gpa, "synced {s} ({d} package{s})", .{ try std.mem.join(gpa, ", ", names), total, if (total == 1) "" else "s" });
}

test "sync summary" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try std.testing.expectEqualStrings("synced filed (3 packages)", try summary(a, &.{"filed"}, 3));
    try std.testing.expectEqualStrings("synced debian, ubuntu, fedora (1 package)", try summary(a, &.{ "debian", "ubuntu", "fedora" }, 1));
}

fn list(ctx: *const Ctx) !void {
    const repos = try repo.load(ctx);
    if (repos.len == 0) {
        ui.info("no apt or dnf repos added yet", .{});
        ui.plain("{s}", .{usage});
        return;
    }
    const opened = try repo.openAll(ctx);
    for (repos) |r| {
        var count: usize = 0;
        for (opened) |o| if (mem.eql(u8, o.repo.name, r.name)) {
            var it: usize = 0;
            while (repo.names(o, &it)) |_| count += 1;
        };
        ui.plain("{s}  {s}  {s} {s} {s}  ({d} packages{s})", .{ r.name, @tagName(r.kind), r.url, r.suite, r.components, count, switch (r.from) {
            .added => "",
            .file => ", from your repos file",
            .default => ", built in",
            .auto => ", latest",
        } });
    }
}

fn syncAll(ctx: *const Ctx, args: []const []const u8) !void {
    const s = try Sync.start(ctx, if (args.len > 0) args[0] else null);
    if (tui.screenAvailable(ctx)) s.waitBar();
    if (s.finish()) return error.CommandFailed;
}

fn remove(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) {
        ui.err("which repo?  e.g.  mt repo remove microsoft", .{});
        return error.BadArgs;
    }
    var keep: std.ArrayList(repo.Repo) = .empty;
    var found = false;
    for (try repo.load(ctx)) |r| {
        if (!mem.eql(u8, r.name, args[0])) {
            try keep.append(ctx.arena, r);
        } else if (r.from != .added) {
            ui.err("{s}", .{try whereFrom(ctx, r)});
            return error.BadArgs;
        } else found = true;
    }
    if (!found) {
        ui.err("no repo called {s}", .{args[0]});
        return error.NotFound;
    }
    try repo.save(ctx, keep.items);
    Io.Dir.cwd().deleteFile(ctx.io, try repo.keyPath(ctx, args[0])) catch {};
    Io.Dir.cwd().deleteTree(ctx.io, try ctx.path("{s}/repos/{s}", .{ ctx.cache_dir, args[0] })) catch {};
    Io.Dir.cwd().deleteFile(ctx.io, try ctx.path("{s}/repos/{s}.tdb", .{ ctx.cache_dir, args[0] })) catch {};
    ui.success("removed {s}; packages you installed from it stay installed", .{args[0]});
}

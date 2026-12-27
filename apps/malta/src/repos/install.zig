const std = @import("std");
const Io = std.Io;
const mem = std.mem;
const Ctx = @import("../ctx.zig").Ctx;
const ui = @import("../ui/mod.zig");
const Origins = @import("../core/origins.zig").Origins;
const deb = @import("../core/deb.zig");
const rpm = @import("../core/rpm.zig");
const translate = @import("../translate/arch.zig");
const pkg = @import("../translate/pkg.zig");
const needs = @import("../translate/needs.zig");
const tui = @import("../tui/mod.zig");
const repo = @import("repo.zig");

pub const Item = struct { rec: repo.Rec, arch_name: []const u8, dep: bool, path: []const u8 = "", result: ?pkg.Result = null };
const Defs = struct { list: ?[]const []const u8 = null };

pub const Chain = struct {
    gpa: mem.Allocator,
    arch: *translate.Arch,
    opened: []const repo.Opened,
    items: std.ArrayList(Item) = .empty,
    unmatched: std.ArrayList([]const u8) = .empty,
    from_arch: std.ArrayList([]const u8) = .empty,
    defs: std.StringHashMapUnmanaged(Defs) = .empty,
    scope: []const u8 = "",

    pub fn add(self: *Chain, r: repo.Rec, dep: bool) ![]const u8 {
        for (self.items.items) |it| if (mem.eql(u8, it.rec.name, r.name) and mem.eql(u8, it.rec.repo, r.repo)) return it.arch_name;
        const n = try repo.archNameOf(self.gpa, r);
        try self.items.append(self.gpa, .{ .rec = r, .arch_name = n, .dep = dep });
        return n;
    }

    fn fromArch(self: *Chain, w: pkg.Want) !?[]const u8 {
        const v = (try self.arch.resolve(w)) orelse return null;
        for (self.items.items) |it| if (mem.eql(u8, it.arch_name, v)) return null;
        return v;
    }

    pub fn resolve(self: *Chain, w: pkg.Want) !?[]const u8 {
        if (try self.fromArch(w)) |v| return v;
        var kind: ?repo.Kind = null;
        for (self.opened) |o| if (mem.eql(u8, o.repo.name, self.scope)) {
            kind = o.repo.kind;
        };
        for ([_]bool{ true, false }) |own| for (w.keys) |k| for (self.opened) |o| {
            if (mem.eql(u8, o.repo.name, self.scope) != own or (!own and o.repo.kind != kind)) continue;
            const name = o.db.get(k) orelse continue;
            const r = o.get(name) orelse continue;
            return try self.add(r, true);
        };
        return null;
    }

    pub fn layout(self: *Chain) pkg.Layout {
        return self.arch.layout();
    }

    fn inChain(self: *const Chain, key: []const u8) bool {
        for (self.opened) |o| {
            const name = o.db.get(key) orelse continue;
            for (self.items.items) |it| if (mem.eql(u8, it.rec.repo, o.repo.name) and mem.eql(u8, it.rec.name, name)) return true;
        }
        return false;
    }

    fn archDefs(self: *Chain, library: []const u8) !?[]const []const u8 {
        if (self.defs.get(library)) |d| return d.list;
        var list: ?[]const []const u8 = null;
        const io = self.arch.src.io;
        const path = try std.fmt.allocPrint(self.gpa, "/usr/lib/{s}", .{library});
        if (Io.Dir.cwd().statFile(io, path, .{})) |st| {
            if (st.size > 0 and st.size <= 64 << 20) {
                if (Io.Dir.cwd().openFile(io, path, .{})) |f| {
                    defer f.close(io);
                    list = needs.definitions(io, self.gpa, f, 0, st.size) catch null;
                } else |_| {}
            }
        } else |_| {}
        try self.defs.put(self.gpa, try self.gpa.dupe(u8, library), .{ .list = list });
        return list;
    }

    pub fn versionMismatch(self: *Chain, library: []const u8, versions: []const []const u8) !?pkg.VersionMismatch {
        if (versions.len == 0 or library.len == 0 or mem.findScalar(u8, library, '/') != null) return null;
        const so = try needs.soKey(self.gpa, library);
        const norm = try needs.normLib(self.gpa, library);
        if (self.inChain(so) or self.inChain(norm)) return null;
        const provider = self.arch.lookup(so) orelse self.arch.lookup(norm) orelse return null;
        const defs = (try self.archDefs(library)) orelse return null;
        for (versions) |v| {
            var found = false;
            for (defs) |d| if (mem.eql(u8, d, v)) {
                found = true;
                break;
            };
            if (!found) return .{ .library = library, .version = v, .arch_package = provider };
        }
        return null;
    }

    fn note(list: *std.ArrayList([]const u8), gpa: mem.Allocator, s: []const u8) !void {
        for (list.items) |x| if (mem.eql(u8, x, s)) return;
        try list.append(gpa, s);
    }

    pub fn plan(self: *Chain) !void {
        var i: usize = 0;
        while (i < self.items.items.len) : (i += 1) {
            const r = self.items.items[i].rec;
            self.scope = r.repo;
            for (try repo.clausesOf(self.gpa, r)) |c| {
                var hit: ?[]const u8 = null;
                var from_arch = false;
                for (c.alts) |w| {
                    if (try self.fromArch(w)) |v| {
                        hit = v;
                        from_arch = true;
                        break;
                    }
                }
                if (hit == null) for (c.alts) |w| {
                    if (try self.resolve(w)) |v| {
                        hit = v;
                        break;
                    }
                };
                if (hit) |h| {
                    if (from_arch and (self.arch.local == null or !self.arch.local.?.contains(h))) try note(&self.from_arch, self.gpa, h);
                } else try note(&self.unmatched, self.gpa, c.text);
            }
        }
    }
};

pub fn run(ctx: *const Ctx, origins: *Origins, arch: *translate.Arch, opened: []const repo.Opened, targets: []const repo.Rec) !void {
    var chain: Chain = .{ .gpa = ctx.arena, .arch = arch, .opened = opened };
    for (targets) |t| _ = try chain.add(t, false);
    try chain.plan();

    var total: u64 = 0;
    var np: usize = 0;
    for (chain.items.items) |it| {
        total += it.rec.size;
        np = @max(np, it.arch_name.len);
    }
    for (chain.items.items, 0..) |it, i| {
        var sb: [32]u8 = undefined;
        const pos: ui.Row = if (i == 0) .top else if (i + 1 == chain.items.items.len) .end else .mid;
        const args = .{ .n = it.arch_name, .np = np, .v = it.rec.version, .s = ui.size(&sb, it.rec.size), .r = it.rec.repo, .k = @tagName(it.rec.kind) };
        if (it.dep) ui.row(pos, "{[n]s: <[np]}  {[v]s}  {[s]s: >9}  {[r]s} ({[k]s} repo)", args) else ui.rowAccent(pos, "{[n]s: <[np]}  {[v]s}  {[s]s: >9}  {[r]s} ({[k]s} repo)", args);
    }
    var tb: [32]u8 = undefined;
    ui.info("{d} package{s}, {s} from added repos, converted for pacman", .{ chain.items.items.len, if (chain.items.items.len == 1) "" else "s", ui.size(&tb, total) });
    if (chain.from_arch.items.len > 0) ui.dim("needs from Arch: {s}", .{try mem.join(ctx.arena, ", ", chain.from_arch.items)});
    if (chain.unmatched.items.len > 0) ui.warn("no match in Arch or your repos for: {s} (left out, the app may need them)", .{try mem.join(ctx.arena, ", ", chain.unmatched.items)});
    var names: std.ArrayList([]const u8) = .empty;
    for (targets) |t| try names.append(ctx.arena, t.name);
    if (!ctx.confirm("Install {s}?", .{try mem.join(ctx.arena, ", ", names.items)}, true)) return;

    if (tui.screenAvailable(ctx)) try ctx.cacheSudo();
    var p = tui.Progress.begin(ctx, "malta · installing packages", chain.items.items.len);
    defer p.end();

    var keys: std.StringHashMapUnmanaged([]const u8) = .empty;
    const planned = chain.items.items.len;
    var i: usize = 0;
    while (i < chain.items.items.len) : (i += 1) {
        const r = chain.items.items[i].rec;
        if (i >= planned) ui.info("its libraries also need {s} from {s}", .{ r.name, r.repo });
        const dir = try ctx.path("{s}/repos/{s}/pkgs", .{ ctx.cache_dir, r.repo });
        const file = try ctx.path("{s}/{s}", .{ dir, std.fs.path.basename(r.url) });
        if (repo.checkFile(ctx.io, file, r.sha256, r.size)) |_| {} else |_| {
            p.step("downloading {s} from {s}", .{ r.name, r.repo });
            repo.fetch(ctx, r.url, file) catch {
                ui.err("couldn't download {s}", .{r.url});
                return error.NetworkFailed;
            };
            repo.checkFile(ctx.io, file, r.sha256, r.size) catch {
                Io.Dir.cwd().deleteFile(ctx.io, file) catch {};
                ui.err("{s} doesn't match the checksum in {s}'s signed index, not installing it", .{ r.name, r.repo });
                return error.BadChecksum;
            };
        }
        const work = try ctx.path("{s}/repos/{s}/out/{s}", .{ ctx.cache_dir, r.repo, r.name });
        Io.Dir.cwd().deleteTree(ctx.io, work) catch {};
        try Io.Dir.cwd().createDirPath(ctx.io, work);
        chain.scope = r.repo;
        var layout = chain.layout();
        layout.skip_present = chain.items.items[i].dep;
        const res = switch (r.kind) {
            .deb => deb.convert(ctx.io, ctx.arena, file, work, layout, &chain),
            .rpm => blk: {
                const gop = try keys.getOrPut(ctx.arena, r.repo);
                if (!gop.found_existing) {
                    const from = for (opened) |o| {
                        if (mem.eql(u8, o.repo.name, r.repo)) break o.repo;
                    } else return error.NotFound;
                    gop.value_ptr.* = try repo.keyring(ctx.arena, try repo.readKey(ctx, from));
                }
                const o = try rpm.open(ctx.io, ctx.arena, file);
                rpm.verifySignature(o, gop.value_ptr.*, Io.Clock.real.now(ctx.io).toSeconds()) catch |e| {
                    ui.err("{s}'s package signature didn't check out with {s}'s key ({s}), not installing it", .{ r.name, r.repo, @errorName(e) });
                    return error.BadSignature;
                };
                break :blk rpm.convert(ctx.io, ctx.arena, file, work, layout, &chain);
            },
        } catch |e| {
            ui.err("could not convert {s} ({s})", .{ r.name, @errorName(e) });
            return error.BadPackage;
        };
        chain.items.items[i].path = res.path;
        chain.items.items[i].result = res;
        if (res.mismatch) |m| {
            ui.err("can't install {s}: {s} needs {s} version {s}, which Arch's {s} doesn't provide", .{ try mem.join(ctx.arena, ", ", names.items), res.name, m.library, m.version, m.arch_package });
            ui.dim("    the distro's build is newer than Arch's; try another repo", .{});
            return error.IncompatibleLibrary;
        }
        if (res.unmatched.len > 0) ui.warn("{s}: no match for {s}", .{ res.name, try mem.join(ctx.arena, ", ", res.unmatched) });
        if (res.present > 0) ui.dim("{s}: left out {d} file{s} your system already has", .{ res.name, res.present, if (res.present == 1) "" else "s" });
        if (res.skipped_scripts.len > 0) ui.warn("{s}: skipped scripts that need an interpreter Arch can't run: {s}", .{ res.name, try mem.join(ctx.arena, ", ", res.skipped_scripts) });
        p.finishStep();
    }

    var argv: std.ArrayList([]const u8) = .empty;
    try argv.appendSlice(ctx.arena, &.{ ctx.pacman, "-U", "--noconfirm" });
    for (chain.items.items) |it| try argv.append(ctx.arena, it.path);
    p.runPacman(argv.items) catch |e| {
        if (e == error.CommandFailed) p.fail();
        return e;
    };
    var deps: std.ArrayList([]const u8) = .empty;
    try deps.appendSlice(ctx.arena, &.{ ctx.pacman, "-D", "--asdeps" });
    for (chain.items.items) |it| if (it.dep) try deps.append(ctx.arena, it.result.?.name);
    if (deps.items.len > 3) {
        p.label = "";
        p.run(try ctx.rootArgv(deps.items), null) catch {};
    }
    p.end();
    if (ctx.dry_run) return;
    for (chain.items.items) |it| {
        const res = it.result.?;
        try origins.set(.{ .name = res.name, .source = if (it.rec.kind == .deb) .deb else .rpm, .version = res.version, .path = try ctx.path("{s}/{s}", .{ it.rec.repo, it.rec.name }) });
        if (!it.dep) ui.success("installed {s} {s} ({s} {s} repo)", .{ res.name, res.version, it.rec.repo, @tagName(it.rec.kind) });
    }
    const n_deps = chain.items.items.len - targets.len;
    if (n_deps > 0) ui.dim("plus {d} dependenc{s} from your repos", .{ n_deps, if (n_deps == 1) "y" else "ies" });
}

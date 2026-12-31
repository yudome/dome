const std = @import("std");
const Ctx = @import("../ctx.zig").Ctx;
const Out = @import("../ctx.zig").Out;
const writeJson = @import("../ctx.zig").writeJson;
const mf = @import("../core/manifest.zig");
const apply = @import("../core/apply.zig");
const system = @import("../core/system.zig");
const files = @import("../core/files.zig");
const index = @import("../core/index.zig");
const ui = @import("../ui/mod.zig");
const screen = @import("../tui/screen.zig");
const packages = @import("packages.zig");
const featurecli = @import("features.zig");
const catalog = @import("../core/catalog.zig");
const bad = packages.bad;

const State = enum { active, pending, removing };

const Row = struct {
    name: []const u8,
    version: []const u8,
    source: []const u8,
    scope: []const u8,
    state: State,
};

fn rows(ctx: *const Ctx) ![]Row {
    const idx = try index.cached(ctx);
    const t: apply.Target = try .user(ctx);
    var out: std.ArrayList(Row) = .empty;
    if (!ctx.system) try scopeRows(ctx, &out, idx, "user", try apply.load(ctx, t.manifest), try t.active(ctx));
    try scopeRows(ctx, &out, idx, "system", try apply.load(ctx, try system.manifestPath(ctx)), try system.active(ctx));
    std.mem.sort(Row, out.items, {}, struct {
        fn lt(_: void, a: Row, b: Row) bool {
            return std.mem.order(u8, a.name, b.name) == .lt;
        }
    }.lt);
    return out.items;
}

fn scopeRows(ctx: *const Ctx, out: *std.ArrayList(Row), idx: index.Index, scope: []const u8, wanted: mf.Manifest, now: mf.Manifest) !void {
    for ([_]struct { mf.Kind, index.Source }{ .{ .packages, .nixpkgs }, .{ .flatpaks, .flathub } }) |k| {
        for (wanted.get(k[0])) |n| try out.append(ctx.arena, .{
            .name = n,
            .version = if (idx.find(k[1], n)) |h| h.version else "",
            .source = @tagName(k[1]),
            .scope = scope,
            .state = if (mf.contains(now.get(k[0]), n)) .active else .pending,
        });
        for (now.get(k[0])) |n| if (!mf.contains(wanted.get(k[0]), n)) try out.append(ctx.arena, .{ .name = n, .version = "", .source = @tagName(k[1]), .scope = scope, .state = .removing });
    }
}

pub fn list(ctx: *const Ctx, args: []const []const u8) !void {
    var names_only = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--names") or std.mem.eql(u8, a, "-n")) names_only = true else return bad("unknown option for list: {s}", .{a});
    }
    const all = try rows(ctx);
    if (ctx.json) return writeJson(ctx, all);
    var out: Out = .init(ctx);
    var width: usize = 0;
    for (all) |r| width = @max(width, r.name.len);
    for (all) |r| {
        if (names_only) {
            try out.print("{s}\n", .{r.name});
            continue;
        }
        try out.styled(.bold, r.name, width + 2);
        try out.styled(.green, if (r.version.len > 0) r.version else "-", 14);
        try out.print(" ", .{});
        try out.styled(ui.sourceStyle(r.source), r.source, 9);
        try out.print("{s:<8}", .{r.scope});
        if (r.state != .active) try out.styled(.yellow, if (r.state == .pending) "pending" else "until applied", 0);
        try out.print("\n", .{});
    }
    try out.flush();
    if (!names_only) ui.dim("{d} installed through malta", .{all.len});
}

pub fn items(ctx: *const Ctx) ![]screen.Item {
    const all = try rows(ctx);
    const out = try ctx.arena.alloc(screen.Item, all.len);
    for (all, out) |r, *it| it.* = .{ .label = r.name, .tag = r.source, .detail = try ctx.path("{s}  {s}", .{ r.version, r.scope }) };
    return out;
}

const Found = struct {
    name: []const u8,
    version: []const u8,
    description: []const u8,
    license: []const u8 = "",
    flags: []const u8 = "",
    source: index.Source,
    scope: []const u8,
    installed: bool,
};

const shown = 60;

pub fn search(ctx: *const Ctx, args: []const []const u8) !void {
    var terms: std.ArrayList([]const u8) = .empty;
    var only: ?index.Source = null;
    var menu = true;
    var all = false;
    const Flag = enum { @"--plain", @"--all", @"--flatpak", @"--nix", @"--features", @"--options" };
    for (args) |a| {
        if (std.meta.stringToEnum(Flag, a)) |f| switch (f) {
            .@"--plain" => menu = false,
            .@"--all" => all = true,
            .@"--flatpak" => only = .flathub,
            .@"--nix" => only = .nixpkgs,
            .@"--features" => only = .feature,
            .@"--options" => only = .option,
        } else if (a.len > 0 and a[0] == '-') {
            return bad("unknown option for search: {s}", .{a});
        } else if (a.len > 0) try terms.append(ctx.arena, a);
    }
    if (terms.items.len == 0) return bad("what should I search for?  e.g.  mt search firefox", .{});
    const hits = try find(ctx, try index.load(ctx, only), terms.items, only);
    if (ctx.json) return writeJson(ctx, hits);
    const what = try std.mem.join(ctx.arena, " ", terms.items);
    if (hits.len == 0) {
        ui.warn("nothing found for \"{s}\"", .{what});
        return error.Failed;
    }
    if (menu and screen.available(ctx)) {
        const list_items = try toItems(ctx, hits);
        if (try screen.pick(ctx, try ctx.path("Search \"{s}\"", .{what}), "install", list_items) == .cancelled) return;
        var names: std.ArrayList([]const u8) = .empty;
        var switches: std.ArrayList([]const u8) = .empty;
        for (list_items) |it| if (it.on) {
            if (std.mem.eql(u8, it.tag, "feature")) try switches.append(ctx.arena, it.label) else if (!std.mem.eql(u8, it.tag, "option")) try names.append(ctx.arena, try ctx.path("{s}/{s}", .{ it.tag, it.label }));
        };
        if (switches.items.len > 0) try featurecli.change(ctx, switches.items, true);
        if (names.items.len > 0) return packages.install(ctx, names.items);
        return;
    }
    var out: Out = .init(ctx);
    for (hits[0..if (all) hits.len else @min(shown, hits.len)]) |h| {
        try out.styled(ui.sourceStyle(@tagName(h.source)), @tagName(h.source), 0);
        try out.print("/", .{});
        try out.styled(.bold, h.name, 0);
        try out.print(" ", .{});
        try out.styled(.green, h.version, 0);
        if (h.installed) try out.styled(.cyan, if (h.source == .feature) " [on]" else " [installed]", 0);
        if (h.license.len > 0) try out.styled(.dim, try ctx.path("  {s}", .{h.license}), 0);
        if (h.flags.len > 0) try out.styled(.yellow, try ctx.path("  {s}", .{h.flags}), 0);
        try out.print("\n", .{});
        if (h.description.len > 0) try out.print("    {s}\n", .{h.description});
    }
    try out.flush();
    if (!all and hits.len > shown) ui.dim("    {d} found, the best {d} are shown (--all for the rest)", .{ hits.len, shown }) else ui.dim("    {d} found", .{hits.len});
    ui.dim("    install with: mt install <name>  (nixpkgs goes to your user, flathub to the system)", .{});
}

pub fn find(ctx: *const Ctx, idx: index.Index, terms: []const []const u8, only: ?index.Source) ![]Found {
    const mine = try apply.load(ctx, (try apply.Target.user(ctx)).manifest);
    const ours = try apply.load(ctx, try system.manifestPath(ctx));
    const hits = try idx.search(ctx.arena, terms, only);
    const out = try ctx.arena.alloc(Found, hits.len);
    const cat = try catalog.load(ctx);
    for (hits, out) |h, *o| o.* = .{
        .name = h.name,
        .version = h.version,
        .description = h.description,
        .license = h.license,
        .flags = h.flags,
        .source = h.source,
        .scope = h.source.scope(),
        .installed = switch (h.source) {
            .flathub => mf.contains(ours.flatpaks, h.name),
            .nixpkgs => mf.contains(mine.packages, h.name) or mf.contains(ours.packages, h.name),
            .feature => if (cat) |c| if (c.find(h.name)) |e| c.effective(e, ours).?.enabled() else false else false,
            .option => false,
        },
    };
    return out;
}

pub fn toItems(ctx: *const Ctx, hits: []const Found) ![]screen.Item {
    const out = try ctx.arena.alloc(screen.Item, hits.len);
    var n: usize = 0;
    for (hits) |h| if (h.source != .option) {
        out[n] = .{
            .label = h.name,
            .tag = @tagName(h.source),
            .detail = try ctx.path("{s}{s}  {s}{s}{s}", .{ h.version, if (h.installed) " [installed]" else "", h.license, if (h.flags.len > 0) " [" else "", if (h.flags.len > 0) try ctx.path("{s}] ", .{h.flags}) else h.description }),
        };
        n += 1;
    };
    return out[0..n];
}

const Details = struct {
    name: []const u8 = "",
    version: []const u8 = "",
    description: []const u8 = "",
    homepage: []const u8 = "",
    license: []const u8 = "",
    command: []const u8 = "",
    unfree: bool = false,
    broken: bool = false,
    source: index.Source = .nixpkgs,
    scope: []const u8 = "user",
    installed: bool = false,
};

const describe =
    \\p: let
    \\  m = p.meta or { };
    \\  many = x: if builtins.isList x then x else [ x ];
    \\  text = x:
    \\    if builtins.isString x then x
    \\    else if x ? licenses then builtins.concatStringsSep " ${x.operator or "OR"} " (map text x.licenses)
    \\    else x.fullName or x.shortName or "";
    \\in {
    \\  version = p.version or "";
    \\  description = m.description or "";
    \\  homepage = builtins.concatStringsSep " " (many (m.homepage or [ ]));
    \\  license = builtins.concatStringsSep ", " (map text (many (m.license or [ ])));
    \\  command = m.mainProgram or "";
    \\  unfree = m.unfree or false;
    \\  broken = m.broken or false;
    \\}
;

pub fn info(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len == 0) return bad("which package?  e.g.  mt info ripgrep", .{});
    const mine = try apply.load(ctx, (try apply.Target.user(ctx)).manifest);
    const ours = try apply.load(ctx, try system.manifestPath(ctx));
    var all: std.ArrayList(Details) = .empty;
    var missing = false;
    for (args) |arg| {
        const kind, const name = try packages.classify(arg);
        var d: Details = .{};
        if (kind == .flatpaks) {
            const h = (try index.load(ctx, .flathub)).find(.flathub, name) orelse {
                ui.err("'{s}' isn't on Flathub", .{name});
                missing = true;
                continue;
            };
            d = .{ .version = h.version, .description = h.description, .homepage = try ctx.path("https://flathub.org/apps/{s}", .{name}), .source = .flathub, .scope = "system", .installed = mf.contains(ours.flatpaks, name) };
        } else {
            try ctx.needEtc();
            const r = try ctx.capture(try ctx.nix(&.{ "eval", "--impure", "--json", "-f", try ctx.path("{s}/nixpkgs", .{ctx.etc}), name, "--apply", describe }));
            if (r.code != 0) {
                ui.err("'{s}' isn't in the pinned nixpkgs", .{name});
                if (ctx.verbose) ui.plain("{s}", .{r.stderr});
                try packages.suggest(ctx, &.{name});
                missing = true;
                continue;
            }
            d = try std.json.parseFromSliceLeaky(Details, ctx.arena, r.stdout, .{});
            d.installed = mf.contains(mine.packages, name) or mf.contains(ours.packages, name);
        }
        d.name = name;
        try all.append(ctx.arena, d);
    }
    if (ctx.json) {
        try writeJson(ctx, all.items);
    } else {
        var out: Out = .init(ctx);
        for (all.items, 0..) |d, i| {
            if (i > 0) try out.print("\n", .{});
            try out.field("Name", d.name);
            try out.field("Version", d.version);
            try out.field("Source", try ctx.path("{t} ({s})", .{ d.source, d.scope }));
            try out.field("Installed", if (d.installed) "yes" else "no");
            try out.field("Description", d.description);
            try out.field("Command", d.command);
            try out.field("Homepage", d.homepage);
            try out.field("License", d.license);
            if (d.unfree) try out.field("Unfree", "yes; the user scope needs NIXPKGS_ALLOW_UNFREE=1");
            if (d.broken) try out.field("Broken", "yes, nixpkgs marks it as not building");
        }
        try out.flush();
    }
    if (missing) return error.Failed;
}

pub fn config(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("mt config takes no arguments", .{});
    const t: apply.Target = try .user(ctx);
    const Scope = struct { path: []const u8, manifest: mf.Manifest, active: mf.Manifest };
    const all: struct { nixpkgs: []const u8, flake: []const u8, user: Scope, system: Scope } = .{
        .nixpkgs = files.real(ctx, try ctx.path("{s}/nixpkgs", .{ctx.etc})) orelse "",
        .flake = try ctx.flakeDir(),
        .user = .{ .path = t.manifest, .manifest = try apply.load(ctx, t.manifest), .active = try t.active(ctx) },
        .system = .{ .path = try system.manifestPath(ctx), .manifest = try apply.load(ctx, try system.manifestPath(ctx)), .active = try system.active(ctx) },
    };
    if (ctx.json) return writeJson(ctx, all);
    var out: Out = .init(ctx);
    try out.field("nixpkgs", all.nixpkgs);
    try out.field("flake", all.flake);
    for ([_]struct { []const u8, Scope }{ .{ "user", all.user }, .{ "system", all.system } }) |s| {
        const waiting = !(try mf.diff(ctx.arena, s[1].active, s[1].manifest)).isEmpty();
        try out.print("\n", .{});
        try out.field(s[0], try ctx.path("{s}{s}", .{ s[1].path, if (waiting) "  (has pending changes)" else "" }));
        try out.print("{s}", .{try mf.format(ctx.arena, s[1].manifest)});
    }
    try out.flush();
}

pub fn generations(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt generations [--system] [--json]", .{});
    const all = if (ctx.system)
        try apply.generations(ctx, ctx.system_profile, "etc/dome/malta/active.json")
    else
        try apply.generations(ctx, (try apply.Target.user(ctx)).profile, "share/malta/manifest.json");
    if (ctx.json) return writeJson(ctx, all);
    if (all.len == 0) return ui.info("no generations yet", .{});
    var out: Out = .init(ctx);
    for (all) |g| {
        try out.styled(if (g.current) .green else .dim, if (g.current) "● " else "○ ", 0);
        try out.styled(.bold, try ctx.path("{d}", .{g.generation}), 5);
        try out.print("{s}", .{g.date});
        for ([_][]const []const u8{ g.packages, g.flatpaks }) |names| for (names) |n| try out.print("  {s}", .{n});
        for (g.features) |f| try out.print("  {s}={s}", .{ f.key, f.value });
        try out.print("\n", .{});
    }
    try out.flush();
}

pub fn rollback(ctx: *const Ctx, args: []const []const u8) !void {
    if (args.len > 0) return bad("use: mt rollback [--system]; it goes back one generation", .{});
    const t: apply.Target = try .user(ctx);
    const profile = if (ctx.system) ctx.system_profile else t.profile;
    const all = try apply.generations(ctx, profile, if (ctx.system) "etc/dome/malta/active.json" else "share/malta/manifest.json");
    var to: ?apply.Generation = null;
    var from: ?apply.Generation = null;
    for (all) |g| if (g.current) {
        from = g;
        break;
    } else {
        to = g;
    };
    if (from == null or to == null) {
        ui.err("there is no older {s} generation to go back to", .{if (ctx.system) "system" else "user"});
        return error.Failed;
    }
    const d = try mf.diff(ctx.arena, asManifest(from.?), asManifest(to.?));
    ui.info("going back from generation {d} to {d} ({s})", .{ from.?.generation, to.?.generation, to.?.date });
    for (std.enums.values(mf.Kind)) |k| {
        for (d.add.get(k)) |n| ui.plain("  + {s}", .{n});
        for (d.remove.get(k)) |n| ui.plain("  - {s}", .{n});
    }
    for (d.remove.features) |f| ui.plain("  - {s}  {s}", .{ f.key, try mf.featureText(ctx.arena, f.value) });
    for (d.add.features) |f| ui.plain("  + {s}  {s}", .{ f.key, try mf.featureText(ctx.arena, f.value) });
    if (ctx.dry_run) return ui.info("dry run, nothing changed", .{});
    if (!ctx.confirm("Go back?", .{})) return;
    if (ctx.system) try system.ask(ctx, .rollback) else try apply.rollback(ctx, t);
    ui.success("back on generation {d}", .{to.?.generation});
}

fn asManifest(g: apply.Generation) mf.Manifest {
    var features: std.ArrayList(mf.Feature) = .empty;
    for (g.features) |row| {
        const value: mf.FeatureValue = if (std.mem.eql(u8, row.value, "true"))
            .{ .flag = true }
        else if (std.mem.eql(u8, row.value, "false"))
            .{ .flag = false }
        else
            .{ .text = row.value };
        features.append(std.heap.page_allocator, .{ .key = row.key, .value = value }) catch {};
    }
    return .{ .packages = g.packages, .flatpaks = g.flatpaks, .features = features.items };
}

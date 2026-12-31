const std = @import("std");
const Io = std.Io;
const eql = std.mem.eql;
const find = std.mem.find;

var io: Io = undefined;
var gpa: std.mem.Allocator = undefined;
var env: *std.process.Environ.Map = undefined;
var root: []const u8 = undefined;
var mt: []const u8 = undefined;
var failed: usize = 0;
var passed: usize = 0;

pub fn main(init: std.process.Init) !u8 {
    io = init.io;
    gpa = init.arena.allocator();
    env = init.environ_map;
    const args = try init.minimal.args.toSlice(gpa);
    const Fake = enum { nix, @"nixos-rebuild", flatpak, sudo, pkexec };
    if (std.meta.stringToEnum(Fake, std.fs.path.basename(args[0]))) |f| {
        root = env.get("FAKE").?;
        try append("calls", fmt("{s}\n", .{try std.mem.join(gpa, " ", args)}));
        return switch (f) {
            .nix => nix(args[3..]),
            .@"nixos-rebuild" => rebuild(args[1..]),
            .flatpak => flatpak(),
            .sudo, .pkexec => sudo(args[1..]),
        };
    }

    if (std.os.linux.geteuid() == 0) {
        std.debug.print("these checks need a normal user: root ignores the test paths\n", .{});
        return 1;
    }
    mt = try Io.Dir.cwd().realPathFileAlloc(io, args[1], gpa);
    const self = try Io.Dir.cwd().realPathFileAlloc(io, "/proc/self/exe", gpa);
    const tmp = env.get("TMPDIR") orelse "/tmp";
    root = fmt("{s}/malta-test-{d}", .{ tmp, std.os.linux.getpid() });
    try Io.Dir.cwd().createDirPath(io, path("bin"));
    defer Io.Dir.cwd().deleteTree(io, root) catch {};
    for (std.meta.fieldNames(Fake)) |n| try Io.Dir.cwd().symLink(io, self, path(fmt("bin/{s}", .{n})), .{});
    try env.put("FAKE", root);
    try env.put("PATH", fmt("{s}/bin:{s}", .{ root, env.get("PATH") orelse "/usr/bin:/bin" }));
    try env.put("HOME", path("home"));
    try env.put("NO_COLOR", "1");
    try env.put("MALTA_ETC", path("etc"));
    try env.put("MALTA_SYSTEM_PROFILE", path("sys/system"));
    try env.put("MALTA_REVISIONS", path("revisions"));
    for ([_][]const u8{ "CONFIG", "STATE", "CACHE" }) |k| try env.put(fmt("XDG_{s}_HOME", .{k}), path(k));

    const checks = .{ install, uninstall, failedBuild, failedSwitch, interrupted, concurrent, rollback, dryRun, badNames, newerManifest, systemScope, systemFailures, systemInterrupted, systemConcurrent, boundary, updates, searching, featuresAndStage, planning, temp, misc };
    inline for (checks) |c| {
        try reset();
        c() catch |e| check(false, "stopped with {t}", .{e});
    }
    std.debug.print("{d} passed, {d} failed\n", .{ passed, failed });
    return @intFromBool(failed > 0);
}

fn reset() !void {
    const cwd = Io.Dir.cwd();
    for ([_][]const u8{ "CONFIG", "STATE", "CACHE", "etc", "sys", "machine", "store", "calls", "started", "revisions" }) |d| try cwd.deleteTree(io, path(d));
    for ([_][]const u8{ "etc/nixpkgs", "sys", "machine/.git", "machine/hosts", "store" }) |d| try cwd.createDirPath(io, path(d));
    try write("etc/env.nix", "");
    try write("etc/index.nix", "");
    try write("etc/options.nix", "");
    try write("etc/catalog.json",
        \\{"version":1,"edition":"dome","features":[
        \\{"key":"desktop","title":"Desktop","description":"graphical session","type":"bool","values":[],"default":true,"value":true,"requires":[],"restart":"reboot","blocked":null,"chosen":false},
        \\{"key":"features.gaming","title":"Gaming","description":"games","type":"bool","values":[],"default":false,"value":false,"requires":["desktop"],"restart":"none","blocked":null,"chosen":false},
        \\{"key":"features.gaming.steam","title":"Steam","description":"store","type":"bool","values":[],"default":false,"value":false,"requires":["features.gaming"],"restart":"none","blocked":null,"chosen":false},
        \\{"key":"performance.kernel","title":"Kernel","description":"kernel","type":"choice","values":["zen","stock"],"default":"zen","value":"zen","requires":[],"restart":"reboot","blocked":null,"chosen":false}
        \\]}
    );
    try write("etc/flake", path("machine"));
    try write("machine/flake.nix", "{}");
    try write("machine/hosts/pc.nix", "{}");
    try write("machine/.git/HEAD", "x");
    try write("calls", "");
}

const user = "CONFIG/malta/manifest.json";
const profile = "STATE/malta/profile";
const active = profile ++ "/share/malta/manifest.json";

fn install() !void {
    const r = m(&.{ "-y", "install", "hello", "nerd-fonts.meslo-lg" });
    check(r.code == 0, "install works: {s}", .{r.err});
    check(has(user, "nerd-fonts.meslo-lg") and has(active, "\"hello\""), "both packages are wanted and active", .{});
    check(find(u8, get("calls"), "sudo") == null, "the user scope never asks for root", .{});
    check(m(&.{ "-y", "install", "tree" }).code == 0 and has(active, "hello") and has(active, "tree"), "a second install keeps the first", .{});
    const again = m(&.{ "-y", "install", "tree" });
    check(find(u8, again.err, "nothing to do") != null, "installing twice does nothing", .{});
    const l = m(&.{ "list", "--json" });
    const rows = try std.json.parseFromSliceLeaky([]struct { name: []const u8, version: []const u8, source: []const u8, scope: []const u8, state: []const u8 }, gpa, l.out, .{});
    check(rows.len == 3 and eql(u8, rows[0].name, "hello") and eql(u8, rows[0].state, "active"), "list --json", .{});
}

fn uninstall() !void {
    _ = m(&.{ "-y", "install", "hello", "tree" });
    const r = m(&.{ "-y", "rm", "hello" });
    check(r.code == 0 and !has(user, "hello") and !has(active, "hello") and has(active, "tree"), "uninstall removes one: {s}", .{r.err});
    check(m(&.{ "-y", "rm", "hello" }).code == 1, "uninstalling what isn't there fails", .{});
}

fn failedBuild() !void {
    _ = m(&.{ "-y", "install", "hello" });
    const before = snapshot();
    const r = m(&.{ "-y", "install", "nosuch" });
    check(r.code == 1 and find(u8, r.err, "nothing changed") != null, "a failed build is reported", .{});
    check(eql(u8, before, snapshot()), "a failed build leaves manifest and profile alone", .{});
    check(!exists("CONFIG/malta/.candidate.json"), "the candidate is cleaned up", .{});
}

fn failedSwitch() !void {
    _ = m(&.{ "-y", "install", "hello" });
    const before = snapshot();
    const r = with("FAIL_SWITCH", "1", &.{ "-y", "install", "tree" });
    check(r.code == 1 and eql(u8, before, snapshot()), "a failed profile switch puts the manifest back", .{});
}

fn interrupted() !void {
    _ = m(&.{ "-y", "install", "hello" });
    const before = snapshot();
    try killWhileBuilding(&.{ "-y", "install", "tree" });
    check(eql(u8, before, snapshot()), "killing mt while it builds changes nothing", .{});
    check(m(&.{ "-y", "install", "figlet" }).code == 0 and has(active, "figlet") and !has(active, "tree"), "the next install works", .{});
}

fn concurrent() !void {
    try env.put("SLEEP", "200");
    defer _ = env.swapRemove("SLEEP");
    var a = try start(&.{ "-y", "install", "hello" });
    var b = try start(&.{ "-y", "install", "tree" });
    const ok = code(try a.wait(io)) == 0 and code(try b.wait(io)) == 0;
    check(ok and has(active, "hello") and has(active, "tree") and has(user, "hello") and has(user, "tree"), "two installs at once both land", .{});
}

fn rollback() !void {
    check(m(&.{ "-y", "rollback" }).code == 1, "nothing to roll back to", .{});
    _ = m(&.{ "-y", "install", "hello" });
    _ = m(&.{ "-y", "install", "tree" });
    const r = m(&.{ "-y", "rollback" });
    check(r.code == 0 and has(active, "hello") and !has(active, "tree") and !has(user, "tree"), "rollback moves profile and manifest: {s}", .{r.err});
    const g = m(&.{ "generations", "--json" });
    const rows = try std.json.parseFromSliceLeaky([]struct { generation: u32, current: bool }, gpa, g.out, .{ .ignore_unknown_fields = true });
    check(rows.len == 2 and rows[0].current and !rows[1].current, "generations --json", .{});
}

fn dryRun() !void {
    _ = m(&.{ "-y", "install", "hello" });
    const before = snapshot();
    try write("calls", "");
    const r = m(&.{ "--dry-run", "install", "tree", "org.gimp.GIMP" });
    check(r.code == 0 and find(u8, r.err, "+ tree  (nixpkgs, user)") != null and find(u8, r.err, "+ org.gimp.GIMP  (flathub, system)") != null, "dry run shows the change: {s}", .{r.err});
    _ = m(&.{ "--dry-run", "uninstall", "hello" });
    _ = m(&.{ "--dry-run", "rollback" });
    _ = m(&.{ "--dry-run", "apply" });
    _ = m(&.{ "--dry-run", "temp", "install", "dev", "hello" });
    check(get("calls").len == 0 and eql(u8, before, snapshot()) and !exists("machine/malta.json") and !exists("STATE/malta/temp"), "dry run runs nothing: {s}", .{get("calls")});
}

fn badNames() !void {
    for ([_][]const u8{ "hello; rm -rf ~", "${x}", "a b", "../x", "./app.deb", "nix/a\"", "flatpak/gimp", "" }) |n| {
        check(m(&.{ "-y", "install", n }).code == 2, "'{s}' is refused", .{n});
    }
    check(m(&.{ "-y", "addon", "add", "nope" }).code == 2, "an unknown addon is refused", .{});
    check(get("calls").len == 0 and !exists(user), "nothing ran", .{});
}

fn newerManifest() !void {
    for ([_][]const u8{ "{\"version\":2,\"packages\":[\"hello\"],\"services\":[]}", "{\"version\":1,\"packages\":[],\"extra\":1}", "{\"version\":1,\"packages\":[\"a;b\"]}", "not json" }) |text| {
        try Io.Dir.cwd().createDirPath(io, path("CONFIG/malta"));
        try write(user, text);
        try write("machine/malta.json", text);
        check(m(&.{ "-y", "install", "tree" }).code == 1 and eql(u8, get(user), text), "refused and kept: {s}", .{text});
        check(m(&.{ "-y", "--system", "install", "tree" }).code == 1 and eql(u8, get("machine/malta.json"), text), "refused and kept, system: {s}", .{text});
    }
    check(get("calls").len == 0, "nothing ran", .{});
}

const sys = "machine/malta.json";

fn systemScope() !void {
    const r = m(&.{ "-y", "install", "org.gimp.GIMP", "hello" });
    check(r.code == 0 and has(sys, "org.gimp.GIMP") and has(user, "hello") and !has(user, "gimp"), "apps go to the system, packages to the user: {s}", .{r.err});
    const addon_add = m(&.{ "-y", "addon", "add", "gaming" });
    check(addon_add.code == 0 and has(sys, "gaming") and has("etc/active.json", "gaming"), "addon add: code {d} out {s} err {s} sys {s}", .{ addon_add.code, addon_add.out, addon_add.err, get(sys) });
    const al = m(&.{ "addon", "list", "--json" });
    check(find(u8, al.out, "\"key\": \"features.gaming\"") != null and has("etc/active.json", "\"features.gaming\": true"), "addon list --json: {s}{s}", .{ al.out, al.err });
    check(m(&.{ "-y", "--system", "install", "tree" }).code == 0 and has(sys, "tree") and has(sys, "GIMP"), "a system package", .{});
    check(!exists("machine/.malta-build") and has("sys/seen", "pc.nix") and !has("sys/seen", ".git"), "built from a clean copy: {s}", .{get("sys/seen")});
    check(m(&.{ "-y", "rm", "org.gimp.GIMP", "tree" }).code == 0 and !has(sys, "GIMP") and !has(sys, "tree"), "uninstall finds the system scope", .{});
    try write("machine/flake.lock", "lock-a");
    _ = m(&.{ "-y", "--system", "install", "hello" });
    try write("machine/flake.lock", "lock-b");
    _ = m(&.{ "-y", "--system", "install", "figlet" });
    const rb = m(&.{ "-y", "--system", "rollback" });
    check(rb.code == 0 and has(sys, "hello") and has("etc/active.json", "hello") and eql(u8, get("machine/flake.lock"), "lock-a"), "system rollback brings the manifest and lock along: {s} [{s}] [{s}]", .{ rb.err, get(sys), get("machine/flake.lock") });
}

fn systemFailures() !void {
    _ = m(&.{ "-y", "--system", "install", "hello" });
    const before = get(sys);
    const link = readLink("sys/system");
    check(m(&.{ "-y", "--system", "install", "nosuch" }).code == 1 and eql(u8, before, get(sys)), "a failed system build changes nothing", .{});
    check(with("FAIL_SWITCH", "1", &.{ "-y", "--system", "install", "tree" }).code == 1 and eql(u8, before, get(sys)) and eql(u8, link, readLink("sys/system")), "a failed switch puts manifest and generation back", .{});
    check(!exists("machine/.malta-build"), "no build folder is left", .{});
}

fn systemInterrupted() !void {
    _ = m(&.{ "-y", "--system", "install", "hello" });
    const before = get(sys);
    try killWhileBuilding(&.{ "-y", "--system", "install", "tree" });
    check(eql(u8, before, get(sys)) and !has("etc/active.json", "tree"), "killing the system build changes nothing", .{});
    check(m(&.{ "-y", "--system", "install", "figlet" }).code == 0 and !has(sys, "tree"), "the next system install works", .{});
}

fn systemConcurrent() !void {
    try env.put("SLEEP", "200");
    defer _ = env.swapRemove("SLEEP");
    var a = try start(&.{ "-y", "--system", "install", "hello" });
    var b = try start(&.{ "-y", "install", "org.gimp.GIMP" });
    const ok = code(try a.wait(io)) == 0 and code(try b.wait(io)) == 0;
    check(ok and has(sys, "hello") and has(sys, "GIMP") and has("etc/active.json", "hello") and has("etc/active.json", "GIMP"), "two system installs at once both land: {s}", .{get(sys)});
}

fn boundary() !void {
    for ([_][]const u8{ "", "{\"action\":\"shell\"}", "{\"action\":\"update\",\"flags\":\"--impure\"}", "{\"action\":\"apply\",\"candidate\":{\"version\":1,\"packages\":[\"a;b\"]}}", "{\"action\":\"apply\",\"candidate\":{\"version\":2}}" }) |text| {
        const r = try pipe(text, &.{"system-apply"});
        check(r == 1 and !exists(sys), "the root step refuses: {s}", .{text});
    }
    check(m(&.{ "system-apply", "/tmp/x" }).code == 2, "the root step takes no arguments", .{});
    check(get("calls").len == 0, "nothing ran", .{});
}

fn updates() !void {
    _ = m(&.{ "-y", "install", "hello" });
    try write("machine/flake.lock", "old");
    const c = m(&.{ "update", "--check" });
    check(c.code == 0 and find(u8, c.err, "up to date") != null, "update --check, user: {s}", .{c.err});
    const s = m(&.{ "--system", "update", "--check" });
    check(s.code == 0 and find(u8, s.err, "newer") != null and eql(u8, get("machine/flake.lock"), "old"), "update --check --system only looks: {s}", .{s.err});
    check(with("FAIL_SWITCH", "1", &.{ "-y", "--system", "update" }).code == 1 and eql(u8, get("machine/flake.lock"), "old"), "a failed update keeps the old lock", .{});
    const u = m(&.{ "-y", "--system", "update" });
    check(u.code == 0 and eql(u8, get("machine/flake.lock"), "new"), "update --system: {s}", .{u.err});
    check(m(&.{ "update", "hello" }).code == 2, "update takes no names", .{});
}

fn searching() !void {
    _ = m(&.{ "-y", "install", "ripgrep" });
    const r = m(&.{ "search", "grep", "--json" });
    const Hit = struct { name: []const u8, source: []const u8, scope: []const u8, installed: bool, license: []const u8, flags: []const u8 };
    const hits = try std.json.parseFromSliceLeaky([]Hit, gpa, r.out, .{ .ignore_unknown_fields = true });
    var flathub: usize = 0;
    var opt_hits: usize = 0;
    var flagged: usize = 0;
    var licensed: usize = 0;
    for (hits) |h| {
        flathub += @intFromBool(eql(u8, h.source, "flathub") and eql(u8, h.scope, "system"));
        opt_hits += @intFromBool(eql(u8, h.source, "option"));
        flagged += @intFromBool(eql(u8, h.name, "nodePackages.pgrep") and find(u8, h.flags, "unfree") != null);
        licensed += @intFromBool(eql(u8, h.name, "ripgrep") and eql(u8, h.license, "MIT") and h.installed);
    }
    check(hits.len >= 3 and flathub == 1 and opt_hits == 1, "search joins nixpkgs, Flathub and options: {s}{s}", .{ r.out, r.err });
    check(flagged == 1 and licensed == 1, "search carries flags, license and installed: {s}", .{r.out});
    _ = m(&.{ "search", "tool" });
    check(std.mem.count(u8, get("calls"), "flatpak search") == 1 and std.mem.count(u8, get("calls"), "index.nix") == 1, "the package and option lists are built once, then cached: {s}", .{get("calls")});
    check(m(&.{ "search", "zzzz" }).code == 1, "nothing found", .{});
    const typo = m(&.{ "-y", "install", "nosuch", "ripgerp" });
    check(find(u8, typo.err, "did you mean ripgrep") != null, "a typo gets a suggestion: {s}", .{typo.err});
    const i = m(&.{ "info", "ripgrep", "--json" });
    check(i.code == 0 and find(u8, i.out, "\"license\": \"MIT\"") != null, "info: {s}{s}", .{ i.out, i.err });
}

fn featuresAndStage() !void {
    const l = m(&.{ "feature", "list", "--json" });
    check(l.code == 0 and hasJson(l.out, "features.gaming") and find(u8, l.out, "\"title\": \"Gaming\"") != null, "feature list --json: {s}{s}", .{ l.out, l.err });
    const f1 = m(&.{ "-y", "feature", "on", "gaming" });
    check(f1.code == 0 and has(sys, "\"features.gaming\": true"), "feature on adds the switch: {d} {s} {s} [{s}]", .{ f1.code, f1.out, f1.err, get(sys) });
    const f2 = m(&.{ "-y", "feature", "on", "features.gaming.steam" });
    check(f2.code == 0 and has(sys, "\"features.gaming.steam\": true"), "feature on nested: {d} {s} {s}", .{ f2.code, f2.out, f2.err });
    const f3 = m(&.{ "-y", "feature", "off", "features.gaming" });
    check(f3.code == 1 and has(sys, "\"features.gaming\": true"), "a needed feature cannot be turned off: {d} {s} {s}", .{ f3.code, f3.out, f3.err });
    const f4 = m(&.{ "-y", "feature", "off", "features.gaming.steam" });
    const f5 = m(&.{ "-y", "feature", "off", "features.gaming" });
    check(f4.code == 0 and f5.code == 0, "turning it off after its users: {d}/{d} {s} {s}", .{ f4.code, f5.code, f4.err, f5.err });
    const f6 = m(&.{ "-y", "feature", "set", "performance.kernel", "stock" });
    check(f6.code == 0 and has(sys, "\"performance.kernel\": \"stock\""), "feature set choice: {d} {s} {s}", .{ f6.code, f6.out, f6.err });
    check(m(&.{ "feature", "set", "performance.kernel", "v9" }).code == 2 and m(&.{ "feature", "on", "nope" }).code == 2, "bad feature values and names are refused", .{});
    try write("calls", "");
    check(m(&.{ "--stage", "install", "tree" }).code == 0 and has(user, "tree") and !exists(active), "stage writes the desired manifest only", .{});
    check(get("calls").len == 0, "staging builds nothing: {s}", .{get("calls")});
    const d = m(&.{"diff"});
    check(find(u8, d.err, "tree") != null, "diff shows the staged package: {s}{s}", .{ d.out, d.err });
    check(find(u8, m(&.{"list"}).out, "pending") != null, "list marks it pending", .{});
    check(m(&.{ "-y", "apply" }).code == 0 and has(active, "tree"), "apply builds the staged manifest", .{});
    check(m(&.{"doctor"}).code == 0 or m(&.{"doctor"}).code == 1, "doctor answers", .{});
    const pv = m(&.{ "preview", "--dry-run" });
    check(pv.code == 0 and find(u8, pv.err, "would build") != null, "preview dry run plans without building: {s}{s}", .{ pv.out, pv.err });
    check(m(&.{ "preview", "extra" }).code == 2, "preview takes no arguments", .{});
    const before_sys = get(sys);
    const stg = m(&.{ "--stage", "feature", "set", "features.gaming=true" });
    check(stg.code == 0 and eql(u8, before_sys, get(sys)) and has("STATE/malta/stage.json", "\"features.gaming\": true"), "staging a system feature writes no system file: {s}{s}", .{ stg.out, stg.err });
    const staged_list = m(&.{ "feature", "list", "--json" });
    check(staged_list.code == 0 and has("STATE/malta/stage.json", "features.gaming") and find(u8, staged_list.out, "\"pending\": true") != null, "feature list shows staged state: {s}", .{staged_list.out});
    const ap = m(&.{ "-y", "--polkit", "--system", "apply" });
    check(ap.code == 0 and has(sys, "features.gaming") and has("etc/active.json", "features.gaming") and !exists("STATE/malta/stage.json"), "polkit apply lands the staged manifest and clears stage: {s}{s}", .{ ap.out, ap.err });
}

fn planId() []const u8 {
    const r = m(&.{ "plan", "--json" });
    const Plan = struct { id: []const u8 };
    const p = std.json.parseFromSliceLeaky(Plan, gpa, r.out, .{ .ignore_unknown_fields = true }) catch {
        check(false, "plan --json: {d} {s}{s}", .{ r.code, r.out, r.err });
        return "";
    };
    return p.id;
}

fn planning() !void {
    _ = m(&.{ "-y", "--system", "install", "hello" });
    _ = m(&.{ "--stage", "--system", "install", "tree" });
    const before = get(sys);
    const link = readLink("sys/system");
    const id = planId();
    check(id.len == 64 and eql(u8, before, get(sys)) and eql(u8, link, readLink("sys/system")) and !exists("STATE/malta/plan/flake"), "a plan activates nothing", .{});
    check(m(&.{ "-y", "apply", "0123456789ab" }).code == 1 and m(&.{ "-y", "apply", id[0..5] }).code == 2 and eql(u8, before, get(sys)), "another id and a short id are refused", .{});
    try write("machine/hosts/pc.nix", "{ x = 1; }");
    check(m(&.{ "-y", "apply", id }).code == 1 and eql(u8, before, get(sys)), "a changed flake makes the plan stale", .{});
    try write("machine/hosts/pc.nix", "{}");
    const saved = get("STATE/malta/plan/plan.json");
    try write("STATE/malta/plan/plan.json", try std.mem.replaceOwned(u8, gpa, saved, "tree", "evil"));
    check(m(&.{ "-y", "apply", id }).code == 1 and eql(u8, before, get(sys)), "an edited plan is refused", .{});
    try write("STATE/malta/plan/plan.json", saved);
    check(with("FAIL_TRY", "1", &.{ "try", id }).code == 1, "a failed try says so", .{});
    check(m(&.{"try"}).code == 2, "try needs a plan", .{});
    const tried = m(&.{ "try", id });
    check(tried.code == 0 and eql(u8, before, get(sys)), "a try activates nothing: {s}", .{tried.err});
    const r = m(&.{ "-y", "apply", id[0..12] });
    check(r.code == 0 and has(sys, "tree") and has("etc/active.json", "tree") and !exists("STATE/malta/plan") and !exists("STATE/malta/stage.json"), "the exact plan lands: {s}", .{r.err});
    _ = m(&.{ "--stage", "--system", "install", "figlet" });
    const old = planId();
    _ = m(&.{ "-y", "--system", "install", "ripgrep" });
    const landed = readLink("sys/system");
    check(m(&.{ "-y", "apply", old }).code == 1 and eql(u8, landed, readLink("sys/system")), "another switch in between makes the plan stale", .{});
}

fn hasJson(text: []const u8, needle: []const u8) bool {
    return find(u8, text, needle) != null;
}

fn temp() !void {
    const r = m(&.{ "temp", "install", "dev", "hello" });
    check(r.code == 0 and exists("STATE/malta/temp/dev/profile/bin/hello") and !exists(user), "temp install stays apart: {s}", .{r.err});
    check(find(u8, r.err, "not a sandbox") != null, "it says it isn't a sandbox", .{});
    check(m(&.{ "temp", "run", "dev", "sh", "-c", "exit 7" }).code == 7, "temp run gives the exact exit code", .{});
    check(m(&.{ "temp", "run", "dev", "--", "sh", "-c", "kill -TERM $$" }).code == 143, "and the signal", .{});
    check(m(&.{ "temp", "run", "dev", "nothere" }).code == 127, "127 for a missing command", .{});
    const h = m(&.{ "temp", "run", "dev", "hello", "-v", "--json" });
    check(eql(u8, h.out, "hello -v --json\n"), "programs get their own flags: {s}", .{h.out});
    const here = m(&.{ "temp", "run", "dev", "pwd" });
    check(eql(u8, std.mem.trim(u8, here.out, "\n"), try std.process.currentPathAlloc(io, gpa)), "temp run keeps the folder", .{});
    check(m(&.{ "temp", "install", "dev", "nosuch" }).code == 1 and m(&.{ "temp", "run", "dev", "hello" }).code == 0, "a failed install keeps the environment", .{});
    check(m(&.{ "temp", "install", "other", "nosuch" }).code == 1 and !exists("STATE/malta/temp/other"), "a failed first install leaves nothing", .{});
    var busy = try start(&.{ "temp", "run", "dev", "sleep", "5" });
    try io.sleep(.fromMilliseconds(300), .awake);
    check(m(&.{ "temp", "rm", "dev" }).code == 1, "an environment in use isn't removed", .{});
    busy.kill(io);
    check(find(u8, m(&.{ "temp", "list", "--json" }).out, "\"name\": \"dev\"") != null, "temp list --json", .{});
    try write("STATE/malta/temp/dev/meta.json", "{\"created_ms\":1,\"last_used_ms\":1,\"boot_id\":\"\"}");
    check(with("MALTA_TEMP_TTL_HOURS", "0", &.{ "temp", "env", "dev" }).code == 0, "TTL 0 keeps it", .{});
    _ = m(&.{ "temp", "list" });
    check(!exists("STATE/malta/temp/dev"), "an old environment expires", .{});
    check(m(&.{ "temp", "run", "dev", "true" }).code == 1, "then it is gone", .{});
    _ = m(&.{ "temp", "install", "dev", "hello" });
    check(m(&.{ "temp", "rm", "dev" }).code == 0 and !exists("STATE/malta/temp/dev"), "temp rm", .{});
    check(m(&.{ "temp", "install", "../x", "hello" }).code == 2 and m(&.{ "temp", "base" }).code == 2, "bad temp names and old verbs are refused", .{});
}

fn misc() !void {
    try Io.Dir.cwd().createDirPath(io, path("CONFIG/malta"));
    try write(user, "{\"version\":1,\"packages\":[\"tree\"]}");
    check(find(u8, m(&.{"list"}).out, "pending") != null, "a hand edit shows as pending", .{});
    check(find(u8, m(&.{ "config", "--json" }).out, "tree") != null, "config --json", .{});
    check(m(&.{ "-y", "apply" }).code == 0 and has(active, "tree"), "apply takes a hand edit", .{});
    const repo = m(&.{ "repo", "add", "x" });
    check(repo.code == 2 and find(u8, repo.err, "is gone") != null, "mt repo explains itself", .{});
    check(m(&.{"nonsense"}).code == 2 and m(&.{"help"}).code == 0, "unknown commands and help", .{});
    const st = m(&.{ "storage", "--json" });
    check(st.code == 0 and find(u8, st.out, "generations") != null, "storage reports the breakdown: {s}{s}", .{ st.out, st.err });
    check(m(&.{ "optimize", "--dry-run" }).code == 0 and m(&.{ "clean", "--vms", "--dry-run" }).code == 0, "optimize and vms cleanup have a dry run", .{});
    try Io.Dir.cwd().deleteTree(io, path("etc"));
    check(m(&.{ "-y", "install", "hello" }).code == 1, "without the Dome module it says so", .{});
}

const Res = struct { code: u8, out: []const u8, err: []const u8 };

fn m(args: []const []const u8) Res {
    const argv = std.mem.concat(gpa, []const u8, &.{ &.{mt}, args }) catch unreachable;
    const r = std.process.run(gpa, io, .{ .argv = argv, .environ_map = env }) catch |e| return .{ .code = 255, .out = "", .err = @errorName(e) };
    return .{ .code = code(r.term), .out = r.stdout, .err = r.stderr };
}

fn with(key: []const u8, value: []const u8, args: []const []const u8) Res {
    env.put(key, value) catch unreachable;
    defer _ = env.swapRemove(key);
    return m(args);
}

fn start(args: []const []const u8) !std.process.Child {
    const argv = try std.mem.concat(gpa, []const u8, &.{ &.{mt}, args });
    return std.process.spawn(io, .{ .argv = argv, .environ_map = env, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore, .pgid = 0 });
}

fn pipe(text: []const u8, args: []const []const u8) !u8 {
    const argv = try std.mem.concat(gpa, []const u8, &.{ &.{mt}, args });
    var c = try std.process.spawn(io, .{ .argv = argv, .environ_map = env, .stdin = .pipe, .stdout = .ignore, .stderr = .ignore });
    try c.stdin.?.writeStreamingAll(io, text);
    c.stdin.?.close(io);
    c.stdin = null;
    return code(try c.wait(io));
}

fn killWhileBuilding(args: []const []const u8) !void {
    try env.put("SLEEP", "10000");
    defer _ = env.swapRemove("SLEEP");
    try Io.Dir.cwd().deleteTree(io, path("started"));
    var c = try start(args);
    for (0..250) |_| {
        if (exists("started")) break;
        try io.sleep(.fromMilliseconds(20), .awake);
    } else check(false, "the build never started", .{});
    try std.posix.kill(-c.id.?, .KILL);
    _ = try c.wait(io);
}

fn code(term: std.process.Child.Term) u8 {
    return switch (term) {
        .exited => |c| c,
        .signal => |s| 128 +| @as(u8, @truncate(@backingInt(s))),
        else => 255,
    };
}

fn check(ok: bool, comptime what: []const u8, args: anytype) void {
    if (ok) {
        passed += 1;
    } else {
        failed += 1;
        std.debug.print("FAILED: " ++ what ++ "\n", args);
    }
}

fn fmt(comptime f: []const u8, args: anytype) []const u8 {
    return std.fmt.allocPrint(gpa, f, args) catch unreachable;
}

fn path(p: []const u8) []const u8 {
    return if (std.fs.path.isAbsolute(p)) p else fmt("{s}/{s}", .{ root, p });
}

fn get(p: []const u8) []const u8 {
    return Io.Dir.cwd().readFileAlloc(io, path(p), gpa, .unlimited) catch "";
}

fn has(p: []const u8, what: []const u8) bool {
    return find(u8, get(p), what) != null;
}

fn exists(p: []const u8) bool {
    Io.Dir.cwd().access(io, path(p), .{}) catch return false;
    return true;
}

fn write(p: []const u8, data: []const u8) !void {
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = path(p), .data = data });
}

fn append(p: []const u8, data: []const u8) !void {
    const f = try Io.Dir.cwd().createFile(io, path(p), .{ .truncate = false });
    defer f.close(io);
    try f.lock(io, .exclusive);
    try f.writePositionalAll(io, data, try f.length(io));
}

fn readLink(p: []const u8) []const u8 {
    var buf: [4096]u8 = undefined;
    const n = Io.Dir.cwd().readLink(io, path(p), &buf) catch return "";
    return gpa.dupe(u8, buf[0..n]) catch unreachable;
}

fn snapshot() []const u8 {
    return fmt("{s}|{s}|{s}", .{ get(user), readLink(profile), get(active) });
}

fn option(args: []const []const u8, name: []const u8) ?[]const u8 {
    for (args, 0..) |a, i| if (eql(u8, a, name) and i + 1 < args.len) return args[i + 1];
    return null;
}

fn building(manifest: []const u8) !bool {
    try write("started", "");
    if (env.get("SLEEP")) |ms| try io.sleep(.fromMilliseconds(try std.fmt.parseInt(i64, ms, 10)), .awake);
    return find(u8, manifest, "nosuch") == null;
}

fn storePath(manifest: []const u8) []const u8 {
    return path(fmt("store/{x}-env", .{std.hash.Wyhash.hash(0, manifest)}));
}

fn nix(args: []const []const u8) !u8 {
    const cwd = Io.Dir.cwd();
    const verb = args[0];
    if (eql(u8, verb, "eval")) {
        for (args) |a| if (std.mem.endsWith(u8, a, "index.nix"))
            return say("[[\"ripgrep\",\"15\",\"MIT\",\"\",\"Fast grep tool\"],[\"nodePackages.pgrep\",\"1\",\"\",\"unfree \",\"nodePackages.pgrep Other grep tool\"],[\"ripgrep-all\",\"1\",\"MIT\",\"\",\"Search in many files\"]]");
    }
    if (eql(u8, verb, "build")) {
        for (args) |a| if (std.mem.endsWith(u8, a, "options.nix")) {
            try Io.Dir.cwd().createDirPath(io, path("store"));
            try write("store/options.tsv", "programs.grep.enable\tboolean\t\t\tEnable grep integration\n");
            return say(path("store/options.tsv"));
        } else if (std.mem.cutSuffix(u8, a, "#nixosConfigurations.default.config.system.build.toplevel")) |ref| {
            try cwd.symLink(io, try systemOut(ref["path:".len..]), option(args, "--out-link").?, .{});
            return 0;
        };
        if (option(args, "--expr")) |e| {
            if (env.get("FAIL_TRY") != null) return 1;
            const flake = flakeOf(e);
            const out = receiptOf(flake);
            try cwd.createDirPath(io, path("store"));
            try write(out, try systemOut(flake));
            cwd.deleteFile(io, option(args, "--out-link").?) catch {};
            try cwd.symLink(io, out, option(args, "--out-link").?, .{});
            return 0;
        }
    }
    if (eql(u8, verb, "store")) return 0;
    if (eql(u8, verb, "flake")) {
        if (option(args, "--flake")) |target| {
            try write(fmt("{s}/flake.lock", .{target["path:".len..]}), "new");
        } else {
            for (args) |a| if (std.mem.startsWith(u8, a, "path:")) {
                try write(fmt("{s}/flake.lock", .{a["path:".len..]}), "new");
                break;
            };
        }
        return 0;
    }
    if (eql(u8, verb, "eval") and option(args, "manifest") == null)
        return say("{\"version\":\"15\",\"description\":\"Fast grep\",\"homepage\":\"\",\"license\":\"MIT\",\"command\":\"rg\",\"unfree\":false,\"broken\":false}");
    if (eql(u8, verb, "eval")) return say(storePath(get(option(args, "manifest").?)));
    if (eql(u8, verb, "profile")) return step(option(args, "--profile").?);
    if (option(args, "--profile")) |p| {
        if (env.get("FAIL_SWITCH") != null) return 1;
        return generation(p, args[1]);
    }
    const text = get(option(args, "manifest").?);
    if (!try building(text)) return 1;
    const Wanted = struct { packages: []const []const u8 };
    const wanted = try std.json.parseFromSliceLeaky(Wanted, gpa, text, .{ .ignore_unknown_fields = true });
    const out = storePath(text);
    try cwd.createDirPath(io, fmt("{s}/bin", .{out}));
    try cwd.createDirPath(io, fmt("{s}/share/malta", .{out}));
    try write(fmt("{s}/share/malta/manifest.json", .{out}), text);
    for (wanted.packages) |p| {
        try cwd.writeFile(io, .{ .sub_path = fmt("{s}/bin/{s}", .{ out, p }), .data = fmt("#!/bin/sh\necho {s} \"$@\"\n", .{p}), .flags = .{ .permissions = @fromBackingInt(@intCast(0o755)) } });
    }
    cwd.deleteFile(io, option(args, "--out-link").?) catch {};
    try cwd.symLink(io, out, option(args, "--out-link").?, .{});
    return 0;
}

fn flakeOf(expr: []const u8) []const u8 {
    const from = std.mem.findLast(u8, expr, "\"path:").? + "\"path:".len;
    return expr[from .. from + find(u8, expr[from..], "\"").?];
}

fn receiptOf(flake: []const u8) []const u8 {
    return fmt("{s}-receipt", .{systemOut(flake) catch unreachable});
}

fn number(p: []const u8) !u32 {
    const link = readLink(p);
    if (link.len == 0) return 0;
    const base = std.fs.path.basename(p);
    return std.fmt.parseInt(u32, link[base.len + 1 .. link.len - "-link".len], 10);
}

fn generation(p: []const u8, out: []const u8) !u8 {
    var n = try number(p) + 1;
    while (exists(fmt("{s}-{d}-link", .{ p, n }))) n += 1;
    try Io.Dir.cwd().symLink(io, out, fmt("{s}-{d}-link", .{ p, n }), .{});
    return point(p, n);
}

fn point(p: []const u8, n: u32) !u8 {
    Io.Dir.cwd().deleteFile(io, p) catch {};
    try Io.Dir.cwd().symLink(io, fmt("{s}-{d}-link", .{ std.fs.path.basename(p), n }), p, .{});
    return 0;
}

fn step(p: []const u8) !u8 {
    const n = try number(p);
    return if (n < 2) 1 else point(p, n - 1);
}

fn rebuild(args: []const []const u8) !u8 {
    const p = path("sys/system");
    if (eql(u8, args[args.len - 1], "--rollback")) {
        const r = try step(p);
        try write("etc/active.json", get(fmt("{s}/etc/dome/malta/active.json", .{p})));
        return r;
    }
    const ref = option(args, "--flake").?;
    const flake = ref["path:".len .. ref.len - "#default".len];
    const text = get(fmt("{s}/malta.json", .{flake}));
    if (eql(u8, args[0], "build")) {
        var seen: std.ArrayList(u8) = .empty;
        var dir = try Io.Dir.cwd().openDir(io, flake, .{ .iterate = true });
        var walker = try dir.walk(gpa);
        while (try walker.next(io)) |e| try seen.print(gpa, "{s}\n", .{e.path});
        try write("sys/seen", seen.items);
        if (!try building(text)) return 1;
        Io.Dir.cwd().deleteFile(io, "result") catch {};
        try Io.Dir.cwd().symLink(io, try systemOut(flake), "result", .{});
        return 0;
    }
    const out = try systemOut(flake);
    const now = if (text.len > 0) text else "{\"version\":1}";
    _ = try generation(p, out);
    if (env.get("FAIL_SWITCH") != null) return 4;
    try write("etc/active.json", now);
    return 0;
}

fn systemOut(flake: []const u8) ![]const u8 {
    const cwd = Io.Dir.cwd();
    const text = get(fmt("{s}/malta.json", .{flake}));
    const all = fmt("{s}{s}{s}", .{ text, get(fmt("{s}/flake.lock", .{flake})), get(fmt("{s}/hosts/pc.nix", .{flake})) });
    const out = path(fmt("store/{x}-system", .{std.hash.Wyhash.hash(1, all)}));
    try cwd.createDirPath(io, fmt("{s}/etc/dome/malta", .{out}));
    try write(fmt("{s}/etc/dome/malta/active.json", .{out}), if (text.len > 0) text else "{\"version\":1}");
    try write(fmt("{s}/etc/dome/malta/flake.lock", .{out}), get(fmt("{s}/flake.lock", .{flake})));
    return out;
}

fn flatpak() !u8 {
    return say("org.x.Grepper\t2\tGrepper\tA grep window\norg.gimp.GIMP\t3\tGIMP\tImage editor\n");
}

fn sudo(args: []const []const u8) !u8 {
    if (args.len != 2 or !eql(u8, args[1], "system-apply")) return 9;
    return std.process.replace(io, .{ .argv = args, .environ_map = env });
}

fn say(text: []const u8) !u8 {
    try Io.File.stdout().writeStreamingAll(io, text);
    return 0;
}

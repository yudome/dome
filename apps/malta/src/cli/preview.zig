const std = @import("std");
const Io = std.Io;
const Ctx = @import("../ctx.zig").Ctx;
const apply = @import("../core/apply.zig");
const manifest = @import("../core/manifest.zig");
const system = @import("../core/system.zig");
const files = @import("../core/files.zig");
const ui = @import("../ui/mod.zig");
const packages = @import("packages.zig");
const bad = packages.bad;

const module_nix =
    \\{ config, lib, pkgs, modulesPath, ... }:
    \\{
    \\  imports = [ "${modulesPath}/virtualisation/disk-image.nix" ];
    \\  dome.guest.enable = true;
    \\  dome.guest.disk = "${config.system.build.image}/${config.image.filePath}";
    \\  dome.performance.kernel = lib.mkForce "stock";
    \\  dome.hardware.nvidia.enable = lib.mkForce false;
    \\  services.btrfs.autoScrub.enable = lib.mkForce false;
    \\  fileSystems = lib.mkForce {
    \\    "/" = { device = "/dev/disk/by-label/nixos"; autoResize = true; fsType = "ext4"; };
    \\    "/home/${config.dome.user}/dotfiles" = { device = "dotfiles"; fsType = "virtiofs"; options = [ "ro" "nofail" ]; };
    \\  };
    \\  boot.loader.systemd-boot.enable = lib.mkForce false;
    \\  boot.loader.grub.enable = lib.mkForce true;
    \\  boot.loader.grub.devices = lib.mkForce [ "/dev/vda" ];
    \\  image = { format = "qcow2"; efiSupport = false; };
    \\  virtualisation.diskSize = 32 * 1024;
    \\  networking.hostName = lib.mkForce "dome-preview";
    \\  environment.sessionVariables = {
    \\    WLR_RENDERER_ALLOW_SOFTWARE = lib.mkForce "1";
    \\    LIBGL_ALWAYS_SOFTWARE = lib.mkForce "1";
    \\    WLR_NO_HARDWARE_CURSORS = lib.mkForce "1";
    \\  };
    \\}
;

pub fn run(ctx: *const Ctx, args: []const []const u8) !void {
    var keep = false;
    for (args) |a| {
        if (std.mem.eql(u8, a, "--keep")) keep = true else return bad("use: mt preview [--keep] [--dry-run]; it builds and boots the staged system", .{});
    }
    try ctx.needEtc();
    const flake = try ctx.flakeDir();
    const path = try system.manifestPath(ctx);
    const saved = apply.load(ctx, path) catch return error.Failed;
    const desired = (try system.staged(ctx)) orelse saved;
    const dir = try ctx.path("{s}/preview-{d}", .{ ctx.cache_dir, std.os.linux.getpid() });
    const copy = try ctx.path("{s}/flake", .{dir});
    const link = try ctx.path("{s}/image", .{dir});
    const stamp = Io.Timestamp.now(ctx.io, .real).toMilliseconds();
    const name = try ctx.path("preview-{d}", .{stamp});
    ui.info("preview builds the desired system from {s} into a disposable guest", .{flake});
    ui.plain("  this checks the candidate configuration in a VM; it does not validate this machine's hardware.", .{});
    ui.plain("  user-manifest packages are not part of the system preview; the system manifest is.", .{});
    if (ctx.dry_run) {
        ui.info("dry run: would build the candidate image, then run yudae vm create {s} --from <image>", .{name});
        return;
    }
    const kvm = blk: {
        Io.Dir.cwd().access(ctx.io, "/dev/kvm", .{ .read = true, .write = true }) catch break :blk false;
        break :blk true;
    };
    if (!kvm) {
        ui.err("/dev/kvm is not usable; VM preview needs KVM", .{});
        return error.Failed;
    }
    const cwd = Io.Dir.cwd();
    cwd.deleteTree(ctx.io, dir) catch {};
    defer cwd.deleteTree(ctx.io, dir) catch {};
    try cwd.createDirPath(ctx.io, dir);
    try files.copyFlake(ctx, flake, copy);
    const staged = try ctx.path("{s}/malta.json", .{copy});
    const body = try manifest.format(ctx.arena, desired);
    try files.write(ctx, staged, body);
    try files.write(ctx, try ctx.path("{s}/preview.nix", .{copy}), module_nix);
    const flake_arg = try ctx.path("path:{s}", .{copy});
    const expr = try ctx.path(
        "let f = builtins.getFlake {s}; c = f.nixosConfigurations.default or (throw \"the machine flake has no nixosConfigurations.default\"); s = c.extendModules {{ modules = [ {s}/preview.nix ]; }}; in s.config.dome.guest.image",
        .{ try nixString(ctx, flake_arg), copy },
    );
    ui.info("building the candidate system image; this can take a few minutes", .{});
    const build = try ctx.capture(try ctx.nix(&.{ "build", "--impure", "--expr", expr, "--out-link", link }));
    if (build.code != 0) {
        ui.err("the preview build failed; nothing was started", .{});
        if (ctx.verbose) ui.plain("{s}", .{build.stderr}) else ui.plain("{s}", .{lastLines(ctx.arena, build.stderr, 40)});
        return error.Failed;
    }
    const image = files.real(ctx, link) orelse {
        ui.err("the preview build produced no image", .{});
        return error.Failed;
    };
    ui.info("starting preview guest {s}", .{name});
    try ctx.must(&.{ "yudae", "vm", "create", name, "--from", image }, .{});
    ui.success("preview guest {s} is running", .{name});
    ui.plain("  screenshot: yudae vm screenshot {s} /tmp/{s}.png", .{ name, name });
    ui.plain("  stop:       yudae vm stop {s}", .{name});
    ui.plain("  remove:     yudae vm destroy {s}", .{name});
    if (!keep) ui.plain("  the guest was left running for inspection; `--keep` is accepted so scripts can state that intent.", .{});
}

fn nixString(ctx: *const Ctx, text: []const u8) ![]const u8 {
    var out: Io.Writer.Allocating = .init(ctx.arena);
    try std.json.Stringify.encodeJsonString(text, .{}, &out.writer);
    return out.written();
}

fn lastLines(arena: std.mem.Allocator, text: []const u8, count: usize) []const u8 {
    var lines: std.ArrayList([]const u8) = .empty;
    var it = std.mem.splitScalar(u8, std.mem.trimEnd(u8, text, "\n"), '\n');
    while (it.next()) |line| lines.append(arena, line) catch {};
    const start = if (lines.items.len > count) lines.items.len - count else 0;
    return std.mem.join(arena, "\n", lines.items[start..]) catch "";
}

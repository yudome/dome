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
    if (args.len > 0) return bad("use: mt preview [--dry-run]; it builds and boots the staged system", .{});
    try ctx.needEtc();
    const flake = try ctx.flakeDir();
    const desired = try system.staged(ctx) orelse try apply.load(ctx, try system.manifestPath(ctx));
    const name = try ctx.path("preview-{d}", .{Io.Timestamp.now(ctx.io, .real).toMilliseconds()});
    ui.info("preview builds the system in {s} into a disposable guest; it says nothing about this machine's hardware", .{flake});
    if (ctx.dry_run) return ui.info("dry run: would build the image, then run yudae vm create {s} --from <image>", .{name});
    const cwd = Io.Dir.cwd();
    cwd.access(ctx.io, "/dev/kvm", .{ .read = true, .write = true }) catch {
        ui.err("/dev/kvm is not usable; VM preview needs KVM", .{});
        return error.Failed;
    };
    const dir = try ctx.path("{s}/{s}", .{ ctx.cache_dir, name });
    const copy = try ctx.path("{s}/flake", .{dir});
    const link = try ctx.path("{s}/image", .{dir});
    defer cwd.deleteTree(ctx.io, dir) catch {};
    try cwd.createDirPath(ctx.io, dir);
    try files.copyFlake(ctx, flake, copy);
    try files.write(ctx, try ctx.path("{s}/malta.json", .{copy}), try manifest.format(ctx.arena, desired));
    try files.write(ctx, try ctx.path("{s}/preview.nix", .{copy}), module_nix);
    const expr = try ctx.path(
        "((builtins.getFlake {f}).nixosConfigurations.default.extendModules {{ modules = [ {s}/preview.nix ]; }}).config.dome.guest.image",
        .{ std.json.fmt(try ctx.path("path:{s}", .{copy}), .{}), copy },
    );
    ui.info("building the image; this can take a few minutes", .{});
    try ctx.must(try ctx.nix(&.{ "build", "--impure", "--expr", expr, "--out-link", link }), .{});
    const image = files.real(ctx, link) orelse return error.Failed;
    try ctx.must(&.{ "yudae", "vm", "create", name, "--from", image }, .{});
    ui.success("preview guest {s} is running", .{name});
    ui.plain("  screenshot: yudae vm screenshot {s} /tmp/{s}.png", .{ name, name });
    ui.plain("  remove:     yudae vm destroy {s}", .{name});
}

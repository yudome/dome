const std = @import("std");
const build_options = @import("build_options");
const Ctx = @import("ctx.zig").Ctx;
const Out = @import("ctx.zig").Out;
const ui = @import("ui/mod.zig");
const sudo = @import("sudo.zig");

const install = @import("cli/install.zig");
const remove = @import("cli/remove.zig");
const search = @import("cli/search.zig");
const update = @import("cli/update.zig");
const list = @import("cli/list.zig");
const info = @import("cli/info.zig");
const tui = @import("cli/tui.zig");
const repo = @import("cli/repo.zig");
const temp = @import("cli/temp.zig");

const Command = enum { install, uninstall, search, update, list, info, tui, repo, temp, help, version, refresh_aur_index };

const command_map = std.StaticStringMap(Command).initComptime(.{
    .{ "install", .install },     .{ "i", .install },                           .{ "add", .install },
    .{ "uninstall", .uninstall }, .{ "remove", .uninstall },                    .{ "rm", .uninstall },
    .{ "search", .search },       .{ "s", .search },                            .{ "find", .search },
    .{ "update", .update },       .{ "up", .update },                           .{ "upgrade", .update },
    .{ "list", .list },           .{ "ls", .list },                             .{ "info", .info },
    .{ "show", .info },           .{ "tui", .tui },                             .{ "menu", .tui },
    .{ "repo", .repo },           .{ "repos", .repo },                          .{ "temp", .temp },
    .{ "help", .help },           .{ "--help", .help },                          .{ "-h", .help },
    .{ "version", .version },     .{ "--version", .version },                    .{ "refresh-aur-index", .refresh_aur_index },
});

const help_text =
    \\mt - install anything on Arch with one command (malta works too)
    \\
    \\  mt install <name...>        install from the repos, the AUR or Flathub
    \\  mt install <file>           install a .deb, .rpm, AppImage or .pkg.tar.zst file
    \\  mt install --local <file>   same, spelled out
    \\  mt uninstall <name...>      remove it, wherever it came from (or: remove, rm)
    \\  mt search <words...>        search the repos, the AUR and Flathub at once
    \\  mt update [pkg...]          update repos and Flatpak, then ask about the AUR
    \\  mt update --check           what has updates (--with-aur includes the AUR)
    \\  mt update --aur             update only the AUR
    \\  mt update --with-aur        include the AUR without asking
    \\  mt list                     what you installed (--all, --source aur|flatpak|appimage|deb|rpm)
    \\  mt info <name>              details about a package
    \\  mt tui                      tabs: updates, installed, search
    \\  mt repo add <name> <url> ...  add an apt or dnf repo (mt repo for details)
    \\  mt temp install NAME <pkg...>  temporary package environment (mt temp for details)
    \\
    \\Options:
    \\  -y, --yes        don't ask, assume yes
    \\  --dry-run        show what would run, change nothing
    \\  -v, --verbose    print every command mt runs
    \\  --repo, --flatpak, --aur    update only those sources
    \\  --with-aur                  include the AUR in a regular update
    \\  --skip-review               don't offer to show AUR PKGBUILDs
    \\
;

pub fn main(init: std.process.Init) !u8 {
    const io = init.io;
    const arena = init.arena.allocator();
    ui.init(io, init.environ_map);

    const argv = try init.minimal.args.toSlice(arena);
    if (try sudo.drop(io, arena, init.environ_map)) _ = std.Thread.spawn(.{}, sudo.keepAlive, .{io}) catch null;
    var ctx = try Ctx.init(io, arena, init.gpa, init.environ_map);

    var rest: std.ArrayList([]const u8) = .empty;
    var cmd: ?Command = null;
    var unknown_cmd: ?[]const u8 = null;
    var arg_i: usize = 1;
    while (arg_i < argv.len) : (arg_i += 1) {
        const a = argv[arg_i];
        if (std.mem.eql(u8, a, "--") and cmd != null) {
            if (arg_i + 1 < argv.len) try rest.appendSlice(arena, argv[arg_i + 1 ..]);
            break;
        }
        if (std.mem.eql(u8, a, "-y") or std.mem.eql(u8, a, "--yes") or std.mem.eql(u8, a, "--noconfirm")) {
            ctx.yes = true;
        } else if (std.mem.eql(u8, a, "--dry-run")) {
            ctx.dry_run = true;
        } else if (std.mem.eql(u8, a, "-v") or std.mem.eql(u8, a, "--verbose")) {
            ctx.verbose = true;
        } else if (std.mem.eql(u8, a, "-q") or std.mem.eql(u8, a, "--quiet")) {
            ui.setQuiet(true);
        } else if (cmd == null and unknown_cmd == null) {
            if (command_map.get(a)) |c| cmd = c else unknown_cmd = a;
        } else try rest.append(arena, a);
    }

    if (unknown_cmd) |u| {
        ui.err("'{s}' isn't an mt command", .{u});
        if (u.len > 0 and u[0] != '-') ui.plain("    to install it:  mt install {s}\n    to search:      mt search {s}", .{ u, u });
        ui.plain("    all commands:   mt help", .{});
        return 2;
    }

    const c = cmd orelse .help;
    if (c == .temp) {
        return temp.run(&ctx, rest.items) catch |e| switch (e) {
            error.BadArgs => return 2,
            error.TempFailed, error.MissingDependency, error.RunningAsRoot, error.ImageBuildFailed, error.ImagePullFailed, error.CreateFailed, error.StartFailed, error.PodmanFailed => return 1,
            else => {
                ui.err("{s}", .{@errorName(e)});
                return 1;
            },
        };
    }
    const result = switch (c) {
        .help => {
            var out = Out.init(arena);
            out.print("{s}", .{help_text});
            out.flush();
            return 0;
        },
        .version => {
            ui.writeStdoutAll("mt " ++ build_options.version ++ "\n");
            return 0;
        },
        .install => install.run(&ctx, rest.items),
        .uninstall => remove.run(&ctx, rest.items),
        .search => search.run(&ctx, rest.items),
        .update => update.run(&ctx, rest.items),
        .list => list.run(&ctx, rest.items),
        .info => info.run(&ctx, rest.items),
        .tui => tui.run(&ctx, rest.items),
        .repo => repo.run(&ctx, rest.items),
        .temp => unreachable,
        .refresh_aur_index => @import("core/aur.zig").refreshIndex(&ctx),
    };
    result catch |e| switch (e) {
        error.BadArgs => return 2,
        error.NotFound, error.NotInstalled, error.MissingDependency, error.MissingFlatpak, error.RunningAsRoot, error.DependencySkipped, error.UnknownFileType, error.FlatpakFailed, error.BadSignature, error.BadChecksum, error.ExpiredRelease, error.EmptyRepo, error.BadPackage, error.IncompatibleLibrary => return 1,
        error.CommandFailed => {
            ui.err("a command failed (see its output above)", .{});
            return 1;
        },
        error.NetworkFailed => {
            ui.err("network request failed", .{});
            return 1;
        },
        else => {
            ui.err("{s}", .{@errorName(e)});
            return 1;
        },
    };
    return 0;
}

const std = @import("std");
const build_options = @import("build_options");
const Ctx = @import("ctx.zig").Ctx;
const ui = @import("ui.zig");

const install = @import("cli/install.zig");
const remove = @import("cli/remove.zig");
const search = @import("cli/search.zig");
const update = @import("cli/update.zig");
const list = @import("cli/list.zig");
const info = @import("cli/info.zig");

const Command = enum { install, remove, search, update, list, info, help, version };

const command_map = std.StaticStringMap(Command).initComptime(.{
    .{ "install", .install }, .{ "i", .install },       .{ "add", .install },
    .{ "remove", .remove },   .{ "rm", .remove },       .{ "uninstall", .remove },
    .{ "search", .search },   .{ "s", .search },        .{ "find", .search },
    .{ "update", .update },   .{ "up", .update },       .{ "upgrade", .update },
    .{ "list", .list },       .{ "ls", .list },         .{ "info", .info },
    .{ "show", .info },       .{ "help", .help },       .{ "--help", .help },
    .{ "-h", .help },         .{ "version", .version }, .{ "--version", .version },
});

const help_text =
    \\malta - install anything on Arch with one command
    \\
    \\  malta install <name...>       install from the repos, the AUR or Flathub
    \\  malta install <file>          install a .deb, AppImage or .pkg.tar.zst file
    \\  malta install --local <file>  same, spelled out
    \\  malta remove <name...>        remove it, wherever it came from
    \\  malta search <words...>       search the repos, the AUR and Flathub at once
    \\  malta update                  update everything (repos, AUR, Flatpak)
    \\  malta update --check          just show what has updates
    \\  malta list                    what you installed (--all, --source aur|flatpak|appimage|deb)
    \\  malta info <name>             details about a package
    \\
    \\Options:
    \\  -y, --yes        don't ask, assume yes
    \\  --dry-run        show what would run, change nothing
    \\  -v, --verbose    print every command malta runs
    \\  --repo / --aur / --flatpak   only use that source
    \\  --skip-review    don't offer to show AUR PKGBUILDs
    \\
    \\Examples:
    \\  malta install firefox            (repo)
    \\  malta install paru               (AUR, built for you)
    \\  malta install org.gimp.GIMP      (Flathub)
    \\  malta install ~/Downloads/Obsidian-1.5.3.AppImage
    \\  malta install --local ~/Downloads/code_1.95_amd64.deb
    \\
;

pub fn main(init: std.process.Init) !u8 {
    const io = init.io;
    const arena = init.arena.allocator();
    ui.init(io, init.environ_map);

    const argv = try init.minimal.args.toSlice(arena);
    var ctx = try Ctx.init(io, arena, init.gpa, init.environ_map);

    var rest: std.ArrayList([]const u8) = .empty;
    var cmd: ?Command = null;
    var unknown_cmd: ?[]const u8 = null;
    for (argv[1..]) |a| {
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
        ui.err("'{s}' isn't a malta command", .{u});
        if (u.len > 0 and u[0] != '-') ui.plain("    to install it:  malta install {s}\n    to search:      malta search {s}", .{ u, u });
        ui.plain("    all commands:   malta help", .{});
        return 2;
    }

    const c = cmd orelse .help;
    const result = switch (c) {
        .help => {
            ui.writeStdoutAll(help_text);
            return 0;
        },
        .version => {
            ui.writeStdoutAll("malta " ++ build_options.version ++ "\n");
            return 0;
        },
        .install => install.run(&ctx, rest.items),
        .remove => remove.run(&ctx, rest.items),
        .search => search.run(&ctx, rest.items),
        .update => update.run(&ctx, rest.items),
        .list => list.run(&ctx, rest.items),
        .info => info.run(&ctx, rest.items),
    };
    result catch |e| switch (e) {
        error.BadArgs => return 2,
        error.NotFound, error.NotInstalled, error.MissingDependency, error.MissingFlatpak, error.RunningAsRoot, error.DependencySkipped, error.UnknownFileType => return 1,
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

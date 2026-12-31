const std = @import("std");
const build_options = @import("build_options");
const ctxmod = @import("ctx.zig");
const Ctx = ctxmod.Ctx;
const ui = @import("ui/mod.zig");
const sudo = @import("sudo.zig");
const system = @import("core/system.zig");
const packages = @import("cli/packages.zig");
const show = @import("cli/show.zig");
const update = @import("cli/update.zig");
const temp = @import("cli/temp.zig");
const tui = @import("cli/tui.zig");
const features = @import("cli/features.zig");
const preview = @import("cli/preview.zig");
const storage = @import("cli/storage.zig");
const plan = @import("cli/propose.zig");

const Command = enum { install, uninstall, search, update, list, info, tui, temp, config, apply, diff, preview, rollback, generations, addon, feature, doctor, storage, clean, optimize, repo, plan, @"try", help, version, system_apply };

const commands = std.StaticStringMap(Command).initComptime(.{
    .{ "install", .install },         .{ "i", .install },                 .{ "add", .install },
    .{ "uninstall", .uninstall },     .{ "remove", .uninstall },          .{ "rm", .uninstall },
    .{ "search", .search },           .{ "s", .search },                  .{ "find", .search },
    .{ "update", .update },           .{ "up", .update },                 .{ "upgrade", .update },
    .{ "list", .list },               .{ "ls", .list },                   .{ "info", .info },
    .{ "show", .info },               .{ "tui", .tui },                   .{ "menu", .tui },
    .{ "temp", .temp },               .{ "config", .config },             .{ "apply", .apply },
    .{ "diff", .diff },               .{ "preview", .preview },           .{ "rollback", .rollback },
    .{ "generations", .generations }, .{ "addon", .addon },               .{ "addons", .addon },
    .{ "feature", .feature },         .{ "features", .feature },          .{ "doctor", .doctor },
    .{ "storage", .storage },         .{ "clean", .clean },               .{ "optimize", .optimize },
    .{ "repo", .repo },               .{ "repos", .repo },                .{ "help", .help },
    .{ "--help", .help },             .{ "-h", .help },                   .{ "version", .version },
    .{ "--version", .version },       .{ "system-apply", .system_apply }, .{ "plan", .plan },
    .{ "try", .@"try" },
});

const help_text =
    \\mt - packages, apps and addons for Dome, kept in one small manifest (malta works too)
    \\
    \\  mt search <words>           search nixpkgs and Flathub; tick to install
    \\  mt info <name>              details about a package or app
    \\  mt install <name...>        a nixpkgs package for you, or a Flathub id (org.gimp.GIMP) for the system
    \\  mt uninstall [name...]      remove; without a name, pick from a list
    \\  mt list                     what malta installed, where, and what is still pending
    \\  mt update                   rebuild your packages on the current nixpkgs
    \\  mt update --system          move the machine to the newest nixpkgs (--check only looks)
    \\  mt feature list|on|off|set  system features from the Dome catalog; mt addon is an alias for gaming
    \\  mt doctor                   check the manifests, catalog, flake and pending changes
    \\  mt storage                  disk, generations, caches, journals and maintenance policy
    \\  mt clean [--dry-run]        generation cleanup within policy; --cache/--vms show owners
    \\  mt optimize                 deduplicate the Nix store
    \\  mt tui                      tabs: installed, search
    \\
    \\  mt config                   the manifests and where they are
    \\  mt diff                     pending changes between desired and active
    \\  mt plan                     build the system, show every change and name it; nothing is activated
    \\  mt try <plan>               start it in a throwaway guest and say if it comes up clean
    \\  mt apply <plan>             activate exactly that plan, or refuse if anything changed since
    \\  mt preview                  build the desired system and boot it in a guest
    \\  mt apply                    apply a manifest you edited by hand
    \\  mt generations              earlier versions of your packages
    \\  mt rollback                 go back one generation
    \\  mt temp install NAME <pkg...>  packages for a while (mt temp for details); not a sandbox
    \\
    \\Options:
    \\  --system         the whole machine instead of your user (asks for sudo)
    \\  --dry-run        show what would change, change nothing
    \\  --stage          write the desired manifest only; build later with mt apply
    \\  --json           machine-readable output for lists, search, info and config
    \\  -y, --yes        don't ask
    \\  -v, --verbose    print every command mt runs
    \\  -q, --quiet      only warnings and errors
    \\
;

const Flag = enum { yes, dry_run, stage, polkit, verbose, quiet, json, system };

const flags = std.StaticStringMap(Flag).initComptime(.{
    .{ "-y", .yes },            .{ "--yes", .yes }, .{ "--dry-run", .dry_run }, .{ "--stage", .stage }, .{ "--polkit", .polkit }, .{ "-v", .verbose },
    .{ "--verbose", .verbose }, .{ "-q", .quiet },  .{ "--quiet", .quiet },     .{ "--json", .json },   .{ "--system", .system },
});

pub fn main(init: std.process.Init) !u8 {
    const arena = init.arena.allocator();
    ui.init(init.io, init.environ_map);
    const argv = try init.minimal.args.toSlice(arena);

    if (argv.len == 2 and std.mem.eql(u8, argv[1], "system-apply")) {
        var ctx: Ctx = try .init(init.io, arena, init.gpa, init.environ_map);
        return system.serve(&ctx) catch |e| fail(e);
    }
    _ = try sudo.drop(init.io, arena, init.environ_map);
    var ctx: Ctx = try .init(init.io, arena, init.gpa, init.environ_map);

    var rest: std.ArrayList([]const u8) = .empty;
    var cmd: ?Command = null;
    for (argv[1..], 1..) |a, i| {
        if (cmd != null and std.mem.eql(u8, a, "--") or cmd == .temp and rest.items.len == 2 and isRun(rest.items[0])) {
            try rest.appendSlice(arena, argv[i + @intFromBool(std.mem.eql(u8, a, "--")) ..]);
            break;
        }
        if (flags.get(a)) |f| switch (f) {
            .yes => ctx.yes = true,
            .dry_run => ctx.dry_run = true,
            .stage => ctx.stage = true,
            .polkit => ctx.polkit = true,
            .verbose => ctx.verbose = true,
            .quiet => ui.setQuiet(true),
            .json => ctx.json = true,
            .system => ctx.system = true,
        } else if (cmd != null) {
            try rest.append(arena, a);
        } else cmd = commands.get(a) orelse {
            ui.err("'{s}' isn't an mt command", .{a});
            if (a.len > 0 and a[0] != '-') ui.plain("    to install it:  mt install {s}\n    to search:      mt search {s}", .{ a, a });
            ui.plain("    all commands:   mt help", .{});
            return 2;
        };
    }
    dispatch(&ctx, cmd orelse .help, rest.items) catch |e| return fail(e);
    return 0;
}

fn isRun(verb: []const u8) bool {
    return std.mem.eql(u8, verb, "run") or std.mem.eql(u8, verb, "exec");
}

fn dispatch(ctx: *Ctx, cmd: Command, args: []const []const u8) !void {
    switch (cmd) {
        .help => try ui.writeStdout(help_text),
        .version => try ui.writeStdout("mt " ++ build_options.version ++ "\n"),
        .install => try packages.install(ctx, args),
        .uninstall => try packages.uninstall(ctx, args),
        .addon => try features.addon(ctx, args),
        .feature => try features.run(ctx, args),
        .doctor => try packages.doctor(ctx, args),
        .storage => try storage.storage(ctx, args),
        .clean => try storage.clean(ctx, args),
        .optimize => try storage.optimize(ctx, args),
        .diff => try packages.diff(ctx, args),
        .preview => try preview.run(ctx, args),
        .plan => try plan.create(ctx, args),
        .@"try" => try plan.attempt(ctx, args),
        .apply => try packages.applyAll(ctx, args),
        .search => try show.search(ctx, args),
        .info => try show.info(ctx, args),
        .list => try show.list(ctx, args),
        .config => try show.config(ctx, args),
        .generations => try show.generations(ctx, args),
        .rollback => try show.rollback(ctx, args),
        .update => try update.run(ctx, args),
        .temp => try temp.run(ctx, args),
        .tui => try tui.run(ctx, args),
        .repo => return packages.bad("mt repo is gone: every package comes from the pinned nixpkgs, and apps come from Flathub", .{}),
        .system_apply => return packages.bad("system-apply takes no arguments", .{}),
    }
}

fn fail(e: anyerror) u8 {
    if (e == error.BadArgs) return 2;
    if (e != error.Failed) ui.err("{t}", .{e});
    return 1;
}

test {
    _ = @import("core/manifest.zig");
    _ = @import("core/apply.zig");
    _ = @import("core/catalog.zig");
    _ = @import("core/index.zig");
    _ = plan;
    _ = system;
    _ = packages;
    _ = features;
    _ = preview;
    _ = storage;
    _ = temp;
    _ = ui;
    _ = sudo;
}

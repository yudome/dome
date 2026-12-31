const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const ui = @import("ui/mod.zig");
const files = @import("core/files.zig");

pub const experimental = [_][]const u8{ "--extra-experimental-features", "nix-command flakes" };

pub const Report = struct { code: u8, stdout: []const u8, stderr: []const u8 };

pub fn exitCode(term: std.process.Child.Term) u8 {
    return switch (term) {
        .exited => |c| c,
        .signal, .stopped => |s| 128 +| @as(u8, @truncate(@backingInt(s))),
        .unknown => 255,
    };
}

pub const Ctx = struct {
    io: Io,
    arena: Allocator,
    gpa: Allocator,
    env: *std.process.Environ.Map,

    yes: bool = false,
    dry_run: bool = false,
    stage: bool = false,
    polkit: bool = false,
    verbose: bool = false,
    json: bool = false,
    system: bool = false,

    is_root: bool,
    etc: []const u8,
    system_profile: []const u8,
    cache_dir: []const u8,
    state_dir: []const u8,
    config_dir: []const u8,

    pub fn init(io: Io, arena: Allocator, gpa: Allocator, env: *std.process.Environ.Map) !Ctx {
        const home = env.get("HOME") orelse "/root";
        return .{
            .io = io,
            .arena = arena,
            .gpa = gpa,
            .env = env,
            .is_root = std.os.linux.geteuid() == 0,
            .etc = try absolute(io, arena, env.get("MALTA_ETC") orelse "/etc/dome/malta"),
            .system_profile = env.get("MALTA_SYSTEM_PROFILE") orelse "/nix/var/nix/profiles/system",
            .cache_dir = try xdg(arena, env, "XDG_CACHE_HOME", home, ".cache"),
            .state_dir = try xdg(arena, env, "XDG_STATE_HOME", home, ".local/state"),
            .config_dir = try xdg(arena, env, "XDG_CONFIG_HOME", home, ".config"),
        };
    }

    fn xdg(arena: Allocator, env: *const std.process.Environ.Map, key: []const u8, home: []const u8, fallback: []const u8) ![]const u8 {
        if (env.get(key)) |v| if (std.fs.path.isAbsolute(v)) return std.fmt.allocPrint(arena, "{s}/malta", .{v});
        return std.fmt.allocPrint(arena, "{s}/{s}/malta", .{ home, fallback });
    }

    fn absolute(io: Io, arena: Allocator, p: []const u8) ![]const u8 {
        if (std.fs.path.isAbsolute(p)) return p;
        return std.fs.path.resolve(arena, &.{ try std.process.currentPathAlloc(io, arena), p });
    }

    pub fn path(self: *const Ctx, comptime fmt: []const u8, args: anytype) ![]const u8 {
        return std.fmt.allocPrint(self.arena, fmt, args);
    }

    pub fn which(self: *const Ctx, name: []const u8) ?[]const u8 {
        if (std.mem.findScalar(u8, name, '/') != null) return name;
        var it = std.mem.tokenizeScalar(u8, self.env.get("PATH") orelse "/run/current-system/sw/bin:/usr/bin:/bin", ':');
        while (it.next()) |dir| {
            const full = self.path("{s}/{s}", .{ dir, name }) catch return null;
            const st = Io.Dir.cwd().statFile(self.io, full, .{}) catch continue;
            if (st.kind == .directory) continue;
            Io.Dir.cwd().access(self.io, full, .{ .execute = true }) catch continue;
            return full;
        }
        return null;
    }

    pub fn resolve(self: *const Ctx, argv: []const []const u8) ![]const []const u8 {
        const full = try self.arena.dupe([]const u8, argv);
        full[0] = self.which(argv[0]) orelse {
            ui.err("{s} isn't installed or isn't on PATH", .{argv[0]});
            return error.Failed;
        };
        if (self.verbose) ui.command("$ {s}", .{try std.mem.join(self.arena, " ", argv)});
        return full;
    }

    pub fn nix(self: *const Ctx, args: []const []const u8) ![]const []const u8 {
        return std.mem.concat(self.arena, []const u8, &.{ &.{"nix"}, &experimental, args });
    }

    pub const Spawn = struct { cwd: std.process.Child.Cwd = .inherit, input: ?[]const u8 = null };

    pub fn run(self: *const Ctx, argv: []const []const u8, opt: Spawn) !u8 {
        const full = try self.resolve(argv);
        var child = try std.process.spawn(self.io, .{
            .argv = full,
            .cwd = opt.cwd,
            .environ_map = self.env,
            .stdin = if (opt.input != null) .pipe else .inherit,
            .stdout = .{ .file = .stderr() },
        });
        if (opt.input) |text| {
            child.stdin.?.writeStreamingAll(self.io, text) catch |e| switch (e) {
                error.BrokenPipe => {},
                else => return e,
            };
            child.stdin.?.close(self.io);
            child.stdin = null;
        }
        return exitCode(try child.wait(self.io));
    }

    pub fn must(self: *const Ctx, argv: []const []const u8, opt: Spawn) !void {
        const code = try self.run(argv, opt);
        if (code == 0) return;
        ui.err("{s} failed with exit code {d}, see its output above", .{ argv[0], code });
        return error.Failed;
    }

    pub fn capture(self: *const Ctx, argv: []const []const u8) !Report {
        const r = try std.process.run(self.arena, self.io, .{
            .argv = try self.resolve(argv),
            .environ_map = self.env,
            .stdout_limit = .limited(256 << 20),
            .stderr_limit = .limited(64 << 20),
        });
        return .{ .code = exitCode(r.term), .stdout = r.stdout, .stderr = r.stderr };
    }

    pub fn confirm(self: *const Ctx, comptime fmt: []const u8, args: anytype) bool {
        if (self.yes or !ui.stdinIsInteractive()) return true;
        ui.question(fmt ++ " [Y/n] ", args);
        var buf: [64]u8 = undefined;
        const n = Io.File.stdin().readStreaming(self.io, &.{&buf}) catch return false;
        const ans = std.mem.trim(u8, buf[0..n], " \t\r\n");
        return ans.len == 0 or ans[0] == 'y' or ans[0] == 'Y';
    }

    pub fn flakeDir(self: *const Ctx) ![]const u8 {
        const text = try files.read(self, try self.path("{s}/flake", .{self.etc})) orelse return "/etc/nixos";
        const dir = std.mem.trimEnd(u8, std.mem.trim(u8, text, " \t\r\n"), "/");
        if (std.fs.path.isAbsolute(dir)) return dir;
        ui.err("{s}/flake must hold an absolute folder", .{self.etc});
        return error.Failed;
    }

    pub fn needEtc(self: *const Ctx) !void {
        if (files.exists(self, try self.path("{s}/env.nix", .{self.etc}))) return;
        ui.err("{s}/env.nix is missing; malta needs a NixOS system with the Dome module (dome.malta.enable)", .{self.etc});
        return error.Failed;
    }
};

pub const Out = struct {
    w: Io.Writer.Allocating,
    colorize: bool,

    pub fn init(ctx: *const Ctx) Out {
        return .{ .w = .init(ctx.arena), .colorize = ui.colorOnStdout() };
    }

    pub fn print(self: *Out, comptime fmt: []const u8, args: anytype) !void {
        try self.w.writer.print(fmt, args);
    }

    pub fn styled(self: *Out, style: ui.Style, text: []const u8, width: usize) !void {
        if (self.colorize) try self.w.writer.writeAll(style.code());
        try self.w.writer.writeAll(text);
        if (self.colorize) try self.w.writer.writeAll(ui.Style.reset.code());
        try self.w.writer.splatByteAll(' ', width -| text.len);
    }

    pub fn field(self: *Out, key: []const u8, value: []const u8) !void {
        if (value.len == 0) return;
        try self.styled(.bold, key, 12);
        try self.print(" {s}\n", .{value});
    }

    pub fn flush(self: *Out) !void {
        var wrapped: std.ArrayList(u8) = .empty;
        ui.wrapInto(&wrapped, self.w.allocator, self.w.written(), if (ui.stdoutIsInteractive()) ui.termWidth() else std.math.maxInt(u16));
        try ui.writeStdout(wrapped.items);
    }
};

pub fn writeJson(ctx: *const Ctx, value: anytype) !void {
    try ui.writeStdout(try ctx.path("{f}\n", .{std.json.fmt(value, .{ .whitespace = .indent_2 })}));
}

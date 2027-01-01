const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const guardmod = @import("../../lib/fs/guard.zig");
const fsd = @import("helper.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const Entry = struct {
	id: []const u8,
	label: []const u8,
	path: []const u8,
	tool: []const u8,
	root: bool = false,
};

const fixed = [_]Entry{
	.{ .id = "nix", .label = "unused Nix packages", .path = "/nix/store", .tool = "nix", .root = true },
	.{ .id = "journal", .label = "system journal", .path = "/var/log/journal", .tool = "journalctl", .root = true },
	.{ .id = "coredump", .label = "core dumps", .path = "/var/lib/systemd/coredump", .tool = "coredump", .root = true },
	.{ .id = "npm", .label = "npm cache", .path = "{home}/.npm", .tool = "npm" },
	.{ .id = "bun", .label = "bun cache", .path = "{home}/.bun/install/cache", .tool = "bun" },
	.{ .id = "cargo", .label = "cargo registry", .path = "{home}/.cargo/registry", .tool = "" },
	.{ .id = "go", .label = "go module cache", .path = "{home}/go/pkg/mod", .tool = "go" },
	.{ .id = "rustup", .label = "rustup toolchains", .path = "{home}/.rustup", .tool = "" },
	.{ .id = "zig", .label = "zig cache", .path = "{home}/.cache/zig", .tool = "" },
	.{ .id = "mesa", .label = "mesa shader cache", .path = "{home}/.cache/mesa_shader_cache", .tool = "" },
	.{ .id = "thumbnails", .label = "thumbnails", .path = "{home}/.cache/thumbnails", .tool = "" },
	.{ .id = "pip", .label = "pip cache", .path = "{home}/.cache/pip", .tool = "" },
	.{ .id = "uv", .label = "uv cache", .path = "{home}/.cache/uv", .tool = "" },
	.{ .id = "trash", .label = "trash", .path = "{home}/.local/share/Trash", .tool = "" },
	.{ .id = "vm-base", .label = "VM base images", .path = "{home}/.cache/dotfiles/vm-base", .tool = "" },
	.{ .id = "rootfs", .label = "rootfs builds", .path = "{home}/rootfs-build", .tool = "" },
};

fn loadEntries(io: Io, allocator: Allocator, home: []const u8) !std.ArrayList(Entry) {
	var entries: std.ArrayList(Entry) = .empty;
	for (fixed) |entry| {
		const path = if (std.mem.startsWith(u8, entry.path, "{home}"))
			try std.fmt.allocPrint(allocator, "{s}{s}", .{ home, entry.path["{home}".len..] })
		else
			entry.path;
		try entries.append(allocator, .{ .id = entry.id, .label = entry.label, .path = path, .tool = entry.tool, .root = entry.root });
	}

	const cache_root = try std.fmt.allocPrint(allocator, "{s}/.cache", .{home});
	var dir = std.Io.Dir.cwd().openDir(io, cache_root, .{ .iterate = true }) catch return entries;
	defer dir.close(io);
	var it = dir.iterate();
	while (try it.next(io)) |child| {
		if (child.kind != .directory or !std.mem.startsWith(u8, child.name, "yudae")) continue;
		try entries.append(allocator, .{
			.id = try std.fmt.allocPrint(allocator, "yudae:{s}", .{child.name}),
			.label = try allocator.dupe(u8, child.name),
			.path = try std.fmt.allocPrint(allocator, "{s}/{s}", .{ cache_root, child.name }),
			.tool = "",
		});
	}
	return entries;
}

pub fn render(io: Io, allocator: Allocator) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const inner = arena.allocator();
	const home = proc.home(io, inner);
	const entries = try loadEntries(io, inner, home);

	var total: u64 = 0;
	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;
	try w.writeAll("{\"ok\":true,\"list\":[");

	for (entries.items, 0..) |entry, index| {
		const size = sizeOf(io, entry);
		total += size;
		if (index > 0) try w.writeAll(",");
		try fsd.field(w, "{\"id\":", entry.id);
		try fsd.field(w, ",\"label\":", entry.label);
		try fsd.field(w, ",\"path\":", entry.path);
		try fsd.field(w, ",\"tool\":", entry.tool);
		try w.print(",\"size\":{d},\"root\":{s},\"exists\":{s}}}", .{
			size,
			if (entry.root) "true" else "false",
			if (proc.exists(io, entry.path)) "true" else "false",
		});
	}

	try w.print("],\"total\":{d}}}", .{total});
	return out.written();
}

pub fn clean(io: Io, allocator: Allocator, wanted: []const u8, confirm: bool, helper: bool) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const inner = arena.allocator();
	const home = proc.home(io, inner);
	const entries = try loadEntries(io, inner, home);

	var matched: std.ArrayList(Entry) = .empty;
	for (entries.items) |entry| {
		if (wanted.len > 0 and !std.mem.eql(u8, wanted, "all") and !std.mem.eql(u8, wanted, entry.id)) continue;
		try matched.append(inner, entry);
	}

	if (matched.items.len == 0) return error.NoCache;

	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;

	if (!confirm) {
		var space: u64 = 0;
		try w.writeAll("{\"ok\":false,\"error\":\"confirm\",\"items\":[");
		for (matched.items, 0..) |entry, index| {
			const size = sizeOf(io, entry);
			space += size;
			if (index > 0) try w.writeAll(",");
			try fsd.field(w, "{\"id\":", entry.id);
			try fsd.field(w, ",\"label\":", entry.label);
			try w.print(",\"size\":{d}}}", .{size});
		}
		try w.print("],\"space\":{d}}}", .{space});
		return out.written();
	}

	var output: std.ArrayList(u8) = .empty;
	for (matched.items) |entry| {
		if (std.mem.eql(u8, entry.tool, "nix")) {
			const result = exec.run(io, inner, &.{ "nix-collect-garbage", "--delete-older-than", "30d" }) catch return error.CleanFailed;
			if (result.code != 0) return error.CleanFailed;
			try output.appendSlice(inner, result.out);
			if (helper) try helperCache(inner, "nix");
			continue;
		}
		const before = sizeOf(io, entry);
		if (entry.root and (std.mem.eql(u8, entry.tool, "journalctl") or std.mem.eql(u8, entry.tool, "coredump"))) {
			if (!helper) return error.HelperUnavailable;
			const tool = if (std.mem.eql(u8, entry.tool, "journalctl")) "journal" else entry.tool;
			try helperCache(inner, tool);
		} else if (entry.tool.len > 0) {
			const argv = toolArgv(entry.tool) catch {
				try removePath(io, inner, entry.path);
				continue;
			};
			const result = exec.run(io, inner, argv) catch null;
			if (result) |value| try output.appendSlice(inner, value.out);
		} else {
			try removePath(io, inner, entry.path);
		}

		const after = sizeOf(io, entry);
		const freed = if (before > after) before - after else 0;
		try output.appendSlice(inner, try std.fmt.allocPrint(inner, "{s}: freed {d} bytes\n", .{ entry.label, freed }));
	}

	try w.writeAll("{\"ok\":true,\"out\":");
	try json.encodeText(w, output.items);
	try w.writeAll("}");
	return out.written();
}

fn sizeOf(io: Io, entry: Entry) u64 {
	return if (std.mem.eql(u8, entry.tool, "nix")) deadSize(io) else dirSize(io, entry.path, 0);
}

fn deadSize(io: Io) u64 {
	const result = exec.run(io, std.heap.smp_allocator, &.{ "sh", "-c", "nix-store --gc --print-dead 2>/dev/null | xargs -r nix-store --query --size 2>/dev/null" }) catch return 0;
	defer result.deinit(std.heap.smp_allocator);
	return sum(result.out);
}

fn sum(text: []const u8) u64 {
	var total: u64 = 0;
	var lines = std.mem.tokenizeScalar(u8, text, '\n');
	while (lines.next()) |line| total += std.fmt.parseInt(u64, line, 10) catch 0;
	return total;
}

test "dead store sizes add up and stray lines count for nothing" {
	try std.testing.expectEqual(@as(u64, 42), sum("40\n\nwarning\n2\n"));
	try std.testing.expectEqual(@as(u64, 0), sum(""));
}

fn dirSize(io: Io, path: []const u8, depth: usize) u64 {
	if (depth > 64) return 0;

	const stat = std.Io.Dir.cwd().statFile(io, path, .{}) catch return 0;
	if (stat.kind != .directory) return stat.size;

	var dir = std.Io.Dir.cwd().openDir(io, path, .{ .iterate = true }) catch return 0;
	defer dir.close(io);

	var total: u64 = 0;
	var it = dir.iterate();
	while (it.next(io) catch null) |entry| {
		if (entry.kind == .sym_link) continue;
		var buffer: [std.fs.max_path_bytes]u8 = undefined;
		const child = std.fmt.bufPrint(&buffer, "{s}/{s}", .{ path, entry.name }) catch continue;
		total += dirSize(io, child, depth + 1);
	}

	return total;
}

fn toolArgv(tool: []const u8) ![]const []const u8 {
	if (std.mem.eql(u8, tool, "npm")) return &.{ "npm", "cache", "clean", "--force" };
	if (std.mem.eql(u8, tool, "bun")) return &.{ "bun", "pm", "cache", "rm" };
	if (std.mem.eql(u8, tool, "go")) return &.{ "go", "clean", "-modcache" };
	return error.NoTool;
}

fn removePath(io: Io, allocator: Allocator, path: []const u8) !void {
	var guard = try guardmod.Guard.init(allocator, io, &.{});
	defer guard.deinit(allocator);
	guardmod.removeTree(path, &guard, "/") catch return;
}

fn helperCache(allocator: Allocator, tool: []const u8) !void {
	var request: std.Io.Writer.Allocating = .init(allocator);
	try request.writer.writeAll("{\"action\":\"cache\",\"tool\":");
	try json.encodeText(&request.writer, tool);
	try request.writer.writeAll("}");

	var reply = fsd.request(allocator, request.written()) catch |err| return switch (err) {
		error.ConnectFailed => error.HelperUnavailable,
		error.HelperDenied => error.CleanFailed,
		else => err,
	};
	reply.deinit();
}

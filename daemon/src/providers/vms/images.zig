const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const exec = @import("../../lib/sys/exec.zig");
const json = @import("../../lib/text/json.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub fn overlay(io: Io, allocator: Allocator, name: []const u8) ![]u8 {
	return overlayFrom(io, allocator, name, "");
}

pub fn overlayFrom(io: Io, allocator: Allocator, name: []const u8, tag: []const u8) ![]u8 {
	const repo = proc.repo(io, allocator);
	const script = try std.fs.path.join(allocator, &.{ repo, "vm", "images" });

	var argv: std.ArrayListUnmanaged([]const u8) = .empty;
	defer argv.deinit(allocator);
	try argv.appendSlice(allocator, &.{ "bash", script, "overlay", name });
	if (tag.len > 0) try argv.append(allocator, tag);

	const result = try exec.runWith(io, allocator, argv.items, .{ .limit = 1024 * 1024 });
	defer result.deinit(allocator);

	if (result.code != 0) return error.ImageFailed;

	const trimmed = std.mem.trim(u8, result.out, " \t\r\n");
	const line = if (std.mem.lastIndexOfScalar(u8, trimmed, '\n')) |at| trimmed[at + 1 ..] else trimmed;

	if (line.len == 0) return error.ImageFailed;
	return allocator.dupe(u8, line);
}

pub const Boot = struct {
	kernel: []const u8,
	initrd: []const u8 = "",
	cmdline: []const u8,
};

pub fn boot(io: Io, allocator: Allocator, disk: []const u8) ?Boot {
	const result = exec.run(io, allocator, &.{ "qemu-img", "info", "-U", "--backing-chain", disk }) catch return null;
	defer result.deinit(allocator);
	if (result.code != 0) return null;
	return bootIn(io, allocator, result.out);
}

fn bootIn(io: Io, allocator: Allocator, info: []const u8) ?Boot {
	var lines = std.mem.splitScalar(u8, info, '\n');
	while (lines.next()) |line| {
		if (!std.mem.startsWith(u8, line, "image: ")) continue;
		const dir = std.fs.path.dirname(line["image: ".len..]) orelse continue;
		const kernel = std.fs.path.join(allocator, &.{ dir, "vmlinuz" }) catch return null;
		if (!proc.exists(io, kernel)) {
			allocator.free(kernel);
			continue;
		}
		const cmdline_path = std.fs.path.join(allocator, &.{ dir, "cmdline" }) catch return null;
		defer allocator.free(cmdline_path);
		const raw = proc.readFile(io, allocator, cmdline_path) catch return null;
		defer allocator.free(raw);
		const cmdline = allocator.dupe(u8, std.mem.trim(u8, raw, " \t\r\n")) catch return null;
		const initrd = std.fs.path.join(allocator, &.{ dir, "initrd" }) catch return null;
		if (proc.exists(io, initrd)) return .{ .kernel = kernel, .initrd = initrd, .cmdline = cmdline };
		allocator.free(initrd);
		return .{ .kernel = kernel, .cmdline = cmdline };
	}
	return null;
}

pub fn copy(io: Io, allocator: Allocator, source: []const u8, target: []const u8) !void {
	const info = try exec.run(io, allocator, &.{ "qemu-img", "info", "-U", "--output=json", source });
	defer info.deinit(allocator);
	if (info.code != 0) return error.ForkFailed;
	var parsed = try json.parse(allocator, info.out);
	defer parsed.deinit();
	const backing = json.textAt(parsed.value, "full-backing-filename");

	const plain = [_][]const u8{ "qemu-img", "convert", "-O", "qcow2", "-U", source, target };
	const chained = [_][]const u8{ "qemu-img", "convert", "-O", "qcow2", "-U", "-B", backing, "-F", "qcow2", source, target };
	const result = try exec.run(io, allocator, if (backing.len > 0) &chained else &plain);
	defer result.deinit(allocator);
	if (result.code != 0) return error.ForkFailed;
	try keepBase(io, allocator, source, target);
}

pub fn keepBase(io: Io, allocator: Allocator, source: []const u8, target: []const u8) !void {
	const from = try std.fs.path.join(allocator, &.{ std.fs.path.dirname(source) orelse return, "base" });
	defer allocator.free(from);
	const to = try std.fs.path.join(allocator, &.{ std.fs.path.dirname(target) orelse return, "base" });
	defer allocator.free(to);
	var buffer: [Io.Dir.max_path_bytes]u8 = undefined;
	const len = Io.Dir.readLinkAbsolute(io, from, &buffer) catch return;
	const image = buffer[0..len];
	if (!std.mem.startsWith(u8, image, "/nix/store/")) return Io.Dir.cwd().symLink(io, image, to, .{});
	const result = try exec.run(io, allocator, &.{ "nix-store", "--add-root", to, "--realise", image });
	defer result.deinit(allocator);
	if (result.code != 0) return error.ForkFailed;
}

pub fn landing(allocator: Allocator, repo: []const u8, runs: []const u8, to: []const u8) ![]const u8 {
	if (to.len == 0 or to[0] == '/') return to;
	const mark = "vm/runs/";
	if (std.mem.startsWith(u8, to, mark)) return std.fs.path.join(allocator, &.{ runs, to[mark.len..] });
	return std.fs.path.join(allocator, &.{ repo, to });
}

test "a relative path under vm/runs lands in the runs folder" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectEqualStrings("/s/vms/shots/a.png", try landing(a, "/repo", "/s/vms", "vm/runs/shots/a.png"));
	try std.testing.expectEqualStrings("/repo/out.png", try landing(a, "/repo", "/s/vms", "out.png"));
	try std.testing.expectEqualStrings("/tmp/a", try landing(a, "/repo", "/s/vms", "/tmp/a"));
}

pub fn ensure(io: Io, allocator: Allocator) !void {
	const repo = proc.repo(io, allocator);
	const script = try std.fs.path.join(allocator, &.{ repo, "vm", "images" });

	const result = try exec.runWith(io, allocator, &.{ "bash", script, "ensure" }, .{ .limit = 1024 * 1024 });
	defer result.deinit(allocator);

	if (result.code != 0) return error.ImageFailed;
}

test "the boot files come from the first image in the chain that has a kernel" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const base = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/base", .{tmp.sub_path});
	defer allocator.free(base);
	const kernel = try std.fmt.allocPrint(allocator, "{s}/vmlinuz", .{base});
	defer allocator.free(kernel);
	const cmdline = try std.fmt.allocPrint(allocator, "{s}/cmdline", .{base});
	defer allocator.free(cmdline);
	try proc.writeFile(io, kernel, "k");
	try proc.writeFile(io, cmdline, "root=/dev/vda1 rw\n");

	const info = try std.fmt.allocPrint(allocator, "image: /nowhere/disk.qcow2\nbacking file: x\n\nimage: {s}/golden.qcow2\n", .{base});
	defer allocator.free(info);

	const found = bootIn(io, allocator, info).?;
	defer allocator.free(found.kernel);
	defer allocator.free(found.cmdline);
	try std.testing.expectEqualStrings(kernel, found.kernel);
	try std.testing.expectEqualStrings("root=/dev/vda1 rw", found.cmdline);
	try std.testing.expect(bootIn(io, allocator, "image: /nowhere/disk.qcow2\n") == null);
}

test "a symlinked disk keeps its folder's kernel and initrd" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	try tmp.dir.createDirPath(io, "image");
	try tmp.dir.createDirPath(io, "elsewhere");
	for ([_][]const u8{ "elsewhere/disk", "image/vmlinuz", "image/initrd", "image/cmdline" }) |file| {
		try tmp.dir.writeFile(io, .{ .sub_path = file, .data = "x" });
	}
	try tmp.dir.symLink(io, "../elsewhere/disk", "image/golden.qcow2", .{});

	const found = bootIn(io, a, try std.fmt.allocPrint(a, "image: {s}/image/golden.qcow2\n", .{root})).?;
	try std.testing.expectEqualStrings(try std.fs.path.join(a, &.{ root, "image", "vmlinuz" }), found.kernel);
	try std.testing.expectEqualStrings(try std.fs.path.join(a, &.{ root, "image", "initrd" }), found.initrd);
}

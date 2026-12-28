const std = @import("std");
const exec = @import("exec.zig");
const proc = @import("proc.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const decode_limit = 5 * 1024 * 1024;

const copy_argv = &.{"wl-copy"};
const image_argv = &.{ "wl-copy", "--type", "image/png" };
const list_argv = &.{ "cliphist", "list" };
const watch_argv = &.{ "wl-paste", "--watch", "sh", "-c", "cliphist store && echo" };

pub fn copy(io: Io, text: []const u8) void {
	send(io, copy_argv, text);
}

pub fn copyImage(io: Io, png: []const u8) void {
	send(io, image_argv, png);
}

pub const Kept = struct { kind: []const u8 = "", data: []const u8 = "" };

pub fn keep(io: Io, arena: Allocator) !Kept {
	const listed = try exec.run(io, arena, &.{ "wl-paste", "--list-types" });
	if (listed.code != 0) return .{};
	const kind = best(listed.out);
	const got = try exec.runWith(io, arena, &.{ "wl-paste", "--no-newline", "--type", kind }, .{ .limit = decode_limit });
	if (got.code != 0) return error.ClipboardNotKept;
	return .{ .kind = kind, .data = got.out };
}

pub fn readText(io: Io, arena: Allocator) ![]const u8 {
	const listed = try exec.run(io, arena, &.{ "wl-paste", "--list-types" });
	if (listed.code != 0) return "";
	const kind = try readable(listed.out);
	const got = try exec.runWith(io, arena, &.{ "wl-paste", "--no-newline", "--type", kind }, .{ .limit = decode_limit });
	if (got.code != 0 or !std.unicode.utf8ValidateSlice(got.out)) return error.ClipboardNotText;
	return got.out;
}

fn readable(types: []const u8) ![]const u8 {
	if (std.mem.indexOf(u8, types, "x-kde-passwordManagerHint") != null) return error.ClipboardIsSecret;
	const kind = best(types);
	if (std.mem.eql(u8, kind, "UTF8_STRING") or std.mem.startsWith(u8, kind, "text/")) return kind;
	return error.ClipboardNotText;
}

/// Text or a picture that may leave this computer. Null for anything else, an error for what a password manager marked.
pub fn share(io: Io, arena: Allocator) !?Kept {
	const listed = try exec.run(io, arena, &.{ "wl-paste", "--list-types" });
	if (listed.code != 0) return null;
	const kind = try shareable(listed.out) orelse return null;
	const image = std.mem.eql(u8, kind, "image/png");
	const got = try exec.runWith(io, arena, &.{ "wl-paste", "--no-newline", "--type", kind }, .{ .limit = decode_limit });
	const after = try exec.run(io, arena, &.{ "wl-paste", "--list-types" });
	if (got.code != 0 or got.out.len == 0 or !std.mem.eql(u8, listed.out, after.out)) return null;
	if (!image and !std.unicode.utf8ValidateSlice(got.out)) return null;
	return .{ .kind = if (image) "image" else "text", .data = got.out };
}

fn shareable(types: []const u8) !?[]const u8 {
	if (std.mem.indexOf(u8, types, "x-kde-passwordManagerHint") != null) return error.ClipboardIsSecret;
	const kind = best(types);
	if (std.mem.eql(u8, kind, "image/png")) return kind;
	if (std.mem.eql(u8, kind, "text/uri-list")) return null;
	return readable(types) catch null;
}

test "text and pictures may leave, files and passwords may not" {
	try std.testing.expectEqualStrings("image/png", (try shareable("text/html\nimage/png\n")).?);
	try std.testing.expectEqualStrings("text/plain", (try shareable("text/plain\nSTRING\n")).?);
	try std.testing.expectEqual(@as(?[]const u8, null), try shareable("text/uri-list\n"));
	try std.testing.expectEqual(@as(?[]const u8, null), try shareable("application/x-odd\n"));
	try std.testing.expectError(error.ClipboardIsSecret, shareable("image/png\nx-kde-passwordManagerHint\n"));
}

test "only plain text that no password manager marked can be read" {
	try std.testing.expectEqualStrings("text/plain", try readable("text/plain\nSTRING\n"));
	try std.testing.expectError(error.ClipboardNotText, readable("image/png\n"));
	try std.testing.expectError(error.ClipboardIsSecret, readable("text/plain\nx-kde-passwordManagerHint\n"));
}

fn best(types: []const u8) []const u8 {
	for ([_][]const u8{ "text/uri-list", "image/png", "text/plain;charset=utf-8", "UTF8_STRING", "text/plain" }) |wanted| {
		var lines = std.mem.tokenizeScalar(u8, types, '\n');
		while (lines.next()) |line| if (std.mem.eql(u8, line, wanted)) return wanted;
	}
	var lines = std.mem.tokenizeScalar(u8, types, '\n');
	return lines.next() orelse "text/plain";
}

pub fn lend(io: Io, text: []const u8) void {
	send(io, &.{ "wl-copy", "--sensitive", "--type", "text/plain;charset=utf-8" }, text);
}

pub fn giveBack(io: Io, arena: Allocator, lent: []const u8, kept: Kept) !bool {
	const now = try exec.runWith(io, arena, &.{ "wl-paste", "--no-newline" }, .{ .limit = decode_limit });
	if (now.code != 0 or !std.mem.eql(u8, now.out, lent)) return false;
	if (kept.kind.len == 0) {
		_ = try exec.run(io, arena, &.{ "wl-copy", "--clear" });
	} else send(io, &.{ "wl-copy", "--type", kept.kind }, kept.data);
	return true;
}

pub fn copyDetached(allocator: Allocator, io: Io, text: []const u8) void {
	detachOwned(io, allocator, text, copyOwned);
}

fn copyOwned(io: Io, allocator: Allocator, text: []u8) void {
	defer allocator.free(text);

	copy(io, text);
}

fn detachOwned(io: Io, allocator: Allocator, text: []const u8, comptime run: fn (Io, Allocator, []u8) void) void {
	const owned = allocator.dupe(u8, text) catch return;

	const thread = std.Thread.spawn(.{}, run, .{ io, allocator, owned }) catch {
		allocator.free(owned);
		return;
	};
	thread.detach();
}

pub fn history(io: Io, allocator: Allocator, limit: usize) ![]u8 {
	return listRun(io, allocator, limit, list_argv);
}

fn listRun(io: Io, allocator: Allocator, limit: usize, argv: []const []const u8) ![]u8 {
	var child = try exec.spawn(io, .{
		.argv = argv,
		.stdin = .ignore,
		.stdout = .pipe,
		.stderr = .ignore,
	});
	defer child.kill(io);

	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	const source = child.stdout.?;
	var buffer: [4096]u8 = undefined;
	var lines: usize = 0;

	while (lines < limit) {
		const count = std.posix.read(source.handle, &buffer) catch break;
		if (count == 0) break;

		const start = out.items.len;
		try out.appendSlice(allocator, buffer[0..count]);

		for (buffer[0..count], 0..) |byte, index| {
			if (byte != '\n') continue;

			lines += 1;
			if (lines == limit) {
				out.shrinkRetainingCapacity(start + index + 1);
				break;
			}
		}
	}

	return out.toOwnedSlice(allocator);
}

pub fn decode(io: Io, allocator: Allocator, id: []const u8) !exec.Result {
	return decodeRun(io, allocator, &decodeArgs(id));
}

fn decodeArgs(id: []const u8) [3][]const u8 {
	return .{ "cliphist", "decode", id };
}

fn decodeRun(io: Io, allocator: Allocator, argv: []const []const u8) !exec.Result {
	return exec.runWith(io, allocator, argv, .{ .limit = decode_limit });
}

pub fn restore(io: Io, allocator: Allocator, id: []const u8) void {
	detachOwned(io, allocator, id, restoreOwned);
}

fn restoreOwned(io: Io, allocator: Allocator, id: []u8) void {
	defer allocator.free(id);

	stream(io, &decodeArgs(id), copy_argv);
}

fn stream(io: Io, source_argv: []const []const u8, sink_argv: []const []const u8) void {
	var source = exec.spawn(io, .{
		.argv = source_argv,
		.stdin = .ignore,
		.stdout = .pipe,
		.stderr = .ignore,
	}) catch return;
	defer source.kill(io);

	var sink = exec.spawn(io, .{
		.argv = sink_argv,
		.stdin = .{ .file = source.stdout.? },
		.stdout = .ignore,
		.stderr = .ignore,
	}) catch return;
	defer sink.kill(io);

	const pipe = source.stdout.?;
	source.stdout = null;
	pipe.close(io);

	_ = source.wait(io) catch {};
	_ = sink.wait(io) catch {};
}

pub fn watch(io: Io, allocator: Allocator) std.process.SpawnError!std.process.Child {
	const child = try exec.spawn(io, .{
		.argv = watch_argv,
		.stdin = .ignore,
		.stdout = .pipe,
		.stderr = .ignore,
	});

	if (child.id) |id| {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();

		const path = watchPath(io, arena.allocator()) catch "";
		const text = std.fmt.allocPrint(arena.allocator(), "{d}\n", .{id}) catch "";
		if (path.len > 0) proc.writeFileAtomic(io, arena.allocator(), path, text) catch {};
	}

	return child;
}

pub fn killStray(io: Io, allocator: Allocator) void {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();

	const arena_allocator = arena.allocator();
	const path = watchPath(io, arena_allocator) catch return;
	const pid = std.fmt.parseInt(std.posix.pid_t, std.mem.trim(u8, proc.readFileOr(io, arena_allocator, path), " \n"), 10) catch return;

	const comm_path = std.fmt.allocPrint(arena_allocator, "/proc/{d}/comm", .{pid}) catch return;
	const comm = std.mem.trim(u8, proc.readFileOr(io, arena_allocator, comm_path), " \n");

	if (std.mem.eql(u8, comm, "wl-paste")) _ = std.posix.kill(pid, std.posix.SIG.KILL) catch {};
}

fn watchPath(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudaemond-clipwatch.pid", .{proc.runtimeDir(io, allocator)});
}

fn send(io: Io, argv: []const []const u8, text: []const u8) void {
	var child = exec.spawn(io, .{
		.argv = argv,
		.stdin = .pipe,
		.stdout = .ignore,
		.stderr = .ignore,
	}) catch return;

	if (child.stdin) |stdin| {
		stdin.writeStreamingAll(io, text) catch {};
		child.stdin = null;
		stdin.close(io);
	}

	_ = child.wait(io) catch {};
}

fn testScript(tmp: *std.testing.TmpDir, name: []const u8, body: []const u8) ![]u8 {
	const io = std.testing.io;
	const file = try tmp.dir.createFile(io, name, .{ .truncate = true, .permissions = @enumFromInt(0o755) });
	defer file.close(io);

	try file.writeStreamingAll(io, body);

	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPathFile(io, name, &buffer);

	return std.testing.allocator.dupe(u8, buffer[0..len]);
}

test "files and images outrank their text form" {
	try std.testing.expectEqualStrings("text/uri-list", best("text/plain\ntext/uri-list\n"));
	try std.testing.expectEqualStrings("image/png", best("text/html\nimage/png\n"));
	try std.testing.expectEqualStrings("application/x-odd", best("application/x-odd\n"));
}

test "the clipboard receives the whole text on its stdin" {
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPath(std.testing.io, &buffer);
	const out = try std.fmt.allocPrint(std.testing.allocator, "{s}/out", .{buffer[0..len]});
	defer std.testing.allocator.free(out);

	send(std.testing.io, &.{ "sh", "-c", "cat > \"$1\"", "sh", out }, "hello\nthere");

	const got = try proc.readFile(std.testing.io, std.testing.allocator, out);
	defer std.testing.allocator.free(got);

	try std.testing.expectEqualStrings("hello\nthere", got);
}

test "history takes the first lines and honors the limit" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const script = try testScript(&tmp, "cliphist", "#!/bin/sh\nprintf '1\\ta\\n2\\tb\\n3\\tc\\n4\\td\\n'");
	defer allocator.free(script);

	const all = try listRun(io, allocator, 10, &.{ script, "list" });
	defer allocator.free(all);
	try std.testing.expectEqualStrings("1\ta\n2\tb\n3\tc\n4\td\n", all);

	const two = try listRun(io, allocator, 2, &.{ script, "list" });
	defer allocator.free(two);
	try std.testing.expectEqualStrings("1\ta\n2\tb\n", two);

	const none = try listRun(io, allocator, 0, &.{ script, "list" });
	defer allocator.free(none);
	try std.testing.expectEqualStrings("", none);
}

test "history stops reading once the limit is reached" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const script = try testScript(&tmp, "cliphist", "#!/bin/sh\nseq 1 100000\n");
	defer allocator.free(script);

	const got = try listRun(io, allocator, 3, &.{ script, "list" });
	defer allocator.free(got);

	try std.testing.expectEqualStrings("1\n2\n3\n", got);
}

test "decode passes the id literally to the program" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const script = try testScript(&tmp, "cliphist", "#!/bin/sh\nprintf '%s' \"$2\"\n");
	defer allocator.free(script);

	const id = "3; touch pwned; $(id)";
	const result = try decodeRun(io, allocator, &.{ script, "decode", id });
	defer result.deinit(allocator);

	try std.testing.expectEqualStrings(id, result.out);
	try std.testing.expectError(error.FileNotFound, tmp.dir.access(io, "pwned", .{}));
}

test "restore returns when the sink exits without reading" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const source = try testScript(&tmp, "source", "#!/bin/sh\nseq 1 10000000\n");
	defer allocator.free(source);

	stream(io, &.{source}, &.{"true"});
}

test "restore streams the decoded bytes into the clipboard command" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const source = try testScript(&tmp, "source", "#!/bin/sh\nprintf 'known\\nbytes\\n'");
	defer allocator.free(source);

	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	const len = try tmp.dir.realPath(io, &buffer);
	const out = try std.fmt.allocPrint(allocator, "{s}/out", .{buffer[0..len]});
	defer allocator.free(out);

	stream(io, &.{source}, &.{ "sh", "-c", "cat > \"$1\"", "sh", out });

	const got = try proc.readFile(io, allocator, out);
	defer allocator.free(got);

	try std.testing.expectEqualStrings("known\nbytes\n", got);
}

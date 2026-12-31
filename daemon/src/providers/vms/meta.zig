const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const access = @import("access.zig");

pub const Record = struct {
	name: []const u8,
	cid: u32,
	cores: u32,
	mem_mb: u32,
	gl: bool,
	backend: []const u8,
	pid: i32,
	audio_pid: i32,
	agent: []const u8,
	harness: []const u8,
	session: []const u8,
	session_title: []const u8,
	repo: []const u8 = "",
	net: []const u8 = "open",
	repo_share: bool = true,
	shares: []const access.Share = &.{},
	base: []const u8 = "",
	dirty: bool = false,
	packages: []const u8 = "",
	used_ms: i64 = 0,
	destroy_ms: i64,
};

pub const Stamp = struct {
	base: ?[]u8 = null,
	dirty: bool = false,
	packages: ?[]u8 = null,

	pub fn deinit(self: Stamp, allocator: std.mem.Allocator) void {
		if (self.base) |value| allocator.free(value);
		if (self.packages) |value| allocator.free(value);
	}
};

pub fn stamp(io: std.Io, allocator: std.mem.Allocator, repo: []const u8, dir: []const u8) Stamp {
	var out: Stamp = .{};

	if (exec.run(io, allocator, &.{ "git", "-C", repo, "rev-parse", "HEAD" })) |result| {
		out.base = allocator.dupe(u8, std.mem.trim(u8, result.out, " \r\n")) catch null;
		result.deinit(allocator);
	} else |_| {}

	if (exec.run(io, allocator, &.{ "git", "-C", repo, "status", "--porcelain" })) |result| {
		out.dirty = std.mem.trim(u8, result.out, " \r\n").len > 0;
		result.deinit(allocator);
	} else |_| {}

	out.packages = systemOf(io, allocator, dir);
	return out;
}

fn systemOf(io: std.Io, allocator: std.mem.Allocator, dir: []const u8) ?[]u8 {
	const path = std.fs.path.join(allocator, &.{ dir, "base", "manifest.json" }) catch return null;
	defer allocator.free(path);
	const body = proc.readFile(io, allocator, path) catch return null;
	defer allocator.free(body);
	var parsed = json.parse(allocator, body) catch return null;
	defer parsed.deinit();
	return allocator.dupe(u8, json.textAt(parsed.value, "system")) catch null;
}

test "the package stamp is the system in the image's manifest" {
	const io = std.testing.io;
	const a = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	defer a.free(root);
	try std.testing.expect(systemOf(io, a, root) == null);
	try tmp.dir.createDirPath(io, "base");
	try tmp.dir.writeFile(io, .{ .sub_path = "base/manifest.json", .data = "{\"version\":1,\"system\":\"/nix/store/x-nixos\"}" });
	const system = systemOf(io, a, root).?;
	defer a.free(system);
	try std.testing.expectEqualStrings("/nix/store/x-nixos", system);
}

pub fn encode(w: *std.Io.Writer, record: Record) !void {
	try w.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(record.name, .{}, w);
	try w.print(",\"cid\":{d},\"cores\":{d},\"memMb\":{d},\"gl\":{s},\"backend\":\"{s}\",\"pid\":{d},\"audioPid\":{d}", .{ record.cid, record.cores, record.mem_mb, if (record.gl) "true" else "false", record.backend, record.pid, record.audio_pid });
	const fields = [_]struct { []const u8, []const u8 }{
		.{ "agent", record.agent },
		.{ "harness", record.harness },
		.{ "session", record.session },
		.{ "sessionTitle", record.session_title },
		.{ "repo", record.repo },
		.{ "base", record.base },
	};
	for (fields) |f| {
		try w.print(",\"{s}\":", .{f[0]});
		try std.json.Stringify.encodeJsonString(f[1], .{}, w);
	}
	try w.writeByte(',');
	try access.encode(w, .{ .net = record.net, .repo = record.repo_share, .shares = record.shares });
	try w.print(",\"dirty\":{s},\"packages\":", .{if (record.dirty) "true" else "false"});
	try std.json.Stringify.encodeJsonString(record.packages, .{}, w);
	try w.print(",\"usedMs\":{d},\"destroyMs\":{d}}}", .{ record.used_ms, record.destroy_ms });
}

pub fn write(io: std.Io, allocator: std.mem.Allocator, dir: []const u8, record: Record) void {
	const path = std.fs.path.join(allocator, &.{ dir, "vm.json" }) catch return;
	defer allocator.free(path);
	var out: std.Io.Writer.Allocating = .init(allocator);
	defer out.deinit();
	encode(&out.writer, record) catch return;
	proc.writeFile(io, path, out.written()) catch {};
}

pub const Parsed = struct {
	name: []const u8,
	pid: i32,
	audio_pid: i32,
	sandbox: bool,
	gl: bool,
	agent: []const u8,
	harness: []const u8,
	session: []const u8,
	session_title: []const u8,
	repo: []const u8,
	net: []const u8,
	repo_share: bool,
	shares: []const access.Share,
	cid: u32,
	cores: u32,
	mem_mb: u32,
	used_ms: ?i64,
	destroy_ms: ?i64,
};

pub fn parse(a: std.mem.Allocator, value: json.Value) ?Parsed {
	const name = json.textAt(value, "name");
	if (name.len == 0) return null;
	const backend = json.textAt(value, "backend");
	const sandbox = std.mem.eql(u8, backend, "sandbox");
	const ac = access.parse(a, value) catch return null;
	return .{
		.name = name,
		.pid = @intCast(json.integer(json.field(value, "pid"))),
		.audio_pid = @intCast(json.integer(json.field(value, "audioPid"))),
		.sandbox = sandbox,
		.gl = json.flag(value, "gl"),
		.agent = json.textAt(value, "agent"),
		.harness = json.textAt(value, "harness"),
		.session = json.textAt(value, "session"),
		.session_title = json.textAt(value, "sessionTitle"),
		.repo = json.textAt(value, "repo"),
		.net = ac.net,
		.repo_share = ac.repo,
		.shares = ac.shares,
		.cid = @intCast(@max(json.integer(json.field(value, "cid")), 3)),
		.cores = @intCast(@max(json.integer(json.field(value, "cores")), @as(i64, if (sandbox) 0 else 1))),
		.mem_mb = @intCast(@max(json.integer(json.field(value, "memMb")), @as(i64, if (sandbox) 0 else 512))),
		.used_ms = if (json.field(value, "usedMs")) |v| @max(json.integer(v), 0) else null,
		.destroy_ms = if (json.field(value, "destroyMs")) |v| @max(json.integer(v), 0) else null,
	};
}

test "a written record reads back the same" {
	var buffer: [1024]u8 = undefined;
	var w = std.Io.Writer.fixed(&buffer);
	try encode(&w, .{
		.name = "we\"ird",
		.cid = 7,
		.cores = 2,
		.mem_mb = 2048,
		.gl = true,
		.backend = "gl",
		.pid = 42,
		.audio_pid = 9,
		.agent = "a",
		.harness = "h",
		.session = "s",
		.session_title = "t",
		.repo = "/w/tree",
		.net = "github,nixos.org",
		.repo_share = false,
		.shares = &.{.{ .host = "/srv/work", .guest = "/workspace", .rw = true }},
		.used_ms = 1234,
		.destroy_ms = 500,
	});

	var parsed = try json.parse(std.testing.allocator, w.buffered());
	defer parsed.deinit();
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const got = parse(arena.allocator(), parsed.value).?;
	try std.testing.expectEqualStrings("we\"ird", got.name);
	try std.testing.expectEqualStrings("/w/tree", got.repo);
	try std.testing.expectEqualStrings("github,nixos.org", got.net);
	try std.testing.expect(!got.repo_share and got.shares.len == 1 and got.shares[0].rw);
	try std.testing.expectEqualStrings("/workspace", got.shares[0].guest);
	try std.testing.expectEqual(@as(u32, 7), got.cid);
	try std.testing.expectEqual(@as(u32, 2048), got.mem_mb);
	try std.testing.expectEqual(@as(i32, 42), got.pid);
	try std.testing.expectEqual(@as(i32, 9), got.audio_pid);
	try std.testing.expect(got.gl and !got.sandbox);
	try std.testing.expectEqual(@as(?i64, 500), got.destroy_ms);
	try std.testing.expectEqual(@as(?i64, 1234), got.used_ms);
}

test "a record without a name is rejected and sandbox sizes may be zero" {
	var empty = try json.parse(std.testing.allocator, "{\"pid\":3}");
	defer empty.deinit();
	try std.testing.expect(parse(std.testing.allocator, empty.value) == null);

	var box = try json.parse(std.testing.allocator, "{\"name\":\"x\",\"backend\":\"sandbox\"}");
	defer box.deinit();
	const got = parse(std.testing.allocator, box.value).?;
	try std.testing.expectEqual(@as(u32, 0), got.cores);
	try std.testing.expectEqual(@as(?i64, null), got.destroy_ms);
	try std.testing.expectEqual(@as(?i64, null), got.used_ms);
}

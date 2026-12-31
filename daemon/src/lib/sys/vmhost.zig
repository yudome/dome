const std = @import("std");
const proc = @import("proc.zig");
const xdg = @import("paths.zig");
const exec = @import("exec.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const Status = enum { ok, warn, fail };

pub const Check = struct {
	name: []const u8,
	status: Status,
	detail: []const u8,
	fix: []const u8 = "",
};

pub const Tool = enum { qemu, virtiofsd, passt, dnsmasq, virgl, kwin };

const Place = struct { env: []const u8, name: []const u8, legacy: []const u8 = "" };

fn placeOf(wanted: Tool) Place {
	return switch (wanted) {
		.qemu => .{ .env = "YUDAE_QEMU", .name = "qemu-system-x86_64" },
		.virtiofsd => .{ .env = "YUDAE_VIRTIOFSD", .name = "virtiofsd", .legacy = "/usr/lib/virtiofsd" },
		.passt => .{ .env = "YUDAE_PASST", .name = "passt" },
		.dnsmasq => .{ .env = "YUDAE_DNSMASQ", .name = "dnsmasq" },
		.virgl => .{ .env = "YUDAE_VIRGL", .name = "virgl_render_server", .legacy = "/usr/lib/virgl_render_server" },
		.kwin => .{ .env = "YUDAE_KWIN", .name = "kwin_wayland" },
	};
}

pub fn tool(io: Io, a: Allocator, wanted: Tool) ?[]const u8 {
	const place = placeOf(wanted);
	return resolve(a, place, proc.env(io, a, place.env) orelse "", proc.env(io, a, "PATH") orelse "/usr/bin");
}

fn resolve(a: Allocator, place: Place, set: []const u8, search: []const u8) ?[]const u8 {
	var buffer: [std.fs.max_path_bytes]u8 = undefined;
	const found = if (set.len > 0)
		exec.which(&buffer, set, search)
	else
		exec.which(&buffer, place.name, search) orelse if (place.legacy.len > 0) exec.which(&buffer, place.legacy, "") else null;
	return a.dupe(u8, found orelse return null) catch null;
}

/// `{verdict, fail, warn, checks}` for `vm doctor`; the verdict is `gl` only when nothing fails.
pub fn report(io: Io, a: Allocator) ![]u8 {
	const golden = try std.fmt.allocPrint(a, "{s}/dotfiles/vm/images/current/golden.qcow2", .{std.fs.path.dirname(xdg.cacheDir(io, a)) orelse ""});
	const needs = [_]struct { []const u8, []const u8, Status, []const u8 }{
		.{ "kvm", "/dev/kvm", .fail, "load the kvm module" },
		.{ "vsock", "/dev/vhost-vsock", .fail, "load the vhost_vsock module" },
		.{ "gpu", "/dev/dri/renderD128", .fail, "load the GPU driver" },
		.{ "qemu", tool(io, a, .qemu) orelse "", .fail, "install qemu or set YUDAE_QEMU" },
		.{ "vulkan", tool(io, a, .virgl) orelse "", .warn, "install virglrenderer or set YUDAE_VIRGL; without it guests draw Vulkan on the CPU" },
		.{ "virtiofsd", tool(io, a, .virtiofsd) orelse "", .fail, "install virtiofsd or set YUDAE_VIRTIOFSD" },
		.{ "passt", tool(io, a, .passt) orelse "", .fail, "install passt or set YUDAE_PASST" },
		.{ "dnsmasq", tool(io, a, .dnsmasq) orelse "", .warn, "install dnsmasq or set YUDAE_DNSMASQ; restricted VM networks need it" },
		.{ "kwin", tool(io, a, .kwin) orelse "", .warn, "install kwin or set YUDAE_KWIN; without it a sandbox needs a running desktop" },
		.{ "golden", golden, .fail, "run nix run .#vm -- build" },
	};
	var list: [needs.len]Check = undefined;
	for (needs, &list) |need, *item| item.* = try expect(io, a, need[0], need[1], need[2], need[3]);
	return encode(a, &list);
}

fn encode(a: Allocator, list: []const Check) ![]u8 {
	var fail: usize = 0;
	var warn: usize = 0;
	for (list) |item| {
		if (item.status == .fail) fail += 1;
		if (item.status == .warn) warn += 1;
	}
	return std.fmt.allocPrint(a, "{f}", .{std.json.fmt(.{ .verdict = if (fail == 0) "gl" else "broken", .fail = fail, .warn = warn, .checks = list }, .{})});
}

fn expect(io: Io, a: Allocator, name: []const u8, path: []const u8, missing: Status, fix: []const u8) !Check {
	if (path.len > 0 and proc.exists(io, path)) return .{ .name = name, .status = .ok, .detail = path };
	return .{ .name = name, .status = missing, .detail = try std.fmt.allocPrint(a, "missing {s}", .{if (path.len > 0) path else name}), .fix = fix };
}

test "a missing need fails the verdict and a missing extra only warns" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const extra = try expect(std.testing.io, a, "vulkan", "/nonexistent/server", .warn, "install it");
	const need = try expect(std.testing.io, a, "kvm", "/nonexistent/kvm", .fail, "load it");
	try std.testing.expect(std.mem.startsWith(u8, try encode(a, &.{extra}), "{\"verdict\":\"gl\",\"fail\":0,\"warn\":1,"));
	try std.testing.expect(std.mem.startsWith(u8, try encode(a, &.{ extra, need }), "{\"verdict\":\"broken\",\"fail\":1,\"warn\":1,"));
}

test "a tool comes from its variable, then PATH, then the old path" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	for ([_][]const u8{ "set", "path/helper", "old" }) |file| {
		const at = try std.fs.path.join(a, &.{ root, file });
		try proc.writeFile(io, at, "");
		_ = std.os.linux.chmod((try a.dupeSentinel(u8, at, 0)).ptr, 0o755);
	}
	const place: Place = .{ .env = "", .name = "helper", .legacy = try std.fs.path.join(a, &.{ root, "old" }) };
	const set = try std.fs.path.join(a, &.{ root, "set" });
	const search = try std.fs.path.join(a, &.{ root, "path" });

	try std.testing.expectEqualStrings(set, resolve(a, place, set, search).?);
	try std.testing.expectEqualStrings(try std.fs.path.join(a, &.{ search, "helper" }), resolve(a, place, "", search).?);
	try std.testing.expectEqualStrings(place.legacy, resolve(a, place, "", "/nonexistent").?);
	try std.testing.expect(resolve(a, place, "/nonexistent/helper", search) == null);
	try std.testing.expect(resolve(a, .{ .env = "", .name = "yudae-no-such-tool" }, "", search) == null);
}

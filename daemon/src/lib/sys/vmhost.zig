const std = @import("std");
const proc = @import("proc.zig");
const xdg = @import("paths.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const Status = enum { ok, warn, fail };

pub const Check = struct {
	name: []const u8,
	status: Status,
	detail: []const u8,
	fix: []const u8 = "",
};

/// `{verdict, fail, warn, checks}` for `vm doctor`; the verdict is `gl` only when nothing fails.
pub fn report(io: Io, a: Allocator) ![]u8 {
	const golden = try std.fmt.allocPrint(a, "{s}/dotfiles/vm/images/current/golden.qcow2", .{std.fs.path.dirname(xdg.cacheDir(io, a)) orelse ""});
	const needs = [_]struct { []const u8, []const u8, Status, []const u8 }{
		.{ "kvm", "/dev/kvm", .fail, "load the kvm module" },
		.{ "vsock", "/dev/vhost-vsock", .fail, "load the vhost_vsock module" },
		.{ "gpu", "/dev/dri/renderD128", .fail, "load the GPU driver" },
		.{ "vulkan", "/usr/lib/virgl_render_server", .warn, "install virglrenderer; without it guests draw Vulkan on the CPU" },
		.{ "virtiofsd", "/usr/lib/virtiofsd", .fail, "install virtiofsd" },
		.{ "passt", "/usr/bin/passt", .fail, "install passt" },
		.{ "golden", golden, .fail, "run ./dome run vm -- images" },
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
	if (proc.exists(io, path)) return .{ .name = name, .status = .ok, .detail = path };
	return .{ .name = name, .status = missing, .detail = try std.fmt.allocPrint(a, "missing {s}", .{path}), .fix = fix };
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

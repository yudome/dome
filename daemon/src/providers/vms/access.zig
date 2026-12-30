const std = @import("std");
const json = @import("../../lib/text/json.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const max_shares = 8;

pub const Share = struct { host: []const u8, guest: []const u8, rw: bool };

/// What a guest may reach: kept in its `vm.json`, enforced on the host.
pub const Access = struct {
	net: []const u8 = "open",
	shares: []const Share = &.{},
	repo: bool = true,

	pub fn same(self: Access, other: Access) bool {
		if (self.repo != other.repo or !std.mem.eql(u8, self.net, other.net) or self.shares.len != other.shares.len) return false;
		for (self.shares, other.shares) |left, right| {
			if (left.rw != right.rw or !std.mem.eql(u8, left.host, right.host) or !std.mem.eql(u8, left.guest, right.guest)) return false;
		}
		return true;
	}
};

pub const Net = union(enum) { open, off, only: []const []const u8 };

const presets = std.StaticStringMap([]const []const u8).initComptime(.{
	.{ "github", &.{ "github.com", "githubusercontent.com", "githubassets.com" } },
	.{ "nix", &.{"nixos.org"} },
});

pub fn net(a: Allocator, text: []const u8) error{ BadNet, OutOfMemory }!Net {
	if (std.mem.eql(u8, text, "open")) return .open;
	if (std.mem.eql(u8, text, "off")) return .off;
	var only: std.ArrayList([]const u8) = .empty;
	errdefer only.deinit(a);
	var words = std.mem.splitScalar(u8, text, ',');
	while (words.next()) |word| {
		if (presets.get(word)) |domains| try only.appendSlice(a, domains) else if (isDomain(word)) try only.append(a, word) else return error.BadNet;
		if (only.items.len > 64) return error.BadNet;
	}
	return .{ .only = try only.toOwnedSlice(a) };
}

fn isDomain(text: []const u8) bool {
	if (text.len > 253 or std.mem.findScalar(u8, text, '.') == null) return false;
	var labels = std.mem.splitScalar(u8, text, '.');
	var last: []const u8 = "";
	while (labels.next()) |label| : (last = label) {
		if (label.len == 0 or label.len > 63 or label[0] == '-' or label[label.len - 1] == '-') return false;
		for (label) |char| if (!std.ascii.isAlphanumeric(char) and char != '-') return false;
	}
	for (last) |char| if (!std.ascii.isDigit(char)) return true;
	return false;
}

pub fn canonical(a: Allocator, text: []const u8) ![]const u8 {
	const parsed = try net(a, text);
	return switch (parsed) {
		.open => "open",
		.off => "off",
		.only => |domains| std.mem.join(a, ",", domains),
	};
}

/// The host folders one user's shares may never touch.
pub const Guard = struct { home: []const u8, dirs: []const []const u8 };

const system_dirs = [_][]const u8{ "/nix", "/etc", "/run", "/var", "/proc", "/sys", "/dev", "/boot", "/root", "/usr", "/bin", "/sbin", "/lib", "/lib64" };

/// Reads `<host folder>[:ro|:rw][=<guest path>]`; the host folder comes back with its links resolved.
pub fn share(io: Io, a: Allocator, guard: Guard, spec: []const u8) !Share {
	const at = std.mem.findLast(u8, spec, "=/");
	const left = if (at) |index| spec[0..index] else spec;
	const rw = std.mem.endsWith(u8, left, ":rw");
	const host = if (rw or std.mem.endsWith(u8, left, ":ro")) left[0 .. left.len - 3] else left;
	const real = try folder(io, a, guard, host);
	const guest = if (at) |index| try a.dupe(u8, spec[index + 1 ..]) else try std.fmt.allocPrint(a, "/mnt/{s}", .{std.fs.path.basename(real)});
	if (!guestPath(guest)) return error.BadGuestPath;
	return .{ .host = real, .guest = guest, .rw = rw };
}

fn folder(io: Io, a: Allocator, guard: Guard, path: []const u8) ![]const u8 {
	if (!std.fs.path.isAbsolute(path)) return error.BadShare;
	const real = Io.Dir.cwd().realPathFileAlloc(io, path, a) catch return error.ShareMissing;
	if ((Io.Dir.cwd().statFile(io, real, .{}) catch return error.ShareMissing).kind != .directory) return error.ShareNotFolder;
	if (!allowed(guard, real)) return error.ShareRefused;
	return real;
}

/// Run before every boot: a share must still be the folder it was when it was given.
pub fn check(io: Io, a: Allocator, guard: Guard, shares: []const Share) !void {
	if (shares.len > max_shares) return error.TooManyShares;
	for (shares, 0..) |item, index| {
		if (!std.mem.eql(u8, try folder(io, a, guard, item.host), item.host)) return error.ShareMoved;
		if (!guestPath(item.guest)) return error.BadGuestPath;
		for (shares[0..index]) |other| if (touches(item.guest, other.guest)) return error.SharesOverlap;
	}
}

fn allowed(guard: Guard, path: []const u8) bool {
	for ([_][]const u8{ guard.home, "/tmp" }) |dir| if (inside(dir, path)) return false;
	if (inside(path, guard.home) and path[guard.home.len + 1] == '.') return false;
	for ([_][]const []const u8{ &system_dirs, guard.dirs }) |dirs| for (dirs) |dir| if (touches(path, dir)) return false;
	return true;
}

fn guestPath(path: []const u8) bool {
	if (path.len < 2 or path.len > 200 or path[0] != '/') return false;
	for (path) |char| if (!std.ascii.isAlphanumeric(char) and std.mem.findScalar(u8, "/._-", char) == null) return false;
	var depth: usize = 0;
	var parts = std.mem.splitScalar(u8, path[1..], '/');
	while (parts.next()) |part| : (depth += 1) if (part.len == 0 or part[0] == '.') return false;
	if (touches(path, "/home/user/dotfiles")) return false;
	if (inside(path, "/home")) return depth > 2;
	return inside(path, "/workspace") or (depth > 1 and (inside(path, "/mnt") or inside(path, "/srv")));
}

fn inside(path: []const u8, dir: []const u8) bool {
	return dir.len == 1 or (std.mem.startsWith(u8, path, dir) and (path.len == dir.len or path[dir.len] == '/'));
}

fn touches(left: []const u8, right: []const u8) bool {
	return inside(left, right) or inside(right, left);
}

/// The image's kernel command line plus what `vm/guest/yudae-shares` mounts: share N is virtiofs tag `shareN`.
pub fn cmdline(a: Allocator, image: []const u8, shares: []const Share) ![]const u8 {
	if (shares.len == 0) return image;
	if (image.len == 0) return error.ShareNeedsKernel;
	var out: Io.Writer.Allocating = .init(a);
	try out.writer.print("{s} yudae.shares=", .{image});
	for (shares, 0..) |item, index| try out.writer.print("{s}{s}:{s}", .{ if (index > 0) "," else "", if (item.rw) "rw" else "ro", item.guest });
	if (out.written().len > 2047) return error.TooManyShares;
	return out.toOwnedSlice();
}

/// Reads what `vm.json` holds; a record from before these fields keeps the open network and the repo.
pub fn parse(a: Allocator, value: json.Value) !Access {
	var shares: std.ArrayList(Share) = .empty;
	for (json.listAt(value, "shares")) |item| try shares.append(a, .{
		.host = try a.dupe(u8, json.textAt(item, "host")),
		.guest = try a.dupe(u8, json.textAt(item, "guest")),
		.rw = json.flag(item, "rw"),
	});
	return .{
		.net = if (json.field(value, "net")) |field| try a.dupe(u8, json.text(field)) else "open",
		.shares = try shares.toOwnedSlice(a),
		.repo = json.field(value, "repoShare") == null or json.flag(value, "repoShare"),
	};
}

pub fn encode(w: *Io.Writer, access: Access) !void {
	try w.print("\"net\":{f},\"repoShare\":{},\"shares\":{f}", .{ std.json.fmt(access.net, .{}), access.repo, std.json.fmt(access.shares, .{}) });
}

test "a network is open, off or a list of real domain names" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expect(try net(a, "open") == .open);
	try std.testing.expect(try net(a, "off") == .off);
	const only = (try net(a, "nix,crates.io,Static.crates.io")).only;
	try std.testing.expectEqual(@as(usize, 3), only.len);
	try std.testing.expectEqualStrings("nixos.org", only[0]);
	try std.testing.expectEqualStrings("crates.io", only[1]);
	for ([_][]const u8{ "", "com", "a.com,", "open,a.com", "off,a.com", "1.2.3.4", "a.com/b.com", "a.com#53", "*.a.com", "-a.com", "a..com", "a.com b.com", "a.com\n", "::1", "a.1" }) |bad| {
		try std.testing.expectError(error.BadNet, net(a, bad));
	}
}

test "a network policy is stored canonically" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectEqualStrings("open", try canonical(a, "open"));
	try std.testing.expectEqualStrings("off", try canonical(a, "off"));
	try std.testing.expectEqualStrings("github.com,githubusercontent.com,githubassets.com,crates.io", try canonical(a, "github,crates.io"));
	try std.testing.expectError(error.BadNet, canonical(a, "bad domain"));
}

test "a share refuses the home, secrets, the system and everything around them" {
	const guard: Guard = .{ .home = "/home/u", .dirs = &.{ "/home/u/dome/vm/runs", "/data/config" } };
	for ([_][]const u8{ "/home/u/code", "/home/u/code/.git", "/home/uv/code", "/srv/x", "/tmp/work", "/home/u/dome/vm/scenarios", "/nixos" }) |good| {
		try std.testing.expect(allowed(guard, good));
	}
	for ([_][]const u8{ "/", "/home", "/home/u", "/home/u/.ssh", "/home/u/.config/x", "/home/u/.claude", "/nix", "/nix/store/x", "/etc", "/run/user/1000", "/var/lib", "/tmp", "/home/u/dome", "/home/u/dome/vm/runs/other", "/data", "/data/config/keys", "/dev/shm" }) |bad| {
		try std.testing.expect(!allowed(guard, bad));
	}
}

test "a guest path never covers the system" {
	for ([_][]const u8{ "/mnt/a", "/srv/a/b", "/workspace", "/workspace/a", "/home/user/code", "/home/u/code" }) |good| try std.testing.expect(guestPath(good));
	for ([_][]const u8{ "", "/", "/mnt", "/srv", "/home", "/home/user", "/home/user/dotfiles", "/home/user/dotfiles/vm", "/home/user/.ssh", "/etc", "/nix/store", "/run/x", "/usr/bin", "/mnt/../etc", "/mnt/./a", "/mnt//a", "/mnt/a/", "/mnt/a,rw:/etc", "/mnt/a b", "/mnt/a:b", "mnt/a", "/workspaces" }) |bad| {
		try std.testing.expect(!guestPath(bad));
	}
}

test "a share spec resolves links and is checked again at boot" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	for ([_][]const u8{ "home/code/api", "home/.ssh", "home/other" }) |dir| try tmp.dir.createDirPath(io, dir);
	try tmp.dir.writeFile(io, .{ .sub_path = "home/file", .data = "" });
	try tmp.dir.symLink(io, "../.ssh", "home/code/keys", .{});
	const home = try std.fs.path.join(a, &.{ root, "home" });
	const guard: Guard = .{ .home = home, .dirs = &.{} };
	const at = struct {
		fn of(alloc: Allocator, base: []const u8, rest: []const u8) []const u8 {
			return std.mem.concat(alloc, u8, &.{ base, rest }) catch unreachable;
		}
	}.of;

	const api = try share(io, a, guard, at(a, home, "/code/api"));
	try std.testing.expectEqualStrings("/mnt/api", api.guest);
	try std.testing.expect(!api.rw);
	const work = try share(io, a, guard, at(a, home, "/code/../code:rw=/workspace"));
	try std.testing.expectEqualStrings(at(a, home, "/code"), work.host);
	try std.testing.expectEqualStrings("/workspace", work.guest);
	try std.testing.expect(work.rw);

	try std.testing.expectError(error.ShareRefused, share(io, a, guard, at(a, home, "/code/keys:ro")));
	try std.testing.expectError(error.ShareRefused, share(io, a, guard, home));
	try std.testing.expectError(error.ShareNotFolder, share(io, a, guard, at(a, home, "/file")));
	try std.testing.expectError(error.ShareMissing, share(io, a, guard, at(a, home, "/nope")));
	try std.testing.expectError(error.BadShare, share(io, a, guard, "code"));
	try std.testing.expectError(error.BadGuestPath, share(io, a, guard, at(a, home, "/code=/etc")));

	try check(io, a, guard, &.{ api, work });
	try std.testing.expectError(error.SharesOverlap, check(io, a, guard, &.{ api, .{ .host = work.host, .guest = "/mnt/api/x", .rw = false } }));
	try tmp.dir.deleteDir(io, "home/code/api");
	try tmp.dir.symLink(io, "../other", "home/code/api", .{});
	try std.testing.expectError(error.ShareMoved, check(io, a, guard, &.{api}));
}

test "shares reach the guest on its command line and access survives the record" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const access: Access = .{ .net = "nix", .repo = false, .shares = &.{ .{ .host = "/h/a \"b\"", .guest = "/mnt/a", .rw = false }, .{ .host = "/h/c", .guest = "/workspace", .rw = true } } };
	try std.testing.expectEqualStrings("quiet yudae.shares=ro:/mnt/a,rw:/workspace", try cmdline(a, "quiet", access.shares));
	try std.testing.expectEqualStrings("quiet", try cmdline(a, "quiet", &.{}));
	try std.testing.expectError(error.ShareNeedsKernel, cmdline(a, "", access.shares));

	var out: Io.Writer.Allocating = .init(a);
	try out.writer.writeByte('{');
	try encode(&out.writer, access);
	try out.writer.writeByte('}');
	const back = try parse(a, (try json.parse(a, out.written())).value);
	try std.testing.expect(access.same(back));
	try std.testing.expect(!back.same(.{}));
	try std.testing.expect((try parse(a, (try json.parse(a, "{}")).value)).same(.{}));
}

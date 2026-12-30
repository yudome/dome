const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const fsd = @import("helper.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const Package = struct { name: []const u8, repo: []const u8 };

const system_manifest = "/etc/dome/malta/active.json";

pub fn render(io: Io, allocator: Allocator) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const inner = arena.allocator();

	const list = try malta(io, inner);

	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;
	try w.print("{{\"ok\":true,\"total\":0,\"explicit\":{d},\"orphans\":0,\"list\":[", .{list.len});

	for (list, 0..) |pkg, index| {
		if (index > 0) try w.writeAll(",");
		try w.writeAll("{\"name\":");
		try json.encodeText(w, pkg.name);
		try w.writeAll(",\"version\":\"\",\"size\":0,\"repo\":");
		try json.encodeText(w, pkg.repo);
		try w.writeAll(",\"explicit\":true,\"orphan\":false,\"aur\":false}");
	}

	try w.writeAll("],\"flatpak\":[");
	const flat = flatpak(io, inner) catch &.{};
	for (flat, 0..) |app, index| {
		if (index > 0) try w.writeAll(",");
		try w.writeAll("{\"name\":");
		try json.encodeText(w, app.name);
		try w.writeAll(",\"version\":");
		try json.encodeText(w, app.version);
		try w.print(",\"size\":{d},\"origin\":", .{app.size});
		try json.encodeText(w, app.origin);
		try w.writeAll(",\"installation\":");
		try json.encodeText(w, app.installation);
		try w.writeAll("}");
	}
	try w.writeAll("]}");

	return out.written();
}

fn malta(io: Io, allocator: Allocator) ![]const Package {
	const user = try std.fs.path.join(allocator, &.{ proc.configHome(io, allocator), "malta", "manifest.json" });
	var out: std.ArrayList(Package) = .empty;
	for ([_]Package{ .{ .name = user, .repo = "user" }, .{ .name = system_manifest, .repo = "system" } }) |source| {
		const body = proc.readFile(io, allocator, source.name) catch continue;
		try listManifest(allocator, &out, body, source.repo);
	}
	return out.items;
}

fn listManifest(allocator: Allocator, out: *std.ArrayList(Package), body: []const u8, repo: []const u8) !void {
	const parsed = json.parse(allocator, body) catch return;
	next: for (json.listAt(parsed.value, "packages")) |item| {
		const name = json.text(item);
		if (name.len == 0) continue;
		for (out.items) |known| if (std.mem.eql(u8, known.name, name)) continue :next;
		try out.append(allocator, .{ .name = name, .repo = repo });
	}
}

test "manifests list each package once and survive a broken file" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var out: std.ArrayList(Package) = .empty;
	try listManifest(a, &out, "{\"version\":1,\"packages\":[\"htop\",\"ripgrep\"],\"flatpaks\":[],\"addons\":[]}", "user");
	try listManifest(a, &out, "{\"version\":1,\"packages\":[\"ripgrep\",\"git\"]}", "system");
	try listManifest(a, &out, "{broken", "system");
	try std.testing.expectEqual(@as(usize, 3), out.items.len);
	try std.testing.expectEqualStrings("user", out.items[1].repo);
	try std.testing.expectEqualStrings("git", out.items[2].name);
	try std.testing.expectEqualStrings("system", out.items[2].repo);
}

const Flatpak = struct { name: []const u8, version: []const u8, size: u64, origin: []const u8, installation: []const u8 };

fn flatpak(io: Io, allocator: Allocator) ![]Flatpak {
	const result = exec.run(io, allocator, &.{ "flatpak", "list", "--columns=application,version,size,origin,installation" }) catch return &.{};
	if (result.code != 0) return &.{};

	var out: std.ArrayList(Flatpak) = .empty;
	var lines = std.mem.splitScalar(u8, result.out, '\n');
	while (lines.next()) |line| {
		if (line.len == 0) continue;
		var fields = std.mem.splitScalar(u8, line, '\t');

		const name = fields.next() orelse continue;
		const version = fields.next() orelse "";
		const size_text = fields.next() orelse "";
		const origin = fields.next() orelse "";
		const installation = fields.next() orelse "user";

		try out.append(allocator, .{
			.name = try allocator.dupe(u8, name),
			.version = try allocator.dupe(u8, version),
			.size = parseSize(size_text),
			.origin = try allocator.dupe(u8, origin),
			.installation = try allocator.dupe(u8, installation),
		});
	}

	return out.toOwnedSlice(allocator);
}

fn parseSize(text: []const u8) u64 {
	var parts = std.mem.tokenizeAny(u8, text, " \t");
	const number = parts.next() orelse return 0;
	const unit = parts.next() orelse "B";
	const value = std.fmt.parseFloat(f64, number) catch return 0;

	const multiplier: f64 = if (std.mem.eql(u8, unit, "GB"))
		1024.0 * 1024.0 * 1024.0
	else if (std.mem.eql(u8, unit, "MB"))
		1024.0 * 1024.0
	else if (std.mem.eql(u8, unit, "kB") or std.mem.eql(u8, unit, "KB"))
		1024.0
	else
		1.0;

	return @intFromFloat(@max(0, value * multiplier));
}

pub fn uninstall(io: Io, allocator: Allocator, args: json.Value, helper: bool) ![]u8 {
	const names = json.listAt(args, "names");
	if (names.len == 0) return error.Empty;

	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;

	if (!json.flag(args, "confirm")) {
		const installed_flatpak = flatpak(io, allocator) catch &.{};

		var space: u64 = 0;
		try w.writeAll("{\"ok\":false,\"error\":\"confirm\",\"items\":[");
		for (names, 0..) |item, index| {
			const name = json.text(item);
			var size: u64 = 0;

			for (installed_flatpak) |app| {
				if (std.mem.eql(u8, app.name, name)) size = app.size;
			}

			space += size;
			if (index > 0) try w.writeAll(",");
			try w.writeAll("{\"name\":");
			try json.encodeText(w, name);
			try w.print(",\"size\":{d}}}", .{size});
		}
		try w.print("],\"space\":{d}}}", .{space});
		return out.written();
	}

	var malta_names: std.ArrayList([]const u8) = .empty;
	var user_flatpak: std.ArrayList([]const u8) = .empty;
	var system_flatpak: std.ArrayList([]const u8) = .empty;
	const installed_flatpak = flatpak(io, allocator) catch &.{};

	for (names) |item| {
		const name = json.text(item);
		var found = false;

		for (installed_flatpak) |app| {
			if (!std.mem.eql(u8, app.name, name)) continue;
			found = true;
			if (std.mem.eql(u8, app.installation, "system")) {
				try system_flatpak.append(allocator, name);
			} else {
				try user_flatpak.append(allocator, name);
			}
		}

		if (!found) try malta_names.append(allocator, name);
	}

	var results: std.ArrayList(u8) = .empty;
	if (user_flatpak.items.len > 0) {
		var argv: std.ArrayList([]const u8) = .empty;
		try argv.append(allocator, "flatpak");
		try argv.append(allocator, "uninstall");
		try argv.append(allocator, "--user");
		try argv.append(allocator, "--noninteractive");
		try argv.append(allocator, "--assume-yes");
		for (user_flatpak.items) |name| try argv.append(allocator, name);
		const result = exec.run(io, allocator, argv.items) catch null;
		if (result) |value| {
			defer value.deinit(allocator);
			try results.appendSlice(allocator, value.out);
			if (value.code != 0) try results.appendSlice(allocator, value.err);
		}
	}

	if (system_flatpak.items.len > 0) {
		if (!helper) return error.HelperUnavailable;
		const text = try helperFlatpaks(allocator, system_flatpak.items);
		try results.appendSlice(allocator, text);
	}

	if (malta_names.items.len > 0) {
		const result = exec.run(io, allocator, try maltaArgv(allocator, malta_names.items)) catch return error.UninstallFailed;
		defer result.deinit(allocator);
		if (result.code != 0) return error.UninstallFailed;
		try results.appendSlice(allocator, result.out);
	}

	try w.writeAll("{\"ok\":true,\"out\":");
	try json.encodeText(w, results.items);
	try w.writeAll("}");
	return out.written();
}

pub fn clean(allocator: Allocator, args: json.Value) ![]u8 {
	return allocator.dupe(u8, if (json.flag(args, "confirm")) "{\"ok\":true,\"out\":\"no orphan packages\"}" else "{\"ok\":false,\"error\":\"confirm\",\"items\":[],\"space\":0}");
}

fn maltaArgv(allocator: Allocator, names: []const []const u8) ![]const []const u8 {
	for (names) |name| if (name.len == 0 or name[0] == '-') return error.BadName;
	return std.mem.concat(allocator, []const u8, &.{ &.{ "mt", "uninstall", "-y" }, names });
}

test "a package name cannot become a Malta option" {
	const argv = try maltaArgv(std.testing.allocator, &.{"htop"});
	defer std.testing.allocator.free(argv);
	try std.testing.expectEqual(@as(usize, 4), argv.len);
	try std.testing.expectEqualStrings("htop", argv[3]);
	try std.testing.expectError(error.BadName, maltaArgv(std.testing.allocator, &.{ "htop", "--all" }));
}

fn helperFlatpaks(allocator: Allocator, names: []const []const u8) ![]const u8 {
	var request: std.Io.Writer.Allocating = .init(allocator);
	try request.writer.writeAll("{\"action\":\"packages\",\"names\":[");
	for (names, 0..) |name, index| {
		if (index > 0) try request.writer.writeAll(",");
		try json.encodeText(&request.writer, name);
	}
	try request.writer.writeAll("]}");

	var reply = fsd.request(allocator, request.written()) catch |err| return switch (err) {
		error.ConnectFailed => error.HelperUnavailable,
		error.HelperDenied => error.UninstallFailed,
		else => err,
	};
	defer reply.deinit();
	return allocator.dupe(u8, json.textAt(reply.value, "out"));
}

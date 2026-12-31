const std = @import("std");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const sleep = @import("../../lib/sys/sleep.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Caller = struct {
	context: *anyopaque,
	callFn: *const fn (context: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8,

	fn call(self: Caller, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.callFn(self.context, method, args, allocator);
	}
};

pub fn run(io: Io, allocator: Allocator, caller: Caller, runs: []const u8, scenario: []const u8, args: json.Value, body: []const u8) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const parsed = json.parse(arena.allocator(), body) catch return error.ScenarioBad;

	const name = if (json.textAt(args, "name").len > 0) json.textAt(args, "name") else scenario;
	const context = json.field(parsed.value, "context") orelse json.Value{ .null = {} };

	var create_args: std.Io.Writer.Allocating = .init(allocator);
	const writer = &create_args.writer;
	try writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(name, .{}, writer);
	try writer.writeAll(",\"cores\":");
	try writer.print("{d}", .{json.integer(json.field(context, "cores"))});
	try writer.writeAll(",\"mem\":");
	try writer.print("{d}", .{json.integer(json.field(context, "mem"))});
	try writer.writeAll(",\"gl\":");
	try writer.writeAll(if (json.flag(context, "gl")) "true" else "false");
	const backend = if (json.textAt(args, "backend").len > 0) json.textAt(args, "backend") else json.textAt(context, "backend");
	if (backend.len > 0) {
		try writer.writeAll(",\"backend\":");
		try std.json.Stringify.encodeJsonString(backend, .{}, writer);
	}
	const from = if (json.textAt(args, "from").len > 0) json.textAt(args, "from") else json.textAt(context, "from");
	if (from.len > 0) {
		try writer.writeAll(",\"from\":");
		try std.json.Stringify.encodeJsonString(from, .{}, writer);
	}
	const cwd = json.textAt(args, "cwd");
	if (cwd.len > 0) {
		try writer.writeAll(",\"cwd\":");
		try std.json.Stringify.encodeJsonString(cwd, .{}, writer);
	}
	for ([_][]const u8{ "net", "shares", "repoShare" }) |key| {
		const value = json.field(args, key) orelse json.field(context, key) orelse continue;
		try writer.print(",\"{s}\":{f}", .{ key, std.json.fmt(value, .{}) });
	}
	if (json.flag(args, "dev") or json.flag(context, "dev")) try writer.writeAll(",\"dev\":true");
	try writer.writeAll("}");

	_ = try caller.call("create", (try json.parse(allocator, create_args.written())).value, allocator);

	var results: std.Io.Writer.Allocating = .init(allocator);
	const results_writer = &results.writer;
	try results_writer.writeAll("[");

	const shots = try std.fs.path.join(allocator, &.{ runs, "shots", name });
	var ok = true;
	var index: usize = 0;
	var failed: []const u8 = "null";

	for (json.listAt(parsed.value, "steps")) |step| {
		if (!ok) break;
		const action = json.textAt(step, "do");
		var result: []u8 = undefined;

		if (std.mem.eql(u8, action, "sleep")) {
			const ms = json.integer(json.field(step, "ms"));
			sleep.ms(@intCast(@max(ms, 0)));
			result = try allocator.dupe(u8, "{}");
		} else {
			var built: std.Io.Writer.Allocating = .init(allocator);
			const step_writer = &built.writer;
			try step_writer.writeAll("{\"name\":");
			try std.json.Stringify.encodeJsonString(name, .{}, step_writer);

			for ([_][]const u8{ "cmd", "text", "until", "path", "to", "action" }) |key| {
				if (json.field(step, key)) |value| {
					try step_writer.writeAll(",");
					try std.json.Stringify.encodeJsonString(key, .{}, step_writer);
					try step_writer.writeAll(":");
					try step_writer.print("{f}", .{std.json.fmt(value, .{})});
				}
			}

			for ([_][]const u8{ "x", "y", "toX", "toY", "steps", "button", "timeout" }) |key| {
				if (json.field(step, key)) |value| {
					try step_writer.writeAll(",");
					try std.json.Stringify.encodeJsonString(key, .{}, step_writer);
					try step_writer.writeAll(":");
					try step_writer.print("{f}", .{std.json.fmt(value, .{})});
				}
			}

			if (json.field(step, "keys")) |keys| {
				try step_writer.writeAll(",\"keys\":");
				try step_writer.print("{f}", .{std.json.fmt(keys, .{})});
			}

			if (std.mem.eql(u8, action, "screenshot") and json.textAt(step, "path").len == 0) {
				const shot_path = try std.fmt.allocPrint(allocator, "{s}/shot-{d}.png", .{ shots, fmt.nowMs(io) });
				try step_writer.writeAll(",\"path\":");
				try std.json.Stringify.encodeJsonString(shot_path, .{}, step_writer);
			}

			try step_writer.writeAll("}");

			result = caller.call(action, (try json.parse(allocator, built.written())).value, allocator) catch |err| {
				ok = false;
				failed = try failure(allocator, index, step, @errorName(err), "null");
				break;
			};
		}

		if (json.field(step, "code")) |want| {
			const got = json.integer(json.field((try json.parse(allocator, result)).value, "code"));
			if (got != json.integer(want)) {
				ok = false;
				failed = try failure(allocator, index, step, "WrongCode", result);
			}
		}

		if (index > 0) try results_writer.writeAll(",");
		try results_writer.writeAll(result);
		index += 1;
	}

	try results_writer.writeAll("]");

	const keep = json.flag(args, "keep") or json.flag(context, "keep") or json.flag(parsed.value, "keep");
	const kept = !(ok and !keep);
	if (!kept) _ = destroy(caller, name, allocator) catch {};

	return std.fmt.allocPrint(allocator, "{{\"scenario\":\"{s}\",\"name\":\"{s}\",\"ok\":{s},\"kept\":{s},\"proof\":\"{s}\",\"failed\":{s},\"steps\":{s}}}", .{
		scenario,
		name,
		if (ok) "true" else "false",
		if (kept) "true" else "false",
		shots,
		failed,
		results.written(),
	});
}

fn destroy(caller: Caller, name: []const u8, allocator: Allocator) ![]u8 {
	var out: std.Io.Writer.Allocating = .init(allocator);
	try out.writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(name, .{}, &out.writer);
	try out.writer.writeAll("}");
	return caller.call("destroy", (try json.parse(allocator, out.written())).value, allocator);
}

/// The first failing scenario step: its 1-based number, action, error, the step as written and,
/// for a wrong exit code, what the step returned.
fn failure(allocator: Allocator, index: usize, step: json.Value, err: []const u8, got: []const u8) ![]u8 {
	return std.fmt.allocPrint(allocator, "{{\"step\":{d},\"do\":{f},\"error\":\"{s}\",\"detail\":{f},\"got\":{s}}}", .{
		index + 1,
		std.json.fmt(json.textAt(step, "do"), .{}),
		err,
		std.json.fmt(step, .{}),
		got,
	});
}

const Fake = struct {
	log: std.Io.Writer.Allocating,
	code: i64,
	dev: bool = false,

	fn call(context: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const self: *Fake = @ptrCast(@alignCast(context));
		if (std.mem.eql(u8, method, "create")) self.dev = json.flag(args, "dev");
		try self.log.writer.print("{s}:{s};", .{ method, json.textAt(args, "name") });
		return std.fmt.allocPrint(allocator, "{{\"code\":{d}}}", .{self.code});
	}
};

test "a passing scenario creates, runs its steps and destroys the vm" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var fake: Fake = .{ .log = .init(a), .code = 0 };
	const caller: Caller = .{ .context = &fake, .callFn = Fake.call };
	const body = "{\"context\":{\"cores\":2,\"mem\":1024},\"steps\":[{\"do\":\"exec\",\"cmd\":\"true\",\"code\":0}]}";
	const args = (try json.parse(a, "{}")).value;

	const out = try run(std.testing.io, a, caller, "/repo", "demo", args, body);
	try std.testing.expect(!fake.dev);
	try std.testing.expectEqualStrings("create:demo;exec:demo;destroy:demo;", fake.log.written());
	try std.testing.expect(std.mem.indexOf(u8, out, "\"ok\":true,\"kept\":false") != null);
}

test "a dev scenario passes dev to create like vm create --dev" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var fake: Fake = .{ .log = .init(a), .code = 0 };
	const caller: Caller = .{ .context = &fake, .callFn = Fake.call };
	const body = "{\"context\":{\"cores\":2,\"mem\":1024},\"steps\":[]}";
	const args = (try json.parse(a, "{\"dev\":true}")).value;

	const out = try run(std.testing.io, a, caller, "/repo", "demo", args, body);
	try std.testing.expect(fake.dev);
	try std.testing.expectEqualStrings("create:demo;destroy:demo;", fake.log.written());
	try std.testing.expect(std.mem.indexOf(u8, out, "\"ok\":true,\"kept\":false") != null);

	var context_fake: Fake = .{ .log = .init(a), .code = 0 };
	const context_caller: Caller = .{ .context = &context_fake, .callFn = Fake.call };
	const context_args = (try json.parse(a, "{}")).value;
	_ = try run(std.testing.io, a, context_caller, "/repo", "demo", context_args, "{\"context\":{\"cores\":2,\"mem\":1024,\"dev\":true},\"steps\":[]}");
	try std.testing.expect(context_fake.dev);
}

test "a wrong exit code stops the scenario and keeps the vm" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var fake: Fake = .{ .log = .init(a), .code = 1 };
	const caller: Caller = .{ .context = &fake, .callFn = Fake.call };
	const body = "{\"steps\":[{\"do\":\"exec\",\"cmd\":\"false\",\"code\":0},{\"do\":\"exec\",\"cmd\":\"true\"}]}";
	const args = (try json.parse(a, "{\"name\":\"box\"}")).value;

	const out = try run(std.testing.io, a, caller, "/repo", "demo", args, body);
	try std.testing.expectEqualStrings("create:box;exec:box;", fake.log.written());
	try std.testing.expect(std.mem.indexOf(u8, out, "\"ok\":false,\"kept\":true") != null);
	try std.testing.expect(std.mem.indexOf(u8, out, "\"error\":\"WrongCode\"") != null);
}

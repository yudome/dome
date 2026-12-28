const std = @import("std");
const json = @import("../lib/text/json.zig");
const proc = @import("../lib/sys/proc.zig");
const sock = @import("../lib/sys/sock.zig");
const benchmod = @import("../bench/bench.zig");
const bench_wallpaper = @import("../bench/wallpaper.zig");
const sleep = @import("../lib/sys/sleep.zig");
const environ = @import("../lib/sys/environ.zig");
const exec = @import("../lib/sys/exec.zig");
const hypr = @import("../lib/desktop/hypr.zig");
const human = @import("human.zig");
const wayland = @import("../lib/desktop/wayland.zig");
const span = @import("../lib/text/span.zig");
const grid = @import("../engines/terminal/grid.zig");
const vmhost = @import("../lib/sys/vmhost.zig");
const manifest = @import("../lib/text/manifest.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub var json_out = false;

pub fn state(io: Io, args: []const []const u8) !void {
	const body = try fetch(io);
	defer std.heap.smp_allocator.free(body);
	showDepth(io, body, 1);
	_ = args;
}

pub fn fetch(io: Io) ![]u8 {
	return sock.state(io, std.heap.smp_allocator) catch |err| {
		std.debug.print("{s}\n", .{if (err == error.NoReply) "yudaemond sent no state" else "yudaemond is not running"});
		std.process.exit(2);
	};
}

/// `{"call":{"target":…,"method":…,"args":…}}` with every string escaped.
fn callMessage(allocator: Allocator, target: []const u8, method: []const u8, args: anytype) ![]u8 {
	return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .call = .{ .target = target, .method = method, .args = args } }, .{})});
}

/// `yudae wallpaper grid [frames]` reads frames from the grid socket, like a presenter, and prints
/// the last one as text. Connecting resumes a playing program, so later frames show it moving.
pub fn wallpaper(io: Io, args: []const []const u8) !void {
	if (args.len < 3 or !std.mem.eql(u8, args[2], "grid")) {
		std.debug.print("usage: yudae wallpaper grid [frames]\n", .{});
		std.process.exit(2);
	}
	const allocator = std.heap.smp_allocator;
	const frames = if (args.len > 3) std.fmt.parseInt(u32, args[3], 10) catch 1 else 1;
	const path = try grid.socketPath(io, allocator);
	var buffer: [16]u8 = undefined;
	var connection = sock.Connection.connect(path, &buffer) catch {
		std.debug.print("no grid at {s}: yudaemond is not running a terminal wallpaper\n", .{path});
		std.process.exit(1);
	};
	defer connection.close();
	const timeout: std.os.linux.timeval = .{ .sec = 3, .usec = 0 };
	_ = std.os.linux.setsockopt(connection.fd, std.os.linux.SOL.SOCKET, std.os.linux.SO.RCVTIMEO, std.mem.asBytes(&timeout), @sizeOf(std.os.linux.timeval));

	var last: ?[]u8 = null;
	var count: u32 = 0;
	while (count < @max(frames, 1)) : (count += 1) {
		const frame = grid.readFrame(allocator, connection.fd) catch break;
		if (last) |old| allocator.free(old);
		last = frame;
	}
	const frame = last orelse {
		std.debug.print("no frame yet\n", .{});
		std.process.exit(1);
	};
	const header = grid.decodeHeader(frame).?;
	const text = try grid.frameText(allocator, frame);
	var out: [4096]u8 = undefined;
	var writer = std.Io.File.stdout().writer(io, &out);
	try writer.interface.print("# seq {d} {d}x{d} atlas {s} cell {d}x{d} frames {d}\n", .{ header.seq, header.cols, header.rows, if (header.atlas < 2) ([_][]const u8{ "ascii8", "mono" })[header.atlas] else "?", header.cell_w, header.cell_h, count });
	try writer.interface.writeAll(text);
	try writer.interface.flush();
}

pub fn transition(io: Io, args: []const []const u8) !void {
	if (args.len < 4 or !std.mem.eql(u8, args[2], "check")) {
		std.debug.print("usage: yudae transition check <transition.frag>\n", .{});
		std.process.exit(2);
	}

	const source = proc.readFileLimit(io, std.heap.smp_allocator, args[3], 256 * 1024) catch |err| {
		std.debug.print("{s}: {s}\n", .{ args[3], @errorName(err) });
		std.process.exit(1);
	};
	const shader = try std.heap.smp_allocator.dupeSentinel(u8, source, 0);

	var err: [4096]u8 = undefined;
	if (!wayland.checkShader(shader, &err)) {
		std.debug.print("{s}: {s}\n", .{ args[3], std.mem.sliceTo(&err, 0) });
		std.process.exit(1);
	}

	std.debug.print("ok {s}\n", .{args[3]});
}

pub fn files(io: Io, args: []const []const u8) !void {
	if (args.len < 3 or !std.mem.eql(u8, args[2], "rebuild")) {
		std.debug.print("usage: yudae files rebuild\n", .{});
		std.process.exit(2);
	}
	try send(io, "{\"cmd\":{\"launcher\":{\"rebuildFiles\":true}}}");
}

pub fn logout(io: Io, _: []const []const u8) !void {
	try send(io, "{\"cmd\":{\"system\":{\"logout\":true}}}");
}

pub fn caffeine(io: Io, args: []const []const u8) !void {
	const allocator = std.heap.smp_allocator;
	const text = std.mem.trim(u8, try std.mem.join(allocator, " ", args[2..]), " \t");
	defer allocator.free(text);

	if (text.len > 0 and
		!std.ascii.eqlIgnoreCase(text, "on") and
		!std.ascii.eqlIgnoreCase(text, "off") and
		!std.ascii.eqlIgnoreCase(text, "toggle") and
		span.parse(text) == null)
	{
		std.debug.print("usage: yudae caff [on|off|<seconds|minutes|hours>]\n", .{});
		std.process.exit(2);
	}

	const line = try std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .cmd = .{ .system = .{ .caffeine = text } } }, .{})});
	defer allocator.free(line);
	try send(io, line);
}

pub fn still(io: Io, args: []const []const u8) !void {
	const script = try std.fmt.allocPrint(std.heap.smp_allocator, "{s}/daemon/still.py", .{proc.repo(io, std.heap.smp_allocator)});
	const err = std.process.replace(io, .{ .argv = if (args.len > 2) &.{ "python3", script, args[2] } else &.{ "python3", script } });
	std.debug.print("yudae still: {t}\n", .{err});
	std.process.exit(1);
}

pub fn lock(io: Io, _: []const []const u8) !void {
	try send(io, "{\"cmd\":{\"lockscreen\":{\"lock\":true}}}");
}

pub fn shot(io: Io, args: []const []const u8) !void {
	const kind = if (args.len > 2) args[2] else "";
	if (!std.mem.eql(u8, kind, "full") and !std.mem.eql(u8, kind, "region") and !std.mem.eql(u8, kind, "ocr")) {
		std.debug.print("usage: yudae shot full|region|ocr\n", .{});
		std.process.exit(2);
	}

	const allocator = std.heap.smp_allocator;
	const line = try std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .cmd = .{ .screenshot = .{ .shot = kind } } }, .{})});
	defer allocator.free(line);
	try send(io, line);
}

fn send(io: Io, line: []const u8) !void {
	var read_buffer: [4096]u8 = undefined;
	var connection = sock.daemon(io, &read_buffer) catch {
		std.debug.print("yudaemond is not running\n", .{});
		std.process.exit(2);
	};
	defer connection.close();

	try connection.writeLine(line);
}

pub fn doctor(io: Io, _: []const []const u8) !void {
	const body = try fetch(io);
	defer std.heap.smp_allocator.free(body);

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const parsed = json.parse(allocator, body) catch {
		std.debug.print("state unreadable\n", .{});
		std.process.exit(2);
	};
	const value = parsed.value;

	var out: std.Io.Writer.Allocating = .init(allocator);
	const w = &out.writer;
	try w.writeAll("{");
	if (json.field(value, "opencode")) |provider| {
		try w.print("\"opencode\":{{\"up\":{},\"state\":", .{json.flag(provider, "connected")});
		try std.json.Stringify.encodeJsonString(json.textAt(provider, "state"), .{}, w);
		try w.writeAll(",\"error\":");
		try std.json.Stringify.encodeJsonString(json.textAt(provider, "usageError"), .{}, w);
		try w.writeAll("}");
	} else try w.writeAll("\"opencode\":null");
	if (json.field(value, "codex")) |provider| try w.print(",\"codex\":{}", .{json.flag(provider, "signedIn")});
	if (json.field(value, "weather")) |provider| try w.print(",\"weather\":{}", .{json.integer(json.field(provider, "fetched")) > 0});
	if (json.field(value, "github")) |provider| try w.print(",\"github\":{}", .{json.textAt(provider, "login").len > 0});
	if (json.field(value, "cursor")) |provider| try w.print(",\"cursor\":{}", .{json.flag(provider, "valid")});
	try w.writeAll("}");

	if (json_out) return printResult(io, out.written());

	var text: std.Io.Writer.Allocating = .init(allocator);
	const t = &text.writer;
	if (json.field(value, "opencode")) |provider| {
		const usage = json.textAt(provider, "usageError");
		try t.print("opencode  {s}  {s}{s}{s}\n", .{ if (json.flag(provider, "connected")) "up  " else "down", json.textAt(provider, "state"), if (usage.len > 0) "  " else "", usage });
	} else try t.writeAll("opencode  missing\n");
	if (json.field(value, "codex")) |provider| try t.print("codex     {s}\n", .{if (json.flag(provider, "signedIn")) "up" else "down"});
	if (json.field(value, "weather")) |provider| try t.print("weather   {s}\n", .{if (json.integer(json.field(provider, "fetched")) > 0) "up" else "down"});
	if (json.field(value, "github")) |provider| try t.print("github    {s}\n", .{if (json.textAt(provider, "login").len > 0) "up" else "down"});
	if (json.field(value, "cursor")) |provider| try t.print("cursor    {s}\n", .{if (json.flag(provider, "valid")) "up" else "down"});
	printResult(io, std.mem.trimEnd(u8, text.written(), "\n"));
}

pub fn restart(io: Io, _: []const []const u8) !void {
	const allocator = std.heap.smp_allocator;
	const user = exec.run(io, allocator, &.{ "systemctl", "--user", "restart", "yudaemond" }) catch {
		std.debug.print("yudae: systemctl is not available\n", .{});
		std.process.exit(1);
	};
	defer user.deinit(allocator);
	if (user.code != 0) {
		const system = exec.run(io, allocator, &.{ "systemctl", "restart", "yudaemond" }) catch std.process.exit(1);
		defer system.deinit(allocator);
		if (system.code != 0) {
			std.debug.print("yudae: restart failed: {s}", .{if (std.mem.indexOf(u8, user.err, "not found") != null) system.err else user.err});
			std.process.exit(1);
		}
	}

	var tries: usize = 0;
	while (tries < 100) : (tries += 1) {
		if (probe(io)) |pid| {
			var buffer: [256]u8 = undefined;
			const body = std.fmt.bufPrint(&buffer, "{{\"restarted\":true,\"pid\":{d}}}", .{pid}) catch return;
			if (json_out) return printResult(io, body);
			const line = std.fmt.bufPrint(&buffer, "yudaemond restarted, pid {d}", .{pid}) catch return;
			return printResult(io, line);
		}
		sleep.ms(100);
	}

	std.debug.print("yudaemond did not come back within 10s\n", .{});
	std.process.exit(1);
}

fn probe(io: Io) ?i64 {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();
	const message = sock.state(io, allocator) catch return null;
	const parsed = json.parse(allocator, message) catch return null;
	return json.integer(json.deep(parsed.value, &.{ "daemon", "pid" }));
}

pub const Bench = struct {
	name: []const u8,
	run: *const fn (Io, []const []const u8) anyerror!void,
};

pub var benches: []const Bench = &.{};

pub fn findBench(name: []const u8) ?Bench {
	for (benches) |entry| {
		if (std.mem.eql(u8, entry.name, name)) return entry;
	}
	return null;
}

pub fn bench(io: Io, args: []const []const u8) !void {
	if (args.len > 2) {
		if (findBench(args[2])) |entry| return entry.run(io, args[2..]);
	}
	if (args.len > 2 and std.mem.eql(u8, args[2], "wallpaper")) return bench_wallpaper.run(io, args[2..]);

	return benchmod.run(io, args);
}


pub fn plugin(io: Io, args: []const []const u8) !void {
	if (args.len < 3) {
		std.debug.print("usage: yudae plugin <list|build|load|unload|theme|add|update|reload|manifest> [id|url|dir]\n", .{});
		std.process.exit(2);
	}

	const method = args[2];
	const rest = args[3..];
	if (std.mem.eql(u8, method, "manifest")) {
		if (rest.len == 0) {
			std.debug.print("usage: yudae plugin manifest <dir>\n", .{});
			std.process.exit(2);
		}
		var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
		defer arena.deinit();
		const body = try manifest.manifestJson(io, arena.allocator(), rest[0]);
		printResult(io, body);
		if (std.mem.startsWith(u8, body, "{\"ok\":false")) std.process.exit(1);
		return;
	}
	const needs_id = std.mem.eql(u8, method, "build") or std.mem.eql(u8, method, "load") or
		std.mem.eql(u8, method, "unload") or std.mem.eql(u8, method, "update") or std.mem.eql(u8, method, "theme");

	if (needs_id and rest.len == 0) {
		std.debug.print("usage: yudae plugin {s} <id>\n", .{method});
		std.process.exit(2);
	}

	if (std.mem.eql(u8, method, "add") and rest.len == 0) {
		std.debug.print("usage: yudae plugin add <git-url>\n", .{});
		std.process.exit(2);
	}

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const message = if (needs_id)
		try callMessage(allocator, "plugins", method, .{ .id = rest[0] })
	else if (std.mem.eql(u8, method, "add"))
		try callMessage(allocator, "plugins", method, .{ .url = rest[0] })
	else
		try callMessage(allocator, "plugins", method, .{});

	const result = roundTrip(io, allocator, message, false) catch std.process.exit(1);
	show(io, result);
}

pub fn call(io: Io, args: []const []const u8) !void {
	var quiet = false;
	var index: usize = 2;

	while (index < args.len and args[index].len > 0 and args[index][0] == '-') {
		if (std.mem.eql(u8, args[index], "-q")) quiet = true;
		index += 1;
	}

	if (index + 1 >= args.len) {
		std.debug.print("usage: yudae call [-q] <target> <method> [args...]\n", .{});
		std.process.exit(2);
	}

	const target = args[index];
	const method = args[index + 1];
	const rest = args[index + 2 ..];

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const args_value: json.Value = switch (rest.len) {
		0 => .{ .object = .empty },
		1 => argValue(allocator, rest[0]),
		else => blk: {
			var list: std.json.Array = .init(allocator);
			for (rest) |arg| try list.append(argValue(allocator, arg));
			break :blk .{ .array = list };
		},
	};

	const result = roundTrip(io, allocator, try callMessage(allocator, target, method, args_value), quiet) catch {
		if (quiet) return;
		std.process.exit(1);
	};

	if (!quiet and result.len > 0 and !std.mem.eql(u8, result, "{}")) show(io, result);
}

pub fn ui(io: Io, args: []const []const u8) !void {
	if (args.len < 3 or !std.mem.eql(u8, args[2], "tree")) {
		std.debug.print("usage: yudae ui tree\n", .{});
		std.process.exit(2);
	}

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();

	const result = roundTrip(io, arena.allocator(), try callMessage(arena.allocator(), "ui", "tree", .{}), false) catch std.process.exit(1);
	show(io, result);
}


fn envText(keys: []const [*:0]const u8) []const u8 {
	for (keys) |key| {
		if (std.c.getenv(key)) |value| {
			const text = std.mem.span(value);
			if (text.len > 0) return text;
		}
	}

	return "";
}

fn agentHarness() []const u8 {
	const direct = envText(&.{"AI_AGENT"});
	if (direct.len > 0) return direct;
	if (std.c.getenv("OPENCODE") != null) return "opencode";
	if (std.c.getenv("CLAUDECODE") != null) return "claude";
	if (std.c.getenv("CODEX_HOME") != null) return "codex";
	return "";
}

fn agentSession() []const u8 {
	return envText(&.{ "OPENCODE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CODEX_SESSION_ID" });
}

fn stampVm(io: Io, allocator: Allocator, name: []const u8) void {
	if (name.len == 0) return;

	const harness = agentHarness();
	const session = agentSession();
	if (harness.len == 0 and session.len == 0) return;

	const message = callMessage(allocator, "vms", "agent", .{ .name = name, .harness = harness, .session = session }) catch return;
	_ = roundTrip(io, allocator, message, true) catch {};
}

pub fn open(io: Io, args: []const []const u8) !void {
	if (args.len < 3) {
		std.debug.print("usage: yudae open <vm> [app]\n", .{});
		std.process.exit(2);
	}

	const name = args[2];

	if (args.len < 4) {
		var view_args = [_][]const u8{ "yudae", "vm", "view", name };
		return virtualMachines(io, &view_args);
	}

	const app_name = args[3];

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const message = try callMessage(allocator, "vms", "gui", .{ .name = name, .app = app_name });
	const result = roundTrip(io, allocator, message, false) catch std.process.exit(1);
	show(io, result);
}

pub fn virtualMachines(io: Io, args: []const []const u8) !void {
	if (args.len < 3) {
		std.debug.print("usage: yudae vm <create|list|start|stop|exec|push|pull|screenshot|record|key|type|click|move|drag|wait|sleep|wake|destroy|snapshot|restore|fork|state|view|scenario|doctor> [args...] [--sandbox [--dev]]\n", .{});
		std.process.exit(2);
	}

	if (std.mem.eql(u8, args[2], "doctor")) {
		var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const body = try vmhost.report(io, a);
		if (json_out) return printResult(io, body);
		const parsed = try json.parse(a, body);
		var out: std.Io.Writer.Allocating = .init(a);
		for (json.listAt(parsed.value, "checks")) |item| {
			try out.writer.print("{s:<24} {s:<4} {s}", .{ json.textAt(item, "name"), json.textAt(item, "status"), json.textAt(item, "detail") });
			const fix = json.textAt(item, "fix");
			if (fix.len > 0) try out.writer.print(" | {s}", .{fix});
			try out.writer.writeAll("\n");
		}
		try out.writer.print("\nverdict: {s}", .{json.textAt(parsed.value, "verdict")});
		return printResult(io, out.written());
	}

	const method = if (std.mem.eql(u8, args[2], "scenario")) "run_scenario" else args[2];
	const rest = args[3..];

	if (std.mem.eql(u8, method, "view")) {
		if (rest.len == 0) {
			std.debug.print("usage: yudae vm view <name>\n", .{});
			std.process.exit(2);
		}

		var view_arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
		defer view_arena.deinit();
		const view_allocator = view_arena.allocator();

		stampVm(io, view_allocator, rest[0]);

		const message = try vmCall(view_allocator, "view", rest[0]);
		const result = roundTrip(io, view_allocator, message, false) catch std.process.exit(1);

		const start = try vmCall(view_allocator, "start", rest[0]);
		_ = roundTrip(io, view_allocator, start, true) catch {};

		show(io, result);
		return;
	}

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	var fields: Fields = .{ .allocator = allocator };
	var index: usize = 0;
	var name: []const u8 = "";
	var positional: std.ArrayList([]const u8) = .empty;

	while (index < rest.len) : (index += 1) {
		const arg = rest[index];

		if (std.mem.eql(u8, arg, "--cores") and index + 1 < rest.len) {
			index += 1;
			try fields.raw("cores", rest[index]);
		} else if (std.mem.eql(u8, arg, "--mem") and index + 1 < rest.len) {
			index += 1;
			try fields.raw("mem", rest[index]);
		} else if (std.mem.eql(u8, arg, "--from") and index + 1 < rest.len) {
			index += 1;
			try fields.text("from", rest[index]);
		} else if (std.mem.eql(u8, arg, "--agent") and index + 1 < rest.len) {
			index += 1;
			try fields.text("agent", rest[index]);
		} else if (std.mem.eql(u8, arg, "--tag") and index + 1 < rest.len) {
			index += 1;
			try fields.text("tag", rest[index]);
		} else if (std.mem.eql(u8, arg, "--until") and index + 1 < rest.len) {
			index += 1;
			try fields.text("until", rest[index]);
		} else if (std.mem.eql(u8, arg, "--timeout") and index + 1 < rest.len) {
			index += 1;
			try fields.text("timeout", rest[index]);
		} else if (std.mem.eql(u8, arg, "--gl")) {
			try fields.raw("gl", "true");
		} else if (std.mem.eql(u8, arg, "--sandbox")) {
			try fields.text("backend", "sandbox");
		} else if (std.mem.eql(u8, arg, "--dev")) {
			try fields.raw("dev", "true");
		} else if (std.mem.eql(u8, arg, "--human")) {
			try fields.raw("human", "true");
		} else if (std.mem.eql(u8, arg, "--hold") and index + 1 < rest.len) {
			index += 1;
			try fields.raw("hold", rest[index]);
		} else if (name.len == 0) {
			name = arg;
		} else {
			try positional.append(allocator, arg);
		}
	}

	if (name.len > 0) try fields.text("name", name);

	const creates = std.mem.eql(u8, method, "run_scenario") or std.mem.eql(u8, method, "create") or std.mem.eql(u8, method, "fork");
	if (name.len > 0 and !creates) stampVm(io, allocator, name);

	if (std.mem.eql(u8, method, "create") or std.mem.eql(u8, method, "run_scenario")) try fields.text("cwd", std.process.currentPathAlloc(io, allocator) catch "");

	if (std.mem.eql(u8, method, "create")) {
		if (fields.map.get("harness") == null) try fields.text("harness", agentHarness());
		if (fields.map.get("session") == null) try fields.text("session", agentSession());
	}

	if (std.mem.eql(u8, method, "exec")) {
		try fields.text("cmd", try std.mem.join(allocator, " ", positional.items));
	} else if (std.mem.eql(u8, method, "type")) {
		try fields.text("text", try std.mem.join(allocator, " ", positional.items));
	} else if (std.mem.eql(u8, method, "key")) {
		try fields.texts("keys", positional.items);
	} else if (std.mem.eql(u8, method, "ui")) {
		if (positional.items.len >= 1) try fields.text("action", positional.items[0]);
	} else if (std.mem.eql(u8, method, "click") or std.mem.eql(u8, method, "move") or std.mem.eql(u8, method, "drag")) {
		if (positional.items.len >= 1) try fields.raw("x", positional.items[0]);
		if (positional.items.len >= 2) try fields.raw("y", positional.items[1]);
		if (positional.items.len >= 3) try fields.raw("toX", positional.items[2]);
		if (positional.items.len >= 4) try fields.raw("toY", positional.items[3]);
		if (positional.items.len >= 5) try fields.raw("steps", positional.items[4]);
	} else if (std.mem.eql(u8, method, "gui")) {
		if (positional.items.len >= 1) try fields.text("app", positional.items[0]);
	} else if (std.mem.eql(u8, method, "scroll")) {
		if (positional.items.len >= 1) try fields.raw("dy", positional.items[0]);
		if (positional.items.len >= 2) try fields.raw("x", positional.items[1]);
		if (positional.items.len >= 3) try fields.raw("y", positional.items[2]);
	} else if (std.mem.eql(u8, method, "run_scenario")) {
		if (positional.items.len >= 1) {
			try fields.text("scenario", positional.items[0]);
		} else if (name.len > 0) {
			try fields.text("scenario", name);
		}
	} else if (std.mem.eql(u8, method, "screenshot")) {
		if (positional.items.len >= 1) try fields.text("path", try hostPath(io, allocator, positional.items[0]));
	} else if (std.mem.eql(u8, method, "record")) {
		if (positional.items.len >= 1) try fields.text("action", positional.items[0]);
		if (positional.items.len >= 2) try fields.text("to", positional.items[1]);
	} else if (std.mem.eql(u8, method, "snapshot") or std.mem.eql(u8, method, "restore")) {
		if (positional.items.len >= 1) try fields.text("tag", positional.items[0]);
	} else if (std.mem.eql(u8, method, "fork")) {
		if (positional.items.len >= 1) try fields.text("from", positional.items[0]);
	} else if (std.mem.eql(u8, method, "push") or std.mem.eql(u8, method, "pull")) {
		if (positional.items.len >= 1) try fields.text("path", if (std.mem.eql(u8, method, "push")) try hostPath(io, allocator, positional.items[0]) else positional.items[0]);
		if (positional.items.len >= 2) try fields.text("to", positional.items[1]);
	}

	const result = roundTrip(io, allocator, try callMessage(allocator, "vms", method, json.Value{ .object = fields.map }), false) catch |err| {
		if (err == error.BudgetFull) {
			std.debug.print("The VM budget is full. Ask for less with --mem or --cores, or stop one of your own VMs:\n", .{});
			show(io, roundTrip(io, allocator, try callMessage(allocator, "vms", "list", .{}), true) catch "{}");
		}
		std.process.exit(1);
	};

	if (std.mem.eql(u8, method, "exec") and !json_out) return execOutput(io, result);
	show(io, result);

	if (std.mem.eql(u8, method, "run_scenario") and std.mem.indexOf(u8, result, "\"ok\":false") != null) std.process.exit(1);
}

fn hostPath(io: Io, allocator: Allocator, path: []const u8) ![]const u8 {
	return std.fs.path.resolve(allocator, &.{ try std.process.currentPathAlloc(io, allocator), path });
}

fn execOutput(io: Io, body: []const u8) void {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const parsed = json.parse(arena.allocator(), body) catch return printResult(io, body);
	const out = json.textAt(parsed.value, "out");
	const err = json.textAt(parsed.value, "err");
	const code = json.integer(json.field(parsed.value, "code"));

	var buffer: [8192]u8 = undefined;
	var writer = std.Io.File.stdout().writer(io, &buffer);
	writer.interface.writeAll(out) catch {};
	writer.interface.flush() catch {};
	if (err.len > 0) std.debug.print("{s}", .{err});
	if (code != 0) std.process.exit(@intCast(std.math.clamp(code, 1, 255)));
}

const Fields = struct {
	allocator: Allocator,
	map: std.json.ObjectMap = .empty,

	fn text(self: *Fields, key: []const u8, value: []const u8) !void {
		if (value.len > 0) try self.map.put(self.allocator, key, .{ .string = value });
	}

	fn raw(self: *Fields, key: []const u8, value: []const u8) !void {
		try self.map.put(self.allocator, key, argValue(self.allocator, value));
	}

	fn texts(self: *Fields, key: []const u8, values: []const []const u8) !void {
		var list: std.json.Array = .init(self.allocator);
		for (values) |value| try list.append(.{ .string = value });
		try self.map.put(self.allocator, key, .{ .array = list });
	}
};

fn roundTrip(io: Io, allocator: Allocator, message: []const u8, quiet: bool) ![]u8 {
	var read_buffer: [1024 * 1024]u8 = undefined;
	var connection = sock.daemon(io, &read_buffer) catch {
		if (quiet) return "";
		std.debug.print("yudaemond is not running\n", .{});
		return error.NotRunning;
	};
	defer connection.close();

	try connection.writeLine(message);

	var attempts: usize = 0;
	while (attempts < 8192) : (attempts += 1) {
		const line = try connection.readLine() orelse {
			std.debug.print("yudaemond sent no reply\n", .{});
			return error.NoReply;
		};

		const parsed = try json.parse(allocator, line);

		if (json.field(parsed.value, "ok") == null) continue;

		if (!json.flag(parsed.value, "ok")) {
			std.debug.print("yudae: {s}\n", .{json.textAt(parsed.value, "error")});
			return if (std.mem.eql(u8, json.textAt(parsed.value, "error"), "BudgetFull")) error.BudgetFull else error.CallFailed;
		}

		const result = json.field(parsed.value, "result") orelse json.Value{ .null = {} };

		switch (result) {
			.null => return allocator.dupe(u8, "{}"),
			else => {},
		}

		var out: std.Io.Writer.Allocating = .init(allocator);
		try out.writer.print("{f}", .{std.json.fmt(result, .{})});
		return out.written();
	}

	return error.NoReply;
}

fn show(io: Io, body: []const u8) void {
	showDepth(io, body, 8);
}

fn showDepth(io: Io, body: []const u8, depth: usize) void {
	if (json_out) return printResult(io, body);

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const parsed = json.parse(allocator, body) catch return printResult(io, body);
	var out: std.Io.Writer.Allocating = .init(allocator);
	human.write(allocator, &out.writer, parsed.value, depth) catch return printResult(io, body);
	const text = std.mem.trimEnd(u8, out.written(), "\n");
	if (text.len > 0) printResult(io, text);
}

fn printResult(io: Io, body: []const u8) void {
	var buffer: [8192]u8 = undefined;
	var writer = std.Io.File.stdout().writer(io, &buffer);
	writer.interface.writeAll(body) catch {};
	writer.interface.writeAll("\n") catch {};
	writer.interface.flush() catch {};
}

fn argValue(allocator: Allocator, arg: []const u8) json.Value {
	return if (json.parse(allocator, arg)) |parsed| parsed.value else |_| .{ .string = arg };
}


pub fn disk(io: Io, args: []const []const u8) !void {
	if (args.len < 3) {
		std.debug.print("usage: yudae disk scan|view|search|stat|mark|unmark|trash|remove|move|copy|rename|packages|uninstall|clean-packages|caches|clean [args...]\n", .{});
		std.process.exit(2);
	}

	const method = args[2];
	const rest = args[3..];

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const viewing = std.mem.eql(u8, method, "view");
	const result = if (viewing and rest.len == 0) "" else roundTrip(io, allocator, try diskMessage(allocator, method, rest), false) catch std.process.exit(1);

	if (viewing) {
		const body = try fetch(io);
		defer std.heap.smp_allocator.free(body);
		const parsed = json.parse(allocator, body) catch return error.StateUnreadable;
		const disk_state = json.field(parsed.value, "disk") orelse return error.NoDisk;
		show(io, try std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(disk_state, .{})}));
		return;
	}

	if (result.len > 0 and !std.mem.eql(u8, result, "{}")) show(io, result);
}

fn vmCall(allocator: Allocator, method: []const u8, name: []const u8) ![]u8 {
	return callMessage(allocator, "vms", method, .{ .name = name });
}

fn diskMessage(allocator: Allocator, method: []const u8, rest: []const []const u8) ![]u8 {
	var fields: Fields = .{ .allocator = allocator };
	const first = if (rest.len > 0) rest[0] else "";
	const second = if (rest.len > 1) rest[1] else "";
	var confirm = false;
	var words: std.ArrayList([]const u8) = .empty;
	for (rest) |arg| {
		if (std.mem.eql(u8, arg, "--yes")) confirm = true else try words.append(allocator, arg);
	}

	if (std.mem.eql(u8, method, "scan") or std.mem.eql(u8, method, "watch")) {
		try fields.map.put(allocator, "path", .{ .string = if (first.len > 0) first else "/" });
		if (second.len > 0) try fields.raw(if (std.mem.eql(u8, method, "watch")) "seconds" else "depth", second);
	} else if (std.mem.eql(u8, method, "view")) {
		try fields.map.put(allocator, "path", .{ .string = first });
		if (second.len > 0) try fields.raw("depth", second);
	} else if (std.mem.eql(u8, method, "search")) {
		try fields.map.put(allocator, "query", .{ .string = first });
	} else if (oneOf(method, &.{ "stat", "mark", "unmark", "trash", "remove" })) {
		try fields.map.put(allocator, "path", .{ .string = first });
	} else if (oneOf(method, &.{ "move", "copy", "rename" })) {
		try fields.map.put(allocator, "from", .{ .string = first });
		try fields.map.put(allocator, "to", .{ .string = second });
	} else if (std.mem.eql(u8, method, "uninstall")) {
		try fields.texts("names", words.items);
		try fields.map.put(allocator, "confirm", .{ .bool = confirm });
	} else if (std.mem.eql(u8, method, "clean-packages")) {
		try fields.map.put(allocator, "confirm", .{ .bool = confirm });
	} else if (std.mem.eql(u8, method, "clean")) {
		try fields.map.put(allocator, "id", .{ .string = if (words.items.len > 0) words.items[words.items.len - 1] else "all" });
		try fields.map.put(allocator, "confirm", .{ .bool = confirm });
	} else if (!oneOf(method, &.{ "packages", "caches", "app" })) {
		return error.UnknownMethod;
	}

	return callMessage(allocator, "disk", method, json.Value{ .object = fields.map });
}

fn oneOf(word: []const u8, list: []const []const u8) bool {
	for (list) |item| if (std.mem.eql(u8, word, item)) return true;
	return false;
}

pub fn spawnCheck(io: Io, args: []const []const u8) !void {
	var seconds: u64 = 5;
	var index: usize = 2;

	while (index < args.len) : (index += 1) {
		if (std.mem.eql(u8, args[index], "--seconds") and index + 1 < args.len) {
			index += 1;
			seconds = std.fmt.parseInt(u64, args[index], 10) catch 5;
		}
	}

	const before = try spawns(io);
	sleep.ms(seconds * 1000);
	const after = try spawns(io);

	if (before != after) {
		std.debug.print("idle spawns {d} -> {d} over {d}s\n", .{ before, after, seconds });
		std.process.exit(1);
	}

	var buffer: [256]u8 = undefined;
	const body = if (json_out)
		try std.fmt.bufPrint(&buffer, "{{\"before\":{d},\"after\":{d},\"seconds\":{d}}}", .{ before, after, seconds })
	else
		try std.fmt.bufPrint(&buffer, "idle spawns {d} -> {d} over {d}s", .{ before, after, seconds });
	printResult(io, body);
}

fn spawns(io: Io) !u64 {
	const body = try fetch(io);
	defer std.heap.smp_allocator.free(body);

	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();

	const parsed = json.parse(arena.allocator(), body) catch return error.StateUnreadable;
	const value = json.integer(json.deep(parsed.value, &.{ "daemon", "spawns" }));

	return @intCast(@max(value, 0));
}

pub fn settings(io: Io, args: []const []const u8) !void {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const message = settingsMessage(io, allocator, args) catch {
		std.debug.print("usage: yudae settings get <key> | set <key> <value> | yudae bar layout <file>\n", .{});
		std.process.exit(2);
	};

	const result = roundTrip(io, allocator, message, false) catch std.process.exit(1);
	if (result.len > 0 and !std.mem.eql(u8, result, "{}")) show(io, result);
}

pub fn remote(io: Io, args: []const []const u8) !void {
	var arena = std.heap.ArenaAllocator.init(std.heap.smp_allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	const message = remoteMessage(allocator, args) catch {
		std.debug.print("usage: yudae remote on | off | status | link | devices | log | rights <id> <stats|view|terminal|full|+right|-right>... | remove <id>\n", .{});
		std.process.exit(2);
	};

	const result = roundTrip(io, allocator, message, false) catch std.process.exit(1);
	if (json_out or !std.mem.eql(u8, args[2], "link")) {
		if (!std.mem.eql(u8, result, "{}")) show(io, result);
		return;
	}
	var out: std.Io.Writer.Allocating = .init(allocator);
	try writeLink(&out.writer, (try json.parse(allocator, result)).value);
	printResult(io, out.written());
}

fn remoteMessage(allocator: Allocator, args: []const []const u8) ![]u8 {
	if (args.len < 3) return error.Usage;
	const verb = std.meta.stringToEnum(enum { on, off, status, link, devices, log, rights, remove }, args[2]) orelse return error.Usage;
	const rest = args[3..];
	switch (verb) {
		.rights => if (rest.len < 2) return error.Usage,
		.remove => if (rest.len != 1) return error.Usage,
		else => if (rest.len != 0) return error.Usage,
	}
	return switch (verb) {
		.on, .off => callMessage(allocator, "remote", "set", .{ .on = verb == .on }),
		.rights => callMessage(allocator, "remote", "rights", .{ .id = rest[0], .rights = rest[1..] }),
		.remove => callMessage(allocator, "remote", "remove", .{ .id = rest[0] }),
		else => callMessage(allocator, "remote", args[2], .{}),
	};
}

fn writeLink(writer: *std.Io.Writer, value: json.Value) !void {
	try writer.print("{s}\n\nOpen it in the Dome app on the other computer. It works once, for {d} minutes.", .{ json.textAt(value, "link"), @divTrunc(json.integer(json.field(value, "seconds")), 60) });
}

test "remote verbs build their calls and the link is shown" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try std.testing.expectEqualStrings("{\"call\":{\"target\":\"remote\",\"method\":\"set\",\"args\":{\"on\":true}}}", try remoteMessage(a, &.{ "yudae", "remote", "on" }));
	try std.testing.expectEqualStrings("{\"call\":{\"target\":\"remote\",\"method\":\"rights\",\"args\":{\"id\":\"ab\",\"rights\":[\"view\",\"+input\"]}}}", try remoteMessage(a, &.{ "yudae", "remote", "rights", "ab", "view", "+input" }));
	for ([_][]const []const u8{ &.{ "yudae", "remote" }, &.{ "yudae", "remote", "maybe" }, &.{ "yudae", "remote", "remove" }, &.{ "yudae", "remote", "rights", "ab" }, &.{ "yudae", "remote", "on", "now" } }) |bad| try std.testing.expectError(error.Usage, remoteMessage(a, bad));

	var out: std.Io.Writer.Allocating = .init(a);
	try writeLink(&out.writer, (try json.parse(a, "{\"link\":\"dome://x/y\",\"seconds\":300}")).value);
	try std.testing.expect(std.mem.find(u8, out.written(), "dome://x/y") != null);
}

fn settingsMessage(io: Io, allocator: Allocator, args: []const []const u8) ![]u8 {
	if (args.len < 3) return error.Usage;
	const target = args[1];
	const method = args[2];

	if (std.mem.eql(u8, target, "settings") and std.mem.eql(u8, method, "get")) {
		if (args.len >= 4) return callMessage(allocator, "settings", "get", .{ .key = args[3] });
		return callMessage(allocator, "settings", "get", .{});
	}
	if (std.mem.eql(u8, target, "settings") and std.mem.eql(u8, method, "set") and args.len == 5) {
		return callMessage(allocator, "settings", "set", .{ .key = args[3], .value = argValue(allocator, args[4]) });
	}
	if (std.mem.eql(u8, target, "bar") and std.mem.eql(u8, method, "layout") and args.len == 4) {
		const parsed = try json.parse(allocator, try proc.readFile(io, allocator, args[3]));
		return callMessage(allocator, "bar", "layout", .{ .layout = parsed.value });
	}
	return error.Usage;
}

test "settings and bar verbs build their calls" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const io = std.testing.io;

	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"settings\",\"method\":\"set\",\"args\":{\"key\":\"barStatSpacing\",\"value\":16}}}",
		try settingsMessage(io, a, &.{ "yudae", "settings", "set", "barStatSpacing", "16" }),
	);
	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"settings\",\"method\":\"set\",\"args\":{\"key\":\"popupPos\",\"value\":\"top-left\"}}}",
		try settingsMessage(io, a, &.{ "yudae", "settings", "set", "popupPos", "top-left" }),
	);
	try std.testing.expectError(error.Usage, settingsMessage(io, a, &.{ "yudae", "settings", "set", "barStatSpacing" }));
	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"settings\",\"method\":\"get\",\"args\":{\"key\":\"barStatSpacing\"}}}",
		try settingsMessage(io, a, &.{ "yudae", "settings", "get", "barStatSpacing" }),
	);
	try std.testing.expectError(error.Usage, settingsMessage(io, a, &.{ "yudae", "bar", "nope" }));
}

test "vm calls escape the name" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"vms\",\"method\":\"view\",\"args\":{\"name\":\"a\\\"b\"}}}",
		try vmCall(a, "view", "a\"b"),
	);
}

test "disk verbs build their calls" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"disk\",\"method\":\"clean\",\"args\":{\"id\":\"npm\",\"confirm\":true}}}",
		try diskMessage(a, "clean", &.{ "npm", "--yes" }),
	);
	try std.testing.expectEqualStrings(
		"{\"call\":{\"target\":\"disk\",\"method\":\"move\",\"args\":{\"from\":\"a\\\"\",\"to\":\"b\"}}}",
		try diskMessage(a, "move", &.{ "a\"", "b" }),
	);
	try std.testing.expectError(error.UnknownMethod, diskMessage(a, "nope", &.{}));
}

test "registered bench is found by name" {
	const stub = struct {
		fn run(_: Io, _: []const []const u8) anyerror!void {}
	};
	const saved = benches;
	defer benches = saved;
	benches = &.{.{ .name = "stub", .run = stub.run }};
	try std.testing.expect(findBench("stub") != null);
	try std.testing.expect(findBench("other") == null);
}

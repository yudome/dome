const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const hookmod = @import("../../lib/sys/hook.zig");
const json = @import("../../lib/text/json.zig");
const clipboard = @import("../../lib/sys/clipboard.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const service = @import("../../services/input.zig");
const stepsmod = @import("../../lib/input/steps.zig");
const windowsmod = @import("../desktop/windows.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Step = stepsmod.Step;

const drift = 3;
const text_piece = 40;
const x11_reads_map_ms = 150;
const terminals = [_][]const u8{ "ghostty", "kitty", "foot", "alacritty", "wezterm", "konsole", "terminal", "dome.harness" };

pub const Input = struct {
	allocator: Allocator,
	io: Io,
	windows: *windowsmod.Windows,
	locked: *const std.atomic.Value(bool),
	stops: std.atomic.Value(u32) = .init(0),
	mutex: Io.Mutex = .init,
	busy: std.atomic.Value(bool) = .init(false),
	hub: *hubmod.Hub,
	pointer_mutex: Io.Mutex = .init,
	pointer: ?Pointer = null,
	held: ?hookmod.Hook = null,
	reached: std.atomic.Value(bool) = .init(false),

	pub const Shape = enum { left_ptr, hand2, grabbing, xterm };
	pub const Pointer = struct { x: f64, y: f64, shape: Shape };

	pub const calls = [_]catalog.Call(Input){
		.{ .spec = .{ .name = "send", .summary = "Run pointer and keyboard steps on the host, inside one window when named", .args = &.{ catalog.opt(catalog.s("window")), catalog.a("steps") }, .safety = .safe }, .run = callSend },
		.{ .spec = .{ .name = "paste", .summary = "Paste text into a window and give the clipboard back", .args = &.{ catalog.s("window"), catalog.s("text") }, .safety = .safe }, .run = callPaste },
		.{ .spec = .{ .name = "stop", .summary = "End the running steps and let go of every key and button", .args = &.{}, .safety = .safe, .hidden = true }, .run = callStop },
	};

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub, windows: *windowsmod.Windows, locked: *const std.atomic.Value(bool)) !*Input {
		const self = try allocator.create(Input);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .windows = windows, .locked = locked };
		return self;
	}

	pub fn provider(self: *Input) hubmod.Provider {
		return hubmod.Provider.of(Input, "input", self);
	}

	pub fn render(self: *Input, writer: *Io.Writer) !void {
		self.pointer_mutex.lockUncancelable(self.io);
		defer self.pointer_mutex.unlock(self.io);
		try writer.print("{{\"pointer\":{f}}}", .{std.json.fmt(self.pointer, .{})});
	}

	pub fn leave(self: *Input) void {
		if (!self.reached.swap(false, .monotonic)) return;
		self.show(null);
		self.allocator.free(hypr.request(self.io, self.allocator, "lupa end") catch return);
	}

	fn show(self: *Input, pointer: ?Pointer) void {
		self.pointer_mutex.lockUncancelable(self.io);
		const same = std.meta.eql(self.pointer, pointer);
		const turned = (self.pointer == null) != (pointer == null);
		self.pointer = pointer;
		self.pointer_mutex.unlock(self.io);
		if (!same) self.hub.publishOne("input");
		if (turned) if (self.held) |hook| hook.run(hook.ctx);
	}

	pub fn holding(self: *Input) bool {
		self.pointer_mutex.lockUncancelable(self.io);
		defer self.pointer_mutex.unlock(self.io);
		return self.pointer != null or self.busy.load(.monotonic);
	}

	pub fn halt(ctx: *anyopaque) void {
		const self: *Input = @ptrCast(@alignCast(ctx));
		_ = self.stops.fetchAdd(1, .monotonic);
	}

	pub fn write(self: *Input, a: Allocator, window: []const u8, text: []const u8) !void {
		if (window.len == 0) return error.NoWindow;
		var steps: std.ArrayList(Step) = .empty;
		try stepsmod.text(a, &steps, text);
		try self.perform(a, window, steps.items, false);
	}

	fn callSend(self: *Input, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		try self.perform(a, json.textAt(args, "window"), try a.dupe(Step, try stepsmod.parse(a, json.listAt(args, "steps"))), true);
		return allocator.dupe(u8, "{\"done\":true}");
	}

	fn callStop(self: *Input, _: json.Value, allocator: Allocator) anyerror![]u8 {
		halt(self);
		return allocator.dupe(u8, "{}");
	}

	fn callPaste(self: *Input, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const window = json.textAt(args, "window");
		const text = json.textAt(args, "text");
		var typed: std.ArrayList(Step) = .empty;
		try stepsmod.text(a, &typed, text);
		const terminal = isTerminal(try classOf(try hypr.clients(self.io, a), window));
		const kept = clipboard.keep(self.io, a) catch return error.ClipboardNotKept;
		if (hypr.locked(self.io, a)) return error.Locked;
		const lent = typed.items[0].text;
		clipboard.lend(self.io, lent);
		var steps: std.ArrayList(Step) = .empty;
		try stepsmod.chord(a, &steps, if (terminal) &.{ "ctrl", "shift", "v" } else &.{ "ctrl", "v" }, 0);
		try steps.append(a, .{ .wait = 400 });
		const result = self.perform(a, window, steps.items, true);
		const restored = clipboard.giveBack(self.io, a, lent, kept) catch false;
		try result;
		return std.fmt.allocPrint(allocator, "{{\"done\":true,\"clipboardRestored\":{}}}", .{restored});
	}

	fn perform(self: *Input, a: Allocator, window: []const u8, steps: []Step, apart: bool) !void {
		if (hypr.locked(self.io, a)) return error.Locked;
		const stops = self.stops.load(.monotonic);
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (window.len > 0) {
			const list = try hypr.clients(self.io, a);
			const box = try geometry(list, window);
			try place(steps, box);
			if (apart and self.reaches(a, window, steps)) return self.reach(a, window, steps, box, onScreen(self.io, a, list, window), stops);
		}
		self.busy.store(true, .monotonic);
		defer self.busy.store(false, .monotonic);
		if (window.len > 0) try self.focus(a, window);
		var run: Run = .{ .input = self, .steps = steps, .window = window, .stops = stops, .arena = .init(self.allocator) };
		defer run.arena.deinit();
		try service.run(a, steps, try service.area(self.io, a), .{ .ctx = &run, .check = Run.check });
	}

	fn reaches(self: *Input, a: Allocator, window: []const u8, steps: []const Step) bool {
		var pointer = false;
		for (steps) |step| switch (step) {
			.by => return false,
			.move, .down, .up, .scroll => pointer = true,
			else => {},
		};
		self.tell(a, "can {s} {s}", .{ window, if (pointer) "pointer" else "keyboard" }) catch return false;
		return true;
	}

	fn tell(self: *Input, a: Allocator, comptime what: []const u8, args: anytype) !void {
		const reply = try hypr.request(self.io, a, try std.fmt.allocPrint(a, "lupa " ++ what, args));
		if (std.mem.eql(u8, reply, "ok")) return;
		if (std.mem.eql(u8, reply, "slow")) return sleep.ms(x11_reads_map_ms);
		if (std.mem.eql(u8, reply, "no window")) return error.TargetGone;
		if (std.mem.eql(u8, reply, "off screen")) return error.PartOffScreen;
		if (std.mem.eql(u8, reply, "unknown key")) return error.UnknownKey;
		return error.InputFailed;
	}

	fn reach(self: *Input, a: Allocator, window: []const u8, steps: []const Step, box: [4]f64, visible: bool, stops: u32) !void {
		errdefer self.tell(a, "end", .{}) catch {};
		self.reached.store(true, .monotonic);
		var at = self.resting(box);
		var held = false;
		for (steps) |step| {
			try self.allowed(stops);
			switch (step) {
				.move => |to| {
					try self.tell(a, "move {s} {d} {d}", .{ window, to[0] - box[0], to[1] - box[1] });
					at = to;
				},
				.by => unreachable,
				.down, .up => |button| {
					held = step == .down;
					try self.tell(a, "{t} {s} {d}", .{ step, window, @intFromEnum(button) });
				},
				.scroll => |amount| try self.tell(a, "scroll {s} {d} {d}", .{ window, amount[0], amount[1] }),
				.press, .release => |name| try self.tell(a, "{t} {s} {s}", .{ step, window, name }),
				.text => |body| {
					var pieces = std.mem.window(u8, try codepoints(a, body), 8 * text_piece, 8 * text_piece);
					while (pieces.next()) |piece| {
						try self.allowed(stops);
						try self.tell(a, "text {s} {s}", .{ window, piece });
					}
				},
				.wait => |ms| {
					var left = ms;
					while (left > 0) : (left -= @min(left, 20)) {
						try self.allowed(stops);
						sleep.ms(@min(left, 20));
					}
				},
			}
			const shape: Shape = switch (step) {
				.down => .hand2,
				.move => if (held) .grabbing else .left_ptr,
				.press, .text => .xterm,
				else => continue,
			};
			self.show(if (visible) .{ .x = at[0], .y = at[1], .shape = shape } else null);
		}
		try self.tell(a, "rest", .{});
	}

	fn resting(self: *Input, box: [4]f64) [2]f64 {
		self.pointer_mutex.lockUncancelable(self.io);
		defer self.pointer_mutex.unlock(self.io);
		if (self.pointer) |was| if (was.x >= box[0] and was.y >= box[1] and was.x < box[0] + box[2] and was.y < box[1] + box[3]) return .{ was.x, was.y };
		return .{ box[0] + box[2] / 2, box[1] + box[3] / 2 };
	}

	fn allowed(self: *Input, stops: u32) !void {
		if (self.stops.load(.monotonic) != stops) return error.Cancelled;
		if (self.locked.load(.monotonic)) return error.Locked;
	}

	fn focus(self: *Input, arena: Allocator, window: []const u8) !void {
		if (try active(self.io, arena, window)) return;
		self.windows.focus(window);
		for (0..20) |_| {
			sleep.ms(25);
			if (try active(self.io, arena, window)) return;
		}
		return error.NotFocused;
	}
};

const Run = struct {
	input: *Input,
	steps: []const Step,
	window: []const u8,
	stops: u32,
	arena: std.heap.ArenaAllocator,
	expected: ?[2]f64 = null,
	seen: usize = 0,

	fn check(ctx: *anyopaque, step: usize) anyerror!void {
		const self: *Run = @ptrCast(@alignCast(ctx));
		if (self.input.stops.load(.monotonic) != self.stops) return error.Cancelled;
		if (self.input.locked.load(.monotonic)) return error.Locked;
		_ = self.arena.reset(.retain_capacity);
		const a = self.arena.allocator();
		const at = try cursor(self.input.io, a);
		while (self.seen < step) : (self.seen += 1) switch (self.steps[self.seen]) {
			.move => |to| self.expected = to,
			.by => self.expected = null,
			else => {},
		};
		if (self.expected) |to| {
			if (@abs(at[0] - to[0]) > drift or @abs(at[1] - to[1]) > drift) return error.UserActive;
		} else self.expected = at;
		switch (self.steps[step]) {
			.down, .scroll => if (self.window.len > 0 and covered(try hypr.clients(self.input.io, a), self.window, at)) return error.Covered,
			.press, .text => if (self.window.len > 0 and !try active(self.input.io, a, self.window)) return error.FocusLost,
			else => {},
		}
	}
};

fn classOf(list: []const json.Value, window: []const u8) ![]const u8 {
	for (list) |client| if (std.mem.eql(u8, json.textAt(client, "address"), window)) return json.textAt(client, "class");
	return error.TargetGone;
}

fn isTerminal(class: []const u8) bool {
	for (terminals) |name| if (std.ascii.findIgnoreCase(class, name) != null) return true;
	return false;
}

fn geometry(list: []const json.Value, window: []const u8) ![4]f64 {
	for (list) |client| {
		if (!std.mem.eql(u8, json.textAt(client, "address"), window)) continue;
		if (json.flag(client, "hidden")) return error.WindowHidden;
		const at = json.listAt(client, "at");
		const size = json.listAt(client, "size");
		if (at.len != 2 or size.len != 2) return error.TargetGone;
		return .{ json.number(at[0]), json.number(at[1]), json.number(size[0]), json.number(size[1]) };
	}
	return error.TargetGone;
}

fn codepoints(arena: Allocator, body: []const u8) ![]const u8 {
	var out: std.ArrayList(u8) = .empty;
	var it = (try std.unicode.Utf8View.init(body)).iterator();
	while (it.nextCodepoint()) |point| try out.print(arena, "{x:0>8}", .{point});
	return out.items;
}

fn onScreen(io: Io, arena: Allocator, list: []const json.Value, window: []const u8) bool {
	const parsed = json.parse(arena, hypr.request(io, arena, "j/monitors") catch return false) catch return false;
	if (parsed.value != .array) return false;
	return shownOn(parsed.value.array.items, list, window);
}

fn shownOn(monitors: []const json.Value, list: []const json.Value, window: []const u8) bool {
	const own = for (list) |client| {
		if (std.mem.eql(u8, json.textAt(client, "address"), window)) break client;
	} else return false;
	if (json.flag(own, "pinned")) return true;
	const home = json.integer(json.field(json.field(own, "workspace") orelse return false, "id"));
	for (monitors) |monitor| for ([_][]const u8{ "activeWorkspace", "specialWorkspace" }) |key| {
		if (json.field(monitor, key)) |space| if (home != 0 and json.integer(json.field(space, "id")) == home) return true;
	};
	return false;
}

fn covered(list: []const json.Value, window: []const u8, at: [2]f64) bool {
	const mine = for (list, 0..) |client, index| {
		if (std.mem.eql(u8, json.textAt(client, "address"), window)) break index;
	} else return true;
	const own = list[mine];
	const workspace = if (json.field(own, "workspace")) |value| json.integer(json.field(value, "id")) else 0;
	for (list, 0..) |client, index| {
		if (index == mine or json.flag(client, "hidden")) continue;
		const other = if (json.field(client, "workspace")) |value| json.integer(json.field(value, "id")) else 0;
		if (other != workspace and !json.flag(client, "pinned") and other >= 0) continue;
		const over = json.integer(json.field(client, "fullscreen")) > 0 or (json.flag(client, "floating") and (!json.flag(own, "floating") or index > mine));
		const box = geometry(list, json.textAt(client, "address")) catch continue;
		if (over and at[0] >= box[0] and at[1] >= box[1] and at[0] < box[0] + box[2] and at[1] < box[1] + box[3]) return true;
	}
	return false;
}

fn place(steps: []Step, box: [4]f64) !void {
	for (steps) |*step| if (step.* == .move) {
		const at = step.move;
		if (at[0] < 0 or at[1] < 0 or at[0] >= box[2] or at[1] >= box[3]) return error.OutsideWindow;
		step.* = .{ .move = .{ at[0] + box[0], at[1] + box[1] } };
	};
}

fn active(io: Io, arena: Allocator, window: []const u8) !bool {
	return std.mem.eql(u8, try focused(io, arena), window);
}

pub fn focused(io: Io, arena: Allocator) ![]const u8 {
	const parsed = json.parse(arena, try hypr.request(io, arena, "j/activewindow")) catch return "";
	return json.textAt(parsed.value, "address");
}

fn cursor(io: Io, arena: Allocator) ![2]f64 {
	const parsed = try json.parse(arena, try hypr.request(io, arena, "j/cursorpos"));
	return .{ json.numberAt(parsed.value, "x"), json.numberAt(parsed.value, "y") };
}

test "a click is refused where another window lies on top" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const body =
		\\[{"address":"0x1","at":[0,0],"size":[100,100],"workspace":{"id":1}},
		\\{"address":"0x2","at":[50,50],"size":[20,20],"floating":true,"workspace":{"id":1}},
		\\{"address":"0x3","at":[0,0],"size":[20,20],"floating":true,"workspace":{"id":2}},
		\\{"address":"0x4","at":[60,60],"size":[20,20],"floating":true,"workspace":{"id":1}}]
	;
	const list = (try json.parse(arena.allocator(), body)).value.array.items;
	try std.testing.expect(covered(list, "0x1", .{ 55, 55 }) and !covered(list, "0x1", .{ 10, 10 }));
	try std.testing.expect(covered(list, "0x2", .{ 65, 65 }) and !covered(list, "0x4", .{ 65, 65 }));
}

test "points stay inside their window and a missing one is refused" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const list = (try json.parse(arena.allocator(), "[{\"address\":\"0x1\",\"at\":[-100,40],\"size\":[200,100]}]")).value.array.items;
	const box = try geometry(list, "0x1");
	var steps = [_]Step{ .{ .move = .{ 10, 20 } }, .{ .by = .{ 5, 5 } } };
	try place(&steps, box);
	try std.testing.expectEqual([2]f64{ -90, 60 }, steps[0].move);
	try std.testing.expectEqual([2]f64{ 5, 5 }, steps[1].by);
	var outside = [_]Step{.{ .move = .{ 200, 0 } }};
	try std.testing.expectError(error.OutsideWindow, place(&outside, box));
	try std.testing.expectError(error.TargetGone, geometry(list, "0x2"));
}

test "Lupa's pointer shows only over a window that is on screen, and text goes out as code points" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const list = (try json.parse(a, "[{\"address\":\"0x1\",\"workspace\":{\"id\":1}},{\"address\":\"0x2\",\"workspace\":{\"id\":2}},{\"address\":\"0x3\",\"pinned\":true,\"workspace\":{\"id\":2}}]")).value.array.items;
	const monitors = (try json.parse(a, "[{\"activeWorkspace\":{\"id\":1},\"specialWorkspace\":{\"id\":0}}]")).value.array.items;
	try std.testing.expect(shownOn(monitors, list, "0x1") and shownOn(monitors, list, "0x3"));
	try std.testing.expect(!shownOn(monitors, list, "0x2") and !shownOn(monitors, list, "0x9"));
	try std.testing.expectEqualStrings("00000061000000f10000000a", try codepoints(a, "a\u{f1}\n"));
}

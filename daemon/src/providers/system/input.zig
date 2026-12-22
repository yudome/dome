const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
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
const terminals = [_][]const u8{ "ghostty", "kitty", "foot", "alacritty", "wezterm", "konsole", "terminal", "dome.harness" };

pub const Input = struct {
	allocator: Allocator,
	io: Io,
	windows: *windowsmod.Windows,
	locked: *const std.atomic.Value(bool),
	stops: std.atomic.Value(u32) = .init(0),
	mutex: Io.Mutex = .init,
	busy: std.atomic.Value(bool) = .init(false),

	pub const calls = [_]catalog.Call(Input){
		.{ .spec = .{ .name = "send", .summary = "Run pointer and keyboard steps on the host, inside one window when named", .args = &.{ catalog.opt(catalog.s("window")), catalog.a("steps") }, .safety = .safe }, .run = callSend },
		.{ .spec = .{ .name = "paste", .summary = "Paste text into a window and give the clipboard back", .args = &.{ catalog.s("window"), catalog.s("text") }, .safety = .safe }, .run = callPaste },
	};

	pub fn create(allocator: Allocator, io: Io, windows: *windowsmod.Windows, locked: *const std.atomic.Value(bool)) !*Input {
		const self = try allocator.create(Input);
		self.* = .{ .allocator = allocator, .io = io, .windows = windows, .locked = locked };
		return self;
	}

	pub fn provider(self: *Input) hubmod.Provider {
		return hubmod.Provider.of(Input, "input", self);
	}

	pub fn render(_: *Input, writer: *Io.Writer) !void {
		try writer.writeAll("{}");
	}

	pub fn halt(ctx: *anyopaque) void {
		const self: *Input = @ptrCast(@alignCast(ctx));
		_ = self.stops.fetchAdd(1, .monotonic);
	}

	pub fn write(self: *Input, a: Allocator, window: []const u8, text: []const u8) !void {
		if (window.len == 0) return error.NoWindow;
		var steps: std.ArrayList(Step) = .empty;
		try stepsmod.text(a, &steps, text);
		try self.perform(a, window, steps.items);
	}

	fn callSend(self: *Input, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		try self.perform(a, json.textAt(args, "window"), try a.dupe(Step, try stepsmod.parse(a, json.listAt(args, "steps"))));
		return allocator.dupe(u8, "{\"done\":true}");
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
		const result = self.perform(a, window, steps.items);
		const restored = clipboard.giveBack(self.io, a, lent, kept) catch false;
		try result;
		return std.fmt.allocPrint(allocator, "{{\"done\":true,\"clipboardRestored\":{}}}", .{restored});
	}

	fn perform(self: *Input, a: Allocator, window: []const u8, steps: []Step) !void {
		if (hypr.locked(self.io, a)) return error.Locked;
		const stops = self.stops.load(.monotonic);
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.busy.store(true, .monotonic);
		defer self.busy.store(false, .monotonic);
		if (window.len > 0) {
			try place(steps, try geometry(try hypr.clients(self.io, a), window));
			try self.focus(a, window);
		}
		var run: Run = .{ .input = self, .steps = steps, .window = window, .stops = stops, .arena = .init(self.allocator) };
		defer run.arena.deinit();
		try service.run(a, steps, try service.area(self.io, a), .{ .ctx = &run, .check = Run.check });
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

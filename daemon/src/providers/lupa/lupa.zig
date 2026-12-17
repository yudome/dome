const std = @import("std");
const linux = std.os.linux;
const hubmod = @import("../../core/hub.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const sock = @import("../../lib/sys/sock.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const level_count = 5;
const max_agents = 32;
const max_strokes = 256;
const max_points = 512;
const max_commands = 128;
const max_phrases = 16;
const max_id = 64;
const max_name = 128;
const max_status = 64;
const max_window = 128;
const max_action = 128;
const max_label = 128;
const max_phrase = 128;
const max_arg = 16;
const max_transcript = 4096;
const max_partial = 1024;
const max_send = 4096;
const max_coord = 1_000_000.0;
const palette_count = 6;

const Cursor = struct {
	x: f64 = 0,
	y: f64 = 0,
	visible: bool = false,
};

const Agent = struct {
	id: []u8,
	name: []u8,
	color: i64,
	status: []u8,
	window: []u8,
	cursor: Cursor = .{},
	cursor_set: bool = true,
};

const Stroke = struct {
	id: []u8,
	agent: []u8,
	points: [][2]f64,
	fading: bool,
};

const CommandArg = enum {
	target,
	number,
	text,
	none,
};

const Command = struct {
	id: []u8,
	label: []u8,
	phrases: [][]u8,
	arg: CommandArg = .none,
	risky: bool = false,
};

const Target = struct {
	window: []u8 = &.{},
	agent: []u8 = &.{},
};

const Confirm = struct {
	id: []u8,
	agent: []u8,
	action: []u8,
	deadline_ms: i64,
};

const Box = struct {
	x: i32 = 0,
	y: i32 = 0,
	placed: bool = false,
};

const AgentOut = struct {
	id: []const u8,
	name: []const u8,
	color: i64,
	status: []const u8,
	window: []const u8,
	cursor: Cursor,
};

const StrokeOut = struct {
	id: []const u8,
	agent: []const u8,
	points: [][2]f64,
	fading: bool,
};

const CommandOut = struct {
	id: []const u8,
	label: []const u8,
	phrases: [][]u8,
	arg: []const u8,
	risky: bool,
};

const ConfirmOut = struct {
	id: []const u8,
	agent: []const u8,
	action: []const u8,
	deadlineMs: i64,
};

const Out = struct {
	running: bool,
	listening: bool,
	speaking: bool,
	levels: [level_count]f64,
	ttsLevels: [level_count]f64,
	transcript: []const u8,
	partial: []const u8,
	agents: []AgentOut,
	target: Target,
	strokes: []StrokeOut,
	confirm: ?ConfirmOut,
	autonomous: bool,
	box: Box,
	commands: []CommandOut,
};

const CursorUpdate = struct {
	id: []const u8,
	x: f64,
	y: f64,
	visible: ?bool,
};

const CommandMethod = enum {
	send,
	listen,
	confirm,
	autonomy,
	stop,
	kill,
	invoke,
	place,
};

const Update = struct {
	running: ?bool = null,
	listening: ?bool = null,
	speaking: ?bool = null,
	levels: ?[level_count]f64 = null,
	tts_levels: ?[level_count]f64 = null,
	transcript: ?[]u8 = null,
	partial: ?[]u8 = null,
	agents: ?[]Agent = null,
	target_window: ?[]u8 = null,
	target_agent: ?[]u8 = null,
	strokes: ?[]Stroke = null,
	confirm_set: bool = false,
	confirm: ?Confirm = null,
	autonomous: ?bool = null,
	commands: ?[]Command = null,

	fn deinit(self: *Update, allocator: Allocator) void {
		if (self.transcript) |text| freeText(allocator, text);
		if (self.partial) |text| freeText(allocator, text);
		if (self.agents) |agents| freeAgents(allocator, agents);
		if (self.target_window) |text| freeText(allocator, text);
		if (self.target_agent) |text| freeText(allocator, text);
		if (self.strokes) |strokes| freeStrokes(allocator, strokes);
		if (self.confirm) |confirm| freeConfirm(allocator, confirm);
		if (self.commands) |commands| freeCommands(allocator, commands);
	}
};

pub const Lupa = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	cmd_path: []const u8 = &.{},
	state_path: []const u8 = &.{},
	running: bool = false,
	listening: bool = false,
	speaking: bool = false,
	levels: [level_count]f64 = @splat(0),
	tts_levels: [level_count]f64 = @splat(0),
	transcript: []u8 = &.{},
	partial: []u8 = &.{},
	agents: []Agent = &.{},
	target: Target = .{},
	strokes: []Stroke = &.{},
	confirm: ?Confirm = null,
	autonomous: bool = false,
	box: Box = .{},
	commands: []Command = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Lupa {
		const self = try allocator.create(Lupa);
		errdefer allocator.destroy(self);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};
		self.cmd_path = try std.fmt.allocPrint(allocator, "{s}/lupa-cmd.sock", .{proc.runtimeDir(io, allocator)});
		self.state_path = paths.stateFile(io, allocator, "lupa/position.txt");
		self.loadBox();
		return self;
	}

	pub fn provider(self: *Lupa) hubmod.Provider {
		return hubmod.Provider.of(Lupa, "lupa", self);
	}

	pub fn call(self: *Lupa, method: []const u8, args: json.Value, allocator: Allocator) ![]u8 {
		if (std.mem.eql(u8, method, "state")) {
			try self.applyState(args);
		} else if (std.mem.eql(u8, method, "cursor")) {
			try self.applyCursor(args);
		} else {
			const parsed = std.meta.stringToEnum(CommandMethod, method) orelse return error.UnknownMethod;
			var command: std.json.ObjectMap = .empty;
			defer command.deinit(allocator);
			try command.put(allocator, @tagName(parsed), args);
			try self.applyCommand(.{ .object = command });
		}
		return allocator.dupe(u8, "{}");
	}

	pub fn onCommand(self: *Lupa, value: json.Value) void {
		self.applyCommand(value) catch {};
	}

	fn applyCommand(self: *Lupa, value: json.Value) !void {
		if (value != .object) return error.Invalid;
		var out: Writer.Allocating = .init(self.allocator);
		defer out.deinit();
		var place: ?Box = null;
		const count = try writeCommand(value, &out.writer, &place);
		if (count == 0) return;
		try out.writer.writeByte('\n');
		if (place) |box| self.setBox(box.x, box.y);
		if (!self.forward(out.written())) {
			self.mutex.lockUncancelable(self.io);
			self.running = false;
			self.mutex.unlock(self.io);
			self.hub.publish();
		}
	}

	pub fn render(self: *Lupa, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const agents = try arena.alloc(AgentOut, self.agents.len);
		for (self.agents, 0..) |agent, index| agents[index] = .{
			.id = agent.id,
			.name = agent.name,
			.color = agent.color,
			.status = agent.status,
			.window = agent.window,
			.cursor = agent.cursor,
		};

		const strokes = try arena.alloc(StrokeOut, self.strokes.len);
		for (self.strokes, 0..) |stroke, index| strokes[index] = .{
			.id = stroke.id,
			.agent = stroke.agent,
			.points = stroke.points,
			.fading = stroke.fading,
		};

		const commands = try arena.alloc(CommandOut, self.commands.len);
		for (self.commands, 0..) |command, index| commands[index] = .{
			.id = command.id,
			.label = command.label,
			.phrases = command.phrases,
			.arg = @tagName(command.arg),
			.risky = command.risky,
		};

		const out = Out{
			.running = self.running,
			.listening = self.listening,
			.speaking = self.speaking,
			.levels = self.levels,
			.ttsLevels = self.tts_levels,
			.transcript = self.transcript,
			.partial = self.partial,
			.agents = agents,
			.target = self.target,
			.strokes = strokes,
			.confirm = if (self.confirm) |confirm| ConfirmOut{
				.id = confirm.id,
				.agent = confirm.agent,
				.action = confirm.action,
				.deadlineMs = confirm.deadline_ms,
			} else null,
			.autonomous = self.autonomous,
			.box = self.box,
			.commands = commands,
		};
		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}

	fn loadBox(self: *Lupa) void {
		if (self.state_path.len == 0) return;
		const body = proc.readFileOr(self.io, self.allocator, self.state_path);
		defer if (body.len > 0) self.allocator.free(body);
		if (parseBox(body)) |box| self.box = box;
	}

	fn setBox(self: *Lupa, x: i32, y: i32) void {
		self.mutex.lockUncancelable(self.io);
		const same = self.box.placed and self.box.x == x and self.box.y == y;
		self.box = .{ .x = x, .y = y, .placed = true };
		self.mutex.unlock(self.io);
		if (same) return;

		var buffer: [32]u8 = undefined;
		const body = std.fmt.bufPrint(&buffer, "{d} {d}\n", .{ x, y }) catch return;
		proc.writeFileAtomic(self.io, self.allocator, self.state_path, body) catch {};
		self.hub.publish();
	}

	fn applyState(self: *Lupa, value: json.Value) !void {
		var update = try parseUpdate(self.allocator, value);
		defer update.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);
		if (update.running) |flag| self.running = flag;
		if (update.listening) |flag| self.listening = flag;
		if (update.speaking) |flag| self.speaking = flag;
		if (update.autonomous) |flag| self.autonomous = flag;
		if (update.levels) |levels| self.levels = levels;
		if (update.tts_levels) |levels| self.tts_levels = levels;

		if (update.transcript) |text| {
			freeText(self.allocator, self.transcript);
			self.transcript = text;
			update.transcript = null;
		}
		if (update.partial) |text| {
			freeText(self.allocator, self.partial);
			self.partial = text;
			update.partial = null;
		}
		if (update.agents) |agents| {
			for (agents) |*agent| {
				if (agent.cursor_set) continue;
				for (self.agents) |old| {
					if (!std.mem.eql(u8, old.id, agent.id)) continue;
					agent.cursor = old.cursor;
					break;
				}
			}
			freeAgents(self.allocator, self.agents);
			self.agents = agents;
			update.agents = null;
		}
		if (update.target_window) |text| {
			freeText(self.allocator, self.target.window);
			self.target.window = text;
			update.target_window = null;
		}
		if (update.target_agent) |text| {
			freeText(self.allocator, self.target.agent);
			self.target.agent = text;
			update.target_agent = null;
		}
		if (update.strokes) |strokes| {
			freeStrokes(self.allocator, self.strokes);
			self.strokes = strokes;
			update.strokes = null;
		}
		if (update.confirm_set) {
			if (self.confirm) |confirm| freeConfirm(self.allocator, confirm);
			self.confirm = update.confirm;
			update.confirm = null;
		}
		if (update.commands) |commands| {
			freeCommands(self.allocator, self.commands);
			self.commands = commands;
			update.commands = null;
		}
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn applyCursor(self: *Lupa, value: json.Value) !void {
		if (value != .object) return error.Invalid;
		var updates: [max_agents]CursorUpdate = undefined;
		var count: usize = 0;

		if (json.field(value, "cursors")) |list_value| {
			if (list_value != .array) return error.Invalid;
			const items = list_value.array.items;
			if (items.len > max_agents) return error.Invalid;
			for (items) |item| {
				updates[count] = try parseCursorItem(item);
				count += 1;
			}
		} else {
			updates[0] = try parseCursorItem(value);
			count = 1;
		}

		self.mutex.lockUncancelable(self.io);
		var changed = false;
		for (updates[0..count]) |update| {
			for (self.agents) |*agent| {
				if (!std.mem.eql(u8, agent.id, update.id)) continue;
				const visible_changed = if (update.visible) |visible| agent.cursor.visible != visible else false;
				if (agent.cursor.x != update.x or agent.cursor.y != update.y or visible_changed) {
					agent.cursor.x = update.x;
					agent.cursor.y = update.y;
					if (update.visible) |visible| agent.cursor.visible = visible;
					changed = true;
				}
				break;
			}
		}
		self.mutex.unlock(self.io);
		if (changed) self.hub.publish();
	}

	fn forward(self: *Lupa, line: []const u8) bool {
		const path = self.cmd_path;
		if (path.len == 0 or path.len >= 108) return false;

		const result = linux.socket(linux.AF.UNIX, linux.SOCK.STREAM | linux.SOCK.CLOEXEC | linux.SOCK.NONBLOCK, 0);
		if (sock.failed(result)) return false;
		const fd: i32 = @intCast(result);
		defer _ = linux.close(fd);

		var address: linux.sockaddr.un = .{ .path = undefined };
		@memset(&address.path, 0);
		@memcpy(address.path[0..path.len], path);
		if (sock.failed(linux.connect(fd, @ptrCast(&address), @sizeOf(linux.sockaddr.un)))) return false;

		sock.writeAll(fd, line) catch return false;
		return true;
	}

	fn close(self: *Lupa) void {
		self.mutex.lockUncancelable(self.io);
		freeText(self.allocator, self.transcript);
		freeText(self.allocator, self.partial);
		freeAgents(self.allocator, self.agents);
		freeText(self.allocator, self.target.window);
		freeText(self.allocator, self.target.agent);
		freeStrokes(self.allocator, self.strokes);
		if (self.confirm) |confirm| freeConfirm(self.allocator, confirm);
		freeCommands(self.allocator, self.commands);
		self.transcript = &.{};
		self.partial = &.{};
		self.agents = &.{};
		self.target = .{};
		self.strokes = &.{};
		self.confirm = null;
		self.commands = &.{};
		self.mutex.unlock(self.io);
		self.scratch.deinit();
	}
};

fn parseBox(body: []const u8) ?Box {
	var it = std.mem.tokenizeAny(u8, body, " \t\r\n");
	const x = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	const y = std.fmt.parseInt(i32, it.next() orelse return null, 10) catch return null;
	return .{ .x = x, .y = y, .placed = true };
}

fn writeCommand(value: json.Value, writer: *Writer, place: *?Box) !usize {
	var count: usize = 0;
	try writer.writeByte('{');

	if (json.field(value, "send")) |field| {
		const text = try textValue(field, max_send, true);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"send\":");
		try json.encodeText(writer, text);
		count += 1;
	}

	if (json.field(value, "listen")) |field| {
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"listen\":");
		switch (field) {
			.bool => |flag| try writer.print("{}", .{flag}),
			.string => |text| {
				if (!std.mem.eql(u8, text, "toggle")) return error.Invalid;
				try writer.writeAll("\"toggle\"");
			},
			else => return error.Invalid,
		}
		count += 1;
	}

	if (json.field(value, "confirm")) |field| {
		var id: []const u8 = undefined;
		var yes: bool = undefined;
		switch (field) {
			.object => {
				id = try requiredText(field, "id", max_id, false);
				if (json.field(field, "yes")) |yes_field| {
					yes = try boolValue(yes_field);
				} else if (json.field(field, "no")) |no_field| {
					yes = !(try boolValue(no_field));
				} else {
					return error.Invalid;
				}
			},
			.string => |text| {
				id = try checkText(text, max_id, false);
				yes = try boolValue(json.field(value, "yes") orelse return error.Invalid);
			},
			else => return error.Invalid,
		}
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"confirm\":{\"id\":");
		try json.encodeText(writer, id);
		try writer.writeAll(",\"yes\":");
		try writer.print("{}", .{yes});
		try writer.writeByte('}');
		count += 1;
	}

	if (json.field(value, "autonomy")) |field| {
		const flag = try boolValue(field);
		if (count > 0) try writer.writeByte(',');
		try writer.print("\"autonomy\":{}", .{flag});
		count += 1;
	}

	if (json.field(value, "stop")) |field| {
		if (try boolValue(field)) {
			if (count > 0) try writer.writeByte(',');
			try writer.writeAll("\"stop\":true");
			count += 1;
		}
	}

	if (json.field(value, "kill")) |field| {
		if (try boolValue(field)) {
			if (count > 0) try writer.writeByte(',');
			try writer.writeAll("\"kill\":true");
			count += 1;
		}
	}

	if (json.field(value, "invoke")) |field| {
		const id = try textValue(field, max_id, false);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"invoke\":");
		try json.encodeText(writer, id);
		count += 1;
	}

	if (json.field(value, "place")) |field| {
		if (field != .object) return error.Invalid;
		const x = try coordValue(field, "x");
		const y = try coordValue(field, "y");
		if (count > 0) try writer.writeByte(',');
		try writer.print("\"place\":{{\"x\":{d},\"y\":{d}}}", .{ x, y });
		count += 1;
		place.* = .{ .x = x, .y = y, .placed = true };
	}

	try writer.writeByte('}');
	return count;
}

fn coordValue(field: json.Value, key: []const u8) !i32 {
	const value = try optNumber(field, key, -max_coord, max_coord) orelse return error.Invalid;
	return @intFromFloat(@round(value));
}

fn parseUpdate(allocator: Allocator, value: json.Value) !Update {
	if (value != .object) return error.Invalid;
	var update: Update = .{};
	errdefer update.deinit(allocator);

	if (try optBool(value, "running")) |flag| update.running = flag;
	if (try optBool(value, "listening")) |flag| update.listening = flag;
	if (try optBool(value, "speaking")) |flag| update.speaking = flag;
	if (try optBool(value, "autonomous")) |flag| update.autonomous = flag;
	if (try parseLevels(value, "levels")) |levels| update.levels = levels;
	if (try parseLevels(value, "ttsLevels")) |levels| update.tts_levels = levels;

	if (json.field(value, "transcript")) |field| update.transcript = try dupeText(allocator, try textValue(field, max_transcript, true));
	if (json.field(value, "partial")) |field| update.partial = try dupeText(allocator, try textValue(field, max_partial, true));

	if (json.field(value, "agents")) |field| update.agents = try parseAgents(allocator, field);
	if (json.field(value, "target")) |field| {
		if (field != .object) return error.Invalid;
		if (try optString(field, "window", max_window)) |text| update.target_window = try dupeText(allocator, text);
		if (try optString(field, "agent", max_id)) |text| update.target_agent = try dupeText(allocator, text);
	}
	if (json.field(value, "strokes")) |field| update.strokes = try parseStrokes(allocator, field);
	if (json.field(value, "confirm")) |field| {
		update.confirm_set = true;
		if (field != .null) update.confirm = try parseConfirm(allocator, field);
	}
	if (json.field(value, "commands")) |field| update.commands = try parseCommands(allocator, field);

	return update;
}

fn parseLevels(value: json.Value, key: []const u8) !?[level_count]f64 {
	const found = json.field(value, key) orelse return null;
	if (found != .array) return error.Invalid;
	const items = found.array.items;
	if (items.len > level_count) return error.Invalid;
	var out: [level_count]f64 = @splat(0);
	for (items, 0..) |item, index| out[index] = try numberValue(item, 0, 1);
	return out;
}

fn parseAgents(allocator: Allocator, value: json.Value) ![]Agent {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_agents) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(Agent, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |agent| freeAgent(allocator, agent);
		allocator.free(list);
	}
	for (items) |item| {
		list[count] = try parseAgent(allocator, item);
		count += 1;
	}
	return list;
}

fn parseAgent(allocator: Allocator, value: json.Value) !Agent {
	if (value != .object) return error.Invalid;
	var agent: Agent = .{
		.id = &.{},
		.name = &.{},
		.color = 0,
		.status = &.{},
		.window = &.{},
		.cursor = .{},
		.cursor_set = false,
	};
	errdefer freeAgent(allocator, agent);

	agent.id = try dupeText(allocator, try requiredText(value, "id", max_id, false));
	if (try optString(value, "name", max_name)) |text| agent.name = try dupeText(allocator, text);
	agent.color = try optInt(value, "color", 0, palette_count - 1) orelse 0;
	if (try optString(value, "status", max_status)) |text| agent.status = try dupeText(allocator, text);
	if (try optString(value, "window", max_window)) |text| agent.window = try dupeText(allocator, text);
	if (json.field(value, "cursor")) |field| {
		if (field != .object) return error.Invalid;
		agent.cursor.x = try optNumber(field, "x", -max_coord, max_coord) orelse 0;
		agent.cursor.y = try optNumber(field, "y", -max_coord, max_coord) orelse 0;
		agent.cursor.visible = try optBool(field, "visible") orelse false;
		agent.cursor_set = true;
	}
	return agent;
}

fn parseStrokes(allocator: Allocator, value: json.Value) ![]Stroke {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_strokes) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(Stroke, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |stroke| freeStroke(allocator, stroke);
		allocator.free(list);
	}
	for (items) |item| {
		list[count] = try parseStroke(allocator, item);
		count += 1;
	}
	return list;
}

fn parseStroke(allocator: Allocator, value: json.Value) !Stroke {
	if (value != .object) return error.Invalid;
	var stroke: Stroke = .{
		.id = &.{},
		.agent = &.{},
		.points = &.{},
		.fading = false,
	};
	errdefer freeStroke(allocator, stroke);

	stroke.id = try dupeText(allocator, try requiredText(value, "id", max_id, false));
	if (try optString(value, "agent", max_id)) |text| stroke.agent = try dupeText(allocator, text);
	stroke.fading = try optBool(value, "fading") orelse false;
	const points_field = json.field(value, "points") orelse return error.Invalid;
	if (points_field != .array) return error.Invalid;
	const items = points_field.array.items;
	if (items.len > max_points) return error.Invalid;
	if (items.len > 0) {
		const points = try allocator.alloc([2]f64, items.len);
		stroke.points = points;
		for (items, 0..) |item, index| points[index] = try parsePoint(item);
	}
	return stroke;
}

fn parsePoint(value: json.Value) ![2]f64 {
	switch (value) {
		.array => |array| {
			if (array.items.len != 2) return error.Invalid;
			return .{
				try numberValue(array.items[0], -max_coord, max_coord),
				try numberValue(array.items[1], -max_coord, max_coord),
			};
		},
		.object => {
			const x = try optNumber(value, "x", -max_coord, max_coord) orelse return error.Invalid;
			const y = try optNumber(value, "y", -max_coord, max_coord) orelse return error.Invalid;
			return .{ x, y };
		},
		else => return error.Invalid,
	}
}

fn parseCommands(allocator: Allocator, value: json.Value) ![]Command {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_commands) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(Command, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |command| freeCommand(allocator, command);
		allocator.free(list);
	}
	for (items) |item| {
		list[count] = try parseCommand(allocator, item);
		count += 1;
	}
	return list;
}

fn parseCommand(allocator: Allocator, value: json.Value) !Command {
	if (value != .object) return error.Invalid;
	var command: Command = .{
		.id = &.{},
		.label = &.{},
		.phrases = &.{},
		.arg = .none,
		.risky = false,
	};
	errdefer freeCommand(allocator, command);

	command.id = try dupeText(allocator, try requiredText(value, "id", max_id, false));
	if (try optString(value, "label", max_label)) |text| command.label = try dupeText(allocator, text);
	if (json.field(value, "arg")) |field| {
		const text = try textValue(field, max_arg, false);
		command.arg = std.meta.stringToEnum(CommandArg, text) orelse return error.Invalid;
	}
	command.risky = try optBool(value, "risky") orelse false;
	if (json.field(value, "phrases")) |field| {
		if (field != .array) return error.Invalid;
		const items = field.array.items;
		if (items.len > max_phrases) return error.Invalid;
		if (items.len > 0) {
			const phrases = try allocator.alloc([]u8, items.len);
			for (phrases) |*slot| slot.* = &.{};
			command.phrases = phrases;
			for (items, 0..) |item, index| {
				const text = try textValue(item, max_phrase, true);
				phrases[index] = try dupeText(allocator, text);
			}
		}
	}
	return command;
}

fn parseConfirm(allocator: Allocator, value: json.Value) !Confirm {
	if (value != .object) return error.Invalid;
	var confirm: Confirm = .{
		.id = &.{},
		.agent = &.{},
		.action = &.{},
		.deadline_ms = 0,
	};
	errdefer freeConfirm(allocator, confirm);

	confirm.id = try dupeText(allocator, try requiredText(value, "id", max_id, false));
	if (try optString(value, "agent", max_id)) |text| confirm.agent = try dupeText(allocator, text);
	if (try optString(value, "action", max_action)) |text| confirm.action = try dupeText(allocator, text);
	confirm.deadline_ms = try optInt(value, "deadlineMs", 0, std.math.maxInt(i64)) orelse 0;
	return confirm;
}

fn parseCursorItem(value: json.Value) !CursorUpdate {
	if (value != .object) return error.Invalid;
	const id_field = json.field(value, "id") orelse json.field(value, "agent") orelse return error.Invalid;
	const id = try textValue(id_field, max_id, false);
	const source = json.field(value, "cursor") orelse value;
	if (source != .object) return error.Invalid;
	const x = try optNumber(source, "x", -max_coord, max_coord) orelse return error.Invalid;
	const y = try optNumber(source, "y", -max_coord, max_coord) orelse return error.Invalid;
	const visible = try optBool(source, "visible") orelse try optBool(value, "visible");
	return .{ .id = id, .x = x, .y = y, .visible = visible };
}

fn optBool(value: json.Value, key: []const u8) !?bool {
	const field = json.field(value, key) orelse return null;
	return try boolValue(field);
}

fn boolValue(field: json.Value) !bool {
	return switch (field) {
		.bool => |flag| flag,
		else => error.Invalid,
	};
}

fn optString(value: json.Value, key: []const u8, max: usize) !?[]const u8 {
	const field = json.field(value, key) orelse return null;
	return try textValue(field, max, true);
}

fn requiredText(value: json.Value, key: []const u8, max: usize, allow_empty: bool) ![]const u8 {
	const field = json.field(value, key) orelse return error.Invalid;
	return try textValue(field, max, allow_empty);
}

fn textValue(field: json.Value, max: usize, allow_empty: bool) ![]const u8 {
	const text = switch (field) {
		.string => |string| string,
		else => return error.Invalid,
	};
	return try checkText(text, max, allow_empty);
}

fn checkText(text: []const u8, max: usize, allow_empty: bool) ![]const u8 {
	if (text.len > max) return error.Invalid;
	if (!allow_empty and text.len == 0) return error.Invalid;
	if (!std.unicode.utf8ValidateSlice(text)) return error.Invalid;
	return text;
}

fn optInt(value: json.Value, key: []const u8, min: i64, max: i64) !?i64 {
	const field = json.field(value, key) orelse return null;
	const number: i64 = switch (field) {
		.integer => |integer| integer,
		.float => |float| block: {
			if (!std.math.isFinite(float) or float != @floor(float)) return error.Invalid;
			if (float < @as(f64, @floatFromInt(min)) or float > @as(f64, @floatFromInt(max))) return error.Invalid;
			break :block @intFromFloat(float);
		},
		else => return error.Invalid,
	};
	if (number < min or number > max) return error.Invalid;
	return number;
}

fn optNumber(value: json.Value, key: []const u8, min: f64, max: f64) !?f64 {
	const field = json.field(value, key) orelse return null;
	return try numberValue(field, min, max);
}

fn numberValue(field: json.Value, min: f64, max: f64) !f64 {
	const number: f64 = switch (field) {
		.integer => |integer| @floatFromInt(integer),
		.float => |float| float,
		else => return error.Invalid,
	};
	if (!std.math.isFinite(number) or number < min or number > max) return error.Invalid;
	return number;
}

fn dupeText(allocator: Allocator, text: []const u8) ![]u8 {
	if (text.len == 0) return &.{};
	return allocator.dupe(u8, text);
}

fn freeText(allocator: Allocator, text: []u8) void {
	if (text.len > 0) allocator.free(text);
}

fn freeAgent(allocator: Allocator, agent: Agent) void {
	freeText(allocator, agent.id);
	freeText(allocator, agent.name);
	freeText(allocator, agent.status);
	freeText(allocator, agent.window);
}

fn freeAgents(allocator: Allocator, agents: []Agent) void {
	for (agents) |agent| freeAgent(allocator, agent);
	if (agents.len > 0) allocator.free(agents);
}

fn freeStroke(allocator: Allocator, stroke: Stroke) void {
	freeText(allocator, stroke.id);
	freeText(allocator, stroke.agent);
	if (stroke.points.len > 0) allocator.free(stroke.points);
}

fn freeStrokes(allocator: Allocator, strokes: []Stroke) void {
	for (strokes) |stroke| freeStroke(allocator, stroke);
	if (strokes.len > 0) allocator.free(strokes);
}

fn freeCommand(allocator: Allocator, command: Command) void {
	freeText(allocator, command.id);
	freeText(allocator, command.label);
	for (command.phrases) |phrase| freeText(allocator, phrase);
	if (command.phrases.len > 0) allocator.free(command.phrases);
}

fn freeCommands(allocator: Allocator, commands: []Command) void {
	for (commands) |command| freeCommand(allocator, command);
	if (commands.len > 0) allocator.free(commands);
}

fn freeConfirm(allocator: Allocator, confirm: Confirm) void {
	freeText(allocator, confirm.id);
	freeText(allocator, confirm.agent);
	freeText(allocator, confirm.action);
}

test "state merges partial updates and renders the snapshot shape" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const first = try json.parse(a,
		\\{"running":true,"listening":true,"speaking":false,"levels":[0.1,0.2,0.3,0.4,0.5],"ttsLevels":[0.5,0.4,0.3,0.2,0.1],
		\\"transcript":"hello","partial":"hel","agents":[{"id":"a1","name":"Agent 1","color":2,"status":"working","window":"0x1","cursor":{"x":10.5,"y":20,"visible":true}}],
		\\"target":{"window":"0x1","agent":"a1"},"strokes":[{"id":"s1","agent":"a1","points":[[1,2],[3,4]],"fading":true}],
		\\"confirm":{"id":"c1","agent":"a1","action":"send mail","deadlineMs":123456},"autonomous":true,
		\\"commands":[{"id":"open","label":"Open","phrases":["open it"],"arg":"target","risky":true}]}
	);
	try std.testing.expectEqualStrings("{}", try lupa.call("state", first.value, a));

	const second = try json.parse(a, "{\"transcript\":\"bye\",\"levels\":[1,0,0,0,0]}");
	try std.testing.expectEqualStrings("{}", try lupa.call("state", second.value, a));

	const body = try hub.snapshot(a);
	const root = (try json.parse(a, body)).value;
	const section = json.field(root, "lupa").?;

	try std.testing.expect(json.flag(section, "running"));
	try std.testing.expect(json.flag(section, "listening"));
	try std.testing.expect(!json.flag(section, "speaking"));
	try std.testing.expectEqualStrings("bye", json.textAt(section, "transcript"));
	try std.testing.expectEqualStrings("hel", json.textAt(section, "partial"));
	try std.testing.expect(json.flag(section, "autonomous"));
	try std.testing.expectEqual(@as(usize, 5), json.listAt(section, "levels").len);
	try std.testing.expectEqual(@as(f64, 1), json.number(json.listAt(section, "levels")[0]));
	try std.testing.expectEqual(@as(f64, 0.5), json.number(json.listAt(section, "ttsLevels")[0]));

	const agents = json.listAt(section, "agents");
	try std.testing.expectEqual(@as(usize, 1), agents.len);
	try std.testing.expectEqualStrings("a1", json.textAt(agents[0], "id"));
	try std.testing.expectEqualStrings("Agent 1", json.textAt(agents[0], "name"));
	try std.testing.expectEqual(@as(i64, 2), json.field(agents[0], "color").?.integer);
	try std.testing.expectEqualStrings("working", json.textAt(agents[0], "status"));
	try std.testing.expectEqualStrings("0x1", json.textAt(agents[0], "window"));
	const cursor = json.field(agents[0], "cursor").?;
	try std.testing.expectEqual(@as(f64, 10.5), json.numberAt(cursor, "x"));
	try std.testing.expectEqual(@as(f64, 20), json.numberAt(cursor, "y"));
	try std.testing.expect(json.flag(cursor, "visible"));

	const target = json.field(section, "target").?;
	try std.testing.expectEqualStrings("0x1", json.textAt(target, "window"));
	try std.testing.expectEqualStrings("a1", json.textAt(target, "agent"));

	const strokes = json.listAt(section, "strokes");
	try std.testing.expectEqual(@as(usize, 1), strokes.len);
	const points = json.listAt(strokes[0], "points");
	try std.testing.expectEqual(@as(usize, 2), points.len);
	try std.testing.expectEqual(@as(f64, 1), json.number(points[0].array.items[0]));
	try std.testing.expectEqual(@as(f64, 4), json.number(points[1].array.items[1]));
	try std.testing.expect(json.flag(strokes[0], "fading"));

	const confirm = json.field(section, "confirm").?;
	try std.testing.expectEqualStrings("c1", json.textAt(confirm, "id"));
	try std.testing.expectEqualStrings("send mail", json.textAt(confirm, "action"));
	try std.testing.expectEqual(@as(i64, 123456), json.field(confirm, "deadlineMs").?.integer);

	const box = json.field(section, "box").?;
	try std.testing.expect(!json.flag(box, "placed"));
	const commands = json.listAt(section, "commands");
	try std.testing.expectEqual(@as(usize, 1), commands.len);
	try std.testing.expectEqualStrings("Open", json.textAt(commands[0], "label"));
	try std.testing.expectEqualStrings("open it", json.listAt(commands[0], "phrases")[0].string);
	try std.testing.expectEqualStrings("target", json.textAt(commands[0], "arg"));
	try std.testing.expect(json.flag(commands[0], "risky"));
}

test "commands stay until a state push omits them or clears them" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const first = try json.parse(a, "{\"commands\":[{\"id\":\"click\",\"label\":\"Click\",\"phrases\":[\"click\"],\"arg\":\"target\",\"risky\":false},{\"id\":\"type\",\"label\":\"Type\",\"phrases\":[\"type\"]}]}");
	_ = try lupa.call("state", first.value, a);

	const omitted = try json.parse(a, "{\"transcript\":\"next\"}");
	_ = try lupa.call("state", omitted.value, a);

	const body = try hub.snapshot(a);
	var commands = json.listAt(json.field((try json.parse(a, body)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 2), commands.len);
	try std.testing.expectEqualStrings("click", json.textAt(commands[0], "id"));
	try std.testing.expectEqualStrings("target", json.textAt(commands[0], "arg"));
	try std.testing.expectEqualStrings("type", json.textAt(commands[1], "id"));
	try std.testing.expectEqualStrings("none", json.textAt(commands[1], "arg"));
	try std.testing.expect(!json.flag(commands[1], "risky"));

	const invalid = try json.parse(a, "{\"commands\":[{\"id\":\"bad\",\"arg\":\"bogus\"}]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", invalid.value, a));
	const unchanged = try hub.snapshot(a);
	commands = json.listAt(json.field((try json.parse(a, unchanged)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 2), commands.len);

	const cleared = try json.parse(a, "{\"commands\":[]}");
	_ = try lupa.call("state", cleared.value, a);
	const empty = try hub.snapshot(a);
	commands = json.listAt(json.field((try json.parse(a, empty)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 0), commands.len);
}

test "caps and invalid state or cursor updates are rejected without changing state" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const initial = try json.parse(a, "{\"transcript\":\"keep\",\"agents\":[{\"id\":\"a1\",\"cursor\":{\"x\":1,\"y\":2,\"visible\":true}}]}");
	_ = try lupa.call("state", initial.value, a);

	const long = try a.alloc(u8, max_transcript + 1);
	@memset(long, 'a');
	const long_body = try std.fmt.allocPrint(a, "{{\"transcript\":\"{s}\"}}", .{long});
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, long_body)).value, a));

	var writer: Writer.Allocating = .init(a);
	try writer.writer.writeAll("{\"agents\":[");
	for (0..max_agents + 1) |index| {
		if (index > 0) try writer.writer.writeByte(',');
		try writer.writer.print("{{\"id\":\"a{d}\"}}", .{index});
	}
	try writer.writer.writeAll("]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, writer.written())).value, a));

	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"levels\":[0,0,0,0,0,0]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"agents\":[{\"id\":\"a1\",\"color\":6}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"transcript\":\"changed\",\"levels\":[0,0,0,0,0,0]}")).value, a));

	var points: Writer.Allocating = .init(a);
	try points.writer.writeAll("{\"strokes\":[{\"id\":\"s\",\"points\":[");
	for (0..max_points + 1) |index| {
		if (index > 0) try points.writer.writeByte(',');
		try points.writer.writeAll("[0,0]");
	}
	try points.writer.writeAll("]}]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, points.written())).value, a));

	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"id\":\"a1\",\"x\":2000000,\"y\":0}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"id\":\"a1\",\"x\":\"bad\",\"y\":0}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"cursors\":[{\"id\":\"a1\",\"x\":1,\"y\":2},{\"id\":\"a2\",\"x\":0}]}")).value, a));

	const body = try hub.snapshot(a);
	const section = json.field((try json.parse(a, body)).value, "lupa").?;
	try std.testing.expectEqualStrings("keep", json.textAt(section, "transcript"));
	const agent = json.listAt(section, "agents")[0];
	try std.testing.expectEqual(@as(f64, 1), json.numberAt(json.field(agent, "cursor").?, "x"));
	try std.testing.expectEqual(@as(f64, 2), json.numberAt(json.field(agent, "cursor").?, "y"));
}

test "commands forward to the app socket and drop with running false when it is absent" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const state_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/box.txt", .{tmp.sub_path});
	defer allocator.free(state_path);
	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-cmd-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};
	lupa.state_path = state_path;
	lupa.cmd_path = path;

	var server = try sock.Server.init(path);
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const cases = [_]struct { input: []const u8, expected: []const u8 }{
		.{ .input = "{\"send\":\"hi \\\"there\\\"\"}", .expected = "{\"send\":\"hi \\\"there\\\"\"}" },
		.{ .input = "{\"listen\":true}", .expected = "{\"listen\":true}" },
		.{ .input = "{\"confirm\":{\"id\":\"c1\",\"yes\":false}}", .expected = "{\"confirm\":{\"id\":\"c1\",\"yes\":false}}" },
		.{ .input = "{\"autonomy\":false}", .expected = "{\"autonomy\":false}" },
		.{ .input = "{\"stop\":true}", .expected = "{\"stop\":true}" },
		.{ .input = "{\"kill\":true}", .expected = "{\"kill\":true}" },
		.{ .input = "{\"invoke\":\"open\"}", .expected = "{\"invoke\":\"open\"}" },
		.{ .input = "{\"place\":{\"x\":12.4,\"y\":-3.6}}", .expected = "{\"place\":{\"x\":12,\"y\":-4}}" },
	};
	for (cases) |case| {
		lupa.onCommand((try json.parse(a, case.input)).value);
		const fd = try server.accept();
		var read_buffer: [1024]u8 = undefined;
		var connection: sock.Connection = .{ .fd = fd, .buffer = &read_buffer };
		defer connection.close();
		const line = (try connection.readLine()) orelse return error.NoLine;
		try std.testing.expectEqualStrings(case.expected, line);
	}

	const saved = try proc.readFile(io, allocator, state_path);
	defer allocator.free(saved);
	try std.testing.expectEqualStrings("12 -4\n", saved);

	server.close();
	try std.Io.Dir.cwd().deleteFile(io, path);

	const running = try json.parse(a, "{\"running\":true}");
	_ = try lupa.call("state", running.value, a);
	lupa.onCommand((try json.parse(a, "{\"send\":\"lost\"}")).value);
	try std.testing.expect(!lupa.running);

	const body = try hub.snapshot(a);
	const section = json.field((try json.parse(a, body)).value, "lupa").?;
	try std.testing.expect(!json.flag(section, "running"));
	const box = json.field(section, "box").?;
	try std.testing.expect(json.flag(box, "placed"));
	try std.testing.expectEqual(@as(i64, 12), json.field(box, "x").?.integer);
	try std.testing.expectEqual(@as(i64, -4), json.field(box, "y").?.integer);
}

test "call forwards ui command methods and rejects unknown ones" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const state_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/box.txt", .{tmp.sub_path});
	defer allocator.free(state_path);
	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-call-ui-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};
	lupa.state_path = state_path;
	lupa.cmd_path = path;

	var server = try sock.Server.init(path);
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const cases = [_]struct { method: []const u8, args: []const u8, expected: []const u8 }{
		.{ .method = "listen", .args = "true", .expected = "{\"listen\":true}" },
		.{ .method = "listen", .args = "\"toggle\"", .expected = "{\"listen\":\"toggle\"}" },
		.{ .method = "send", .args = "\"hello\"", .expected = "{\"send\":\"hello\"}" },
		.{ .method = "confirm", .args = "{\"id\":\"c1\",\"yes\":true}", .expected = "{\"confirm\":{\"id\":\"c1\",\"yes\":true}}" },
		.{ .method = "autonomy", .args = "true", .expected = "{\"autonomy\":true}" },
		.{ .method = "stop", .args = "true", .expected = "{\"stop\":true}" },
		.{ .method = "kill", .args = "true", .expected = "{\"kill\":true}" },
		.{ .method = "invoke", .args = "\"open\"", .expected = "{\"invoke\":\"open\"}" },
		.{ .method = "place", .args = "{\"x\":3,\"y\":4}", .expected = "{\"place\":{\"x\":3,\"y\":4}}" },
	};
	for (cases) |case| {
		const command_args = (try json.parse(a, case.args)).value;
		try std.testing.expectEqualStrings("{}", try lupa.call(case.method, command_args, a));
		const fd = try server.accept();
		var read_buffer: [1024]u8 = undefined;
		var connection: sock.Connection = .{ .fd = fd, .buffer = &read_buffer };
		defer connection.close();
		const line = (try connection.readLine()) orelse return error.NoLine;
		try std.testing.expectEqualStrings(case.expected, line);
	}
	try std.testing.expect(!lupa.listening);

	try std.testing.expectError(error.UnknownMethod, lupa.call("nope", json.Value{ .bool = true }, a));
	try std.testing.expectError(error.Invalid, lupa.call("listen", (try json.parse(a, "\"maybe\"")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("send", json.Value{ .integer = 3 }, a));

	const saved = try proc.readFile(io, allocator, state_path);
	defer allocator.free(saved);
	try std.testing.expectEqualStrings("3 4\n", saved);

	server.close();
}

test "box placement persists without state and loads back" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const state_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/box.txt", .{tmp.sub_path});
	defer allocator.free(state_path);

	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.state_path = state_path,
		.cmd_path = "/tmp/yudae-lupa-absent-socket",
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const state_value = try json.parse(a, "{\"transcript\":\"secret\",\"running\":true}");
	_ = try lupa.call("state", state_value.value, a);
	lupa.onCommand((try json.parse(a, "{\"place\":{\"x\":40,\"y\":-7}}")).value);

	const saved = try proc.readFile(io, allocator, state_path);
	defer allocator.free(saved);
	try std.testing.expectEqualStrings("40 -7\n", saved);
	try std.testing.expect(std.mem.indexOf(u8, saved, "secret") == null);

	var second: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.state_path = state_path,
	};
	defer second.close();
	second.loadBox();
	try std.testing.expectEqual(Box{ .x = 40, .y = -7, .placed = true }, second.box);

	const body = try hub.snapshot(a);
	const box = json.field(json.field((try json.parse(a, body)).value, "lupa").?, "box").?;
	try std.testing.expect(json.flag(box, "placed"));
	try std.testing.expectEqual(@as(i64, 40), json.field(box, "x").?.integer);
	try std.testing.expectEqual(@as(i64, -7), json.field(box, "y").?.integer);

	try std.testing.expect(parseBox("nonsense") == null);
	try std.testing.expect(parseBox("12") == null);
	try std.testing.expect(parseBox("12 -4\n").?.placed);
}

const CallCtx = struct {
	lupa: *Lupa,
};

fn callThunk(ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
	const context: *CallCtx = @ptrCast(@alignCast(ctx));
	if (!std.mem.eql(u8, target, "lupa")) return error.UnknownTarget;
	return context.lupa.call(method, args, allocator);
}

fn readOk(connection: *sock.Connection, arena: Allocator) !json.Value {
	while (true) {
		const reply = (try connection.readLine()) orelse return error.NoReply;
		if (std.mem.indexOf(u8, reply, "\"ok\":") == null) continue;
		return (try json.parse(arena, reply)).value;
	}
}

fn readSnapshot(connection: *sock.Connection, arena: Allocator) !json.Value {
	while (true) {
		const reply = (try connection.readLine()) orelse return error.NoReply;
		if (std.mem.indexOf(u8, reply, "\"lupa\":") == null) continue;
		return (try json.parse(arena, reply)).value;
	}
}

test "a yudae call style socket round trip updates state and reads the snapshot" {
	const allocator = std.heap.smp_allocator;
	const io = std.testing.io;
	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-call-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};

	var hub: Hub = .{ .allocator = allocator, .io = io };
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var context: CallCtx = .{ .lupa = &lupa };
	const server = try @import("../../core/ipc.zig").Ipc.init(allocator, io, path, .{
		.ctx = &context,
		.snapshots = hub.snapshots(),
		.call = callThunk,
	});
	try server.start();

	var buffer: [64 * 1024]u8 = undefined;
	var connection = try sock.Connection.connect(path, &buffer);
	defer connection.close();

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try connection.writeLine("{\"call\":{\"target\":\"lupa\",\"method\":\"state\",\"args\":{\"running\":true,\"transcript\":\"round\",\"agents\":[{\"id\":\"a1\",\"color\":1}]}}}");
	const state_reply = try readOk(&connection, a);
	try std.testing.expect(json.flag(state_reply, "ok"));
	try std.testing.expectEqual(@as(usize, 0), state_reply.object.get("result").?.object.count());

	try connection.writeLine("{\"call\":{\"target\":\"lupa\",\"method\":\"cursor\",\"args\":{\"id\":\"a1\",\"x\":5.5,\"y\":6.5,\"visible\":true}}}");
	const cursor_reply = try readOk(&connection, a);
	try std.testing.expect(json.flag(cursor_reply, "ok"));

	try connection.writeLine("{\"sync\":true}");
	const snapshot = try readSnapshot(&connection, a);
	const section = json.field(snapshot, "lupa").?;
	try std.testing.expect(json.flag(section, "running"));
	try std.testing.expectEqualStrings("round", json.textAt(section, "transcript"));
	const agent = json.listAt(section, "agents")[0];
	const cursor = json.field(agent, "cursor").?;
	try std.testing.expectEqual(@as(f64, 5.5), json.numberAt(cursor, "x"));
	try std.testing.expectEqual(@as(f64, 6.5), json.numberAt(cursor, "y"));
	try std.testing.expect(json.flag(cursor, "visible"));
}

const std = @import("std");
const linux = std.os.linux;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const localtime = @import("../../lib/text/localtime.zig");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const exec = @import("../../lib/sys/exec.zig");
const Settings = @import("../../services/settings.zig").Settings;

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
const max_bubbles = 8;
const max_bubble_text = 280;
const max_kind = 16;
const max_tools = 16;
const max_icon = 32;
const max_ink_points = 2048;
const max_memory_items = 50;
const max_transcript = 4096;
const max_partial = 1024;
const max_send = 4096;
const max_coord = 1_000_000.0;
const palette_count = 6;
const serve_backoff_base_ms: u64 = 250;
const serve_backoff_max_ms: u64 = 5000;
const serve_healthy_ms: i64 = 10_000;

const Cursor = struct {
	x: f64 = 0,
	y: f64 = 0,
	visible: bool = false,
};

const AgentAction = enum {
	idle,
	move,
	click,
	hover,
	@"type",
	drag,
	wait,
	blocked,
};

const Agent = struct {
	id: []u8,
	name: []u8,
	color: i64,
	status: []u8,
	window: []u8,
	action: AgentAction = .idle,
	cursor: Cursor = .{},
	cursor_set: bool = true,
};

const StrokeBy = enum {
	user,
	lupa,
};

const Stroke = struct {
	id: []u8,
	agent: []u8,
	points: [][2]f64,
	fading: bool,
	by: StrokeBy = .lupa,
};

const Tool = struct {
	id: []u8 = &.{},
	label: []u8 = &.{},
	icon: []u8 = &.{},
	active: bool = false,
};

const MemoryKind = enum {
	fact,
	preference,
	note,
};

const MemoryItem = struct {
	id: i64 = 0,
	kind: MemoryKind = .fact,
	text: []u8 = &.{},
	created: i64 = 0,
};

const Memory = struct {
	count: i64 = 0,
	paused: bool = false,
	items: []MemoryItem = &.{},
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

const BubbleKind = enum {
	say,
	status,
};

const Bubble = struct {
	id: i64,
	agent: i64,
	kind: BubbleKind,
	text: []u8,
	ts_ms: i64,
};

const BubbleOut = struct {
	id: i64,
	agent: i64,
	kind: []const u8,
	text: []const u8,
	ts_ms: i64,
};

const AgentOut = struct {
	id: []const u8,
	name: []const u8,
	color: i64,
	status: []const u8,
	window: []const u8,
	action: []const u8,
	cursor: Cursor,
};

const StrokeOut = struct {
	id: []const u8,
	agent: []const u8,
	points: [][2]f64,
	fading: bool,
	by: []const u8,
};

const ToolOut = struct {
	id: []const u8,
	label: []const u8,
	icon: []const u8,
	active: bool,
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
	@"error": []const u8,
	listening: bool,
	speaking: bool,
	thinking: bool,
	levels: [level_count]f64,
	ttsLevels: [level_count]f64,
	transcript: []const u8,
	partial: []const u8,
	agents: []AgentOut,
	target: Target,
	strokes: []StrokeOut,
	bubbles: []BubbleOut,
	confirm: ?ConfirmOut,
	autonomous: bool,
	commands: []CommandOut,
	tools: []ToolOut,
	memory: Memory,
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
	tool,
	ink,
	memory_forget,
	memory_forget_all,
	memory_pause,
	memory_resume,
	memory_export,
};

const Update = struct {
	running: ?bool = null,
	listening: ?bool = null,
	speaking: ?bool = null,
	thinking: ?bool = null,
	levels: ?[level_count]f64 = null,
	tts_levels: ?[level_count]f64 = null,
	transcript: ?[]u8 = null,
	partial: ?[]u8 = null,
	agents: ?[]Agent = null,
	target_window: ?[]u8 = null,
	target_agent: ?[]u8 = null,
	strokes: ?[]Stroke = null,
	bubbles: ?[]Bubble = null,
	confirm_set: bool = false,
	confirm: ?Confirm = null,
	autonomous: ?bool = null,
	commands: ?[]Command = null,
	tools: ?[]Tool = null,
	memory: ?Memory = null,

	fn deinit(self: *Update, allocator: Allocator) void {
		if (self.transcript) |text| freeText(allocator, text);
		if (self.partial) |text| freeText(allocator, text);
		if (self.agents) |agents| freeAgents(allocator, agents);
		if (self.target_window) |text| freeText(allocator, text);
		if (self.target_agent) |text| freeText(allocator, text);
		if (self.strokes) |strokes| freeStrokes(allocator, strokes);
		if (self.bubbles) |bubbles| freeBubbles(allocator, bubbles);
		if (self.confirm) |confirm| freeConfirm(allocator, confirm);
		if (self.commands) |list| freeCommands(allocator, list);
		if (self.tools) |tools| freeTools(allocator, tools);
		if (self.memory) |memory| freeMemory(allocator, memory);
	}
};

pub const Lupa = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	cmd_path: []const u8 = &.{},
	serve_fd: i32 = -1,
	serve_started: bool = false,
	serve_stopping: std.atomic.Value(bool) = .init(false),
	serve_pid: std.atomic.Value(i32) = .init(0),
	serve_done: std.atomic.Value(bool) = .init(true),
	serve_bin: []u8 = &.{},
	serve_log: []u8 = &.{},
	serve_error: []u8 = &.{},
	running: bool = false,
	listening: bool = false,
	speaking: bool = false,
	thinking: bool = false,
	levels: [level_count]f64 = @splat(0),
	tts_levels: [level_count]f64 = @splat(0),
	transcript: []u8 = &.{},
	partial: []u8 = &.{},
	agents: []Agent = &.{},
	target: Target = .{},
	strokes: []Stroke = &.{},
	bubbles: []Bubble = &.{},
	confirm: ?Confirm = null,
	autonomous: bool = false,
	fast_commands: []Command = &.{},
	tools: []Tool = &.{},
	memory: Memory = .{},
	catalog_sent: bool = false,
	catalog_sent_version: u64 = 0,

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
		return self;
	}

	const specs = struct {
		const state = catalog.Spec{ .name = "state", .summary = "Update the lupa snapshot from app state", .args = &.{catalog.o("state")}, .safety = .safe, .hidden = true };
		const cursor = catalog.Spec{ .name = "cursor", .summary = "Update agent cursor positions", .args = &.{ catalog.s("id"), catalog.n("x"), catalog.n("y"), catalog.b("visible") }, .safety = .safe, .hidden = true };
		const send = catalog.Spec{ .name = "send", .summary = "Send text to the lupa agent", .args = &.{catalog.s("send")}, .safety = .safe };
		const listen = catalog.Spec{ .name = "listen", .summary = "Set or toggle voice listening", .args = &.{catalog.any("listen")}, .safety = .safe };
		const confirm = catalog.Spec{ .name = "confirm", .summary = "Confirm or reject a pending action", .args = &.{ catalog.s("id"), catalog.b("yes") }, .safety = .safe };
		const autonomy = catalog.Spec{ .name = "autonomy", .summary = "Enable or disable autonomous mode", .args = &.{catalog.b("autonomy")}, .safety = .safe };
		const stop = catalog.Spec{ .name = "stop", .summary = "Stop current agent work", .args = &.{catalog.b("stop")}, .safety = .safe };
		const kill = catalog.Spec{ .name = "kill", .summary = "Hard kill running agents", .args = &.{catalog.b("kill")}, .safety = .confirm };
		const invoke = catalog.Spec{ .name = "invoke", .summary = "Invoke a voice UI action", .args = &.{catalog.s("invoke")}, .safety = .confirm };
		const tool = catalog.Spec{ .name = "tool", .summary = "Toggle a tool button", .args = &.{ catalog.s("id"), catalog.b("on") }, .safety = .safe };
		const ink = catalog.Spec{ .name = "ink", .summary = "Add a user ink stroke", .args = &.{catalog.a("points")}, .safety = .safe };
		const memory_forget = catalog.Spec{ .name = "memory_forget", .summary = "Forget one memory item", .args = &.{catalog.ir("id", 0, null)}, .safety = .confirm };
		const memory_forget_all = catalog.Spec{ .name = "memory_forget_all", .summary = "Forget all memory items", .args = &.{}, .safety = .confirm };
		const memory_pause = catalog.Spec{ .name = "memory_pause", .summary = "Pause memory capture", .args = &.{}, .safety = .safe };
		const memory_resume = catalog.Spec{ .name = "memory_resume", .summary = "Resume memory capture", .args = &.{}, .safety = .safe };
		const memory_export = catalog.Spec{ .name = "memory_export", .summary = "Export memory to a document", .args = &.{}, .safety = .confirm };
	};

	pub const commands = [_]catalog.Command(Lupa){
		.{ .spec = specs.send, .run = CommandHandler("send").run },
		.{ .spec = specs.listen, .run = CommandHandler("listen").run },
		.{ .spec = specs.confirm, .run = CommandHandler("confirm").run },
		.{ .spec = specs.autonomy, .run = CommandHandler("autonomy").run },
		.{ .spec = specs.stop, .run = CommandHandler("stop").run },
		.{ .spec = specs.kill, .run = CommandHandler("kill").run },
		.{ .spec = specs.invoke, .run = CommandHandler("invoke").run },
		.{ .spec = specs.tool, .run = CommandHandler("tool").run },
		.{ .spec = specs.ink, .run = CommandHandler("ink").run },
		.{ .spec = specs.memory_forget, .run = CommandHandler("memory_forget").run },
		.{ .spec = specs.memory_forget_all, .run = CommandHandler("memory_forget_all").run },
		.{ .spec = specs.memory_pause, .run = CommandHandler("memory_pause").run },
		.{ .spec = specs.memory_resume, .run = CommandHandler("memory_resume").run },
		.{ .spec = specs.memory_export, .run = CommandHandler("memory_export").run },
	};

	pub const calls = [_]catalog.Call(Lupa){
		.{ .spec = specs.state, .run = callState },
		.{ .spec = specs.cursor, .run = callCursor },
		.{ .spec = specs.send, .run = CallHandler("send").run },
		.{ .spec = specs.listen, .run = CallHandler("listen").run },
		.{ .spec = specs.confirm, .run = CallHandler("confirm").run },
		.{ .spec = specs.autonomy, .run = CallHandler("autonomy").run },
		.{ .spec = specs.stop, .run = CallHandler("stop").run },
		.{ .spec = specs.kill, .run = CallHandler("kill").run },
		.{ .spec = specs.invoke, .run = CallHandler("invoke").run },
		.{ .spec = specs.tool, .run = CallHandler("tool").run },
		.{ .spec = specs.ink, .run = CallHandler("ink").run },
		.{ .spec = specs.memory_forget, .run = CallHandler("memory_forget").run },
		.{ .spec = specs.memory_forget_all, .run = CallHandler("memory_forget_all").run },
		.{ .spec = specs.memory_pause, .run = CallHandler("memory_pause").run },
		.{ .spec = specs.memory_resume, .run = CallHandler("memory_resume").run },
		.{ .spec = specs.memory_export, .run = CallHandler("memory_export").run },
	};

	fn CommandHandler(comptime name: []const u8) type {
		return struct {
			fn run(self: *Lupa, value: json.Value) void {
				const field = json.field(value, name) orelse return;
				self.applySingle(name, field, value) catch {};
			}
		};
	}

	fn CallHandler(comptime name: []const u8) type {
		return struct {
			fn run(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
				self.applySingle(name, args, null) catch |err| return err;
				return allocator.dupe(u8, "{}");
			}
		};
	}

	fn callState(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		try self.applyState(args);
		return allocator.dupe(u8, "{}");
	}

	fn callCursor(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		try self.applyCursor(args);
		return allocator.dupe(u8, "{}");
	}

	pub fn provider(self: *Lupa) hubmod.Provider {
		return hubmod.Provider.of(Lupa, "lupa", self);
	}

	pub fn start(self: *Lupa) void {
		if (self.serve_started) return;
		var enabled = true;
		if (Settings.load(self.io, self.allocator)) |cfg| {
			enabled = cfg.flag("lupaEnabled", true);
			cfg.deinit();
		}
		if (!enabled) return;
		self.startServe() catch |err| self.setServeState(false, @errorName(err));
	}

	fn startServe(self: *Lupa) !void {
		if (self.serve_started) return;
		const fd = linux.eventfd(0, linux.EFD.CLOEXEC | linux.EFD.NONBLOCK);
		if (sock.failed(fd)) return error.EventFd;
		if (self.serve_bin.len == 0) self.serve_bin = try resolveServeBin(self.io, self.allocator);
		if (self.serve_log.len == 0) self.serve_log = try defaultServeLog(self.io, self.allocator);
		self.serve_fd = @intCast(fd);
		self.serve_stopping.store(false, .release);
		self.serve_done.store(false, .release);
		self.serve_started = true;
		const thread = std.Thread.spawn(.{}, serveLoop, .{self}) catch |err| {
			self.serve_started = false;
			_ = linux.close(self.serve_fd);
			self.serve_fd = -1;
			self.serve_done.store(true, .release);
			return err;
		};
		thread.detach();
	}

	fn serveLoop(self: *Lupa) void {
		defer self.serve_done.store(true, .release);
		var backoff: u64 = serve_backoff_base_ms;
		while (!self.serve_stopping.load(.acquire)) {
			var child = self.spawnServe() catch |err| {
				self.setServeState(false, @errorName(err));
				if (!self.waitBackoff(&backoff)) break;
				continue;
			};
			const started = fmt.nowMs(self.io);
			self.serve_pid.store(child.id orelse 0, .release);
			self.mutex.lockUncancelable(self.io);
			self.catalog_sent = false;
			self.mutex.unlock(self.io);
			self.setServeState(true, "");
			const term = child.wait(self.io) catch |err| {
				self.serve_pid.store(0, .release);
				if (!self.serve_stopping.load(.acquire)) self.setServeState(false, @errorName(err));
				if (!self.waitBackoff(&backoff)) break;
				continue;
			};
			self.serve_pid.store(0, .release);
			if (self.serve_stopping.load(.acquire)) break;
			if (fmt.nowMs(self.io) - started >= serve_healthy_ms) backoff = serve_backoff_base_ms;
			var buffer: [64]u8 = undefined;
			const message = switch (term) {
				.exited => |code| std.fmt.bufPrint(&buffer, "exited {d}", .{code}) catch "exited",
				.signal => |signal| std.fmt.bufPrint(&buffer, "signal {d}", .{@intFromEnum(signal)}) catch "signal",
				else => "stopped",
			};
			self.setServeState(false, message);
			if (!self.waitBackoff(&backoff)) break;
			backoff = @min(backoff *| 2, serve_backoff_max_ms);
		}
		self.setServeState(false, "");
	}

	fn spawnServe(self: *Lupa) !std.process.Child {
		try std.Io.Dir.cwd().createDirPath(self.io, std.fs.path.dirname(self.serve_log) orelse ".");
		const terminated = try self.allocator.allocSentinel(u8, self.serve_log.len, 0);
		defer self.allocator.free(terminated);
		@memcpy(terminated, self.serve_log);
		const opened = linux.open(terminated.ptr, .{ .ACCMODE = .WRONLY, .CREAT = true, .APPEND = true, .CLOEXEC = true }, 0o644);
		if (sock.failed(opened)) return error.OpenLog;
		const log_file: std.Io.File = .{ .handle = @intCast(opened), .flags = .{ .nonblocking = false } };
		defer log_file.close(self.io);

		var argv_buffer: [7][]const u8 = undefined;
		var count: usize = 0;
		if (proc.exists(self.io, "/usr/bin/setpriv")) {
			argv_buffer[count] = "/usr/bin/setpriv";
			count += 1;
			argv_buffer[count] = "--pdeathsig";
			count += 1;
			argv_buffer[count] = "TERM";
			count += 1;
			argv_buffer[count] = "--";
			count += 1;
		}
		argv_buffer[count] = self.serve_bin;
		count += 1;
		argv_buffer[count] = "serve";
		count += 1;
		return exec.spawn(self.io, .{
			.argv = argv_buffer[0..count],
			.stdin = .ignore,
			.stdout = .{ .file = log_file },
			.stderr = .{ .file = log_file },
		});
	}

	fn waitBackoff(self: *Lupa, backoff: *u64) bool {
		if (self.serve_stopping.load(.acquire)) return false;
		var fds = [_]linux.pollfd{.{ .fd = self.serve_fd, .events = linux.POLL.IN, .revents = 0 }};
		const ready = linux.poll(&fds, 1, @intCast(backoff.*));
		if (ready > 0 and fds[0].revents & linux.POLL.IN != 0) {
			var value: u64 = 0;
			_ = linux.read(self.serve_fd, std.mem.asBytes(&value), 8);
		}
		return !self.serve_stopping.load(.acquire);
	}

	fn wake(self: *Lupa) void {
		if (self.serve_fd < 0) return;
		const one: u64 = 1;
		_ = linux.write(self.serve_fd, std.mem.asBytes(&one), 8);
	}

	pub fn stopServe(self: *Lupa) void {
		if (!self.serve_started) return;
		self.serve_stopping.store(true, .release);
		self.wake();
		const pid = self.serve_pid.load(.acquire);
		if (pid > 0) std.posix.kill(pid, std.posix.SIG.TERM) catch {};
		var waited: usize = 0;
		while (!self.serve_done.load(.acquire) and waited < 300) : (waited += 1) sleep.ms(10);
		if (!self.serve_done.load(.acquire)) {
			const still = self.serve_pid.load(.acquire);
			if (still > 0) std.posix.kill(still, std.posix.SIG.KILL) catch {};
			waited = 0;
			while (!self.serve_done.load(.acquire) and waited < 300) : (waited += 1) sleep.ms(10);
		}
		self.serve_started = false;
		if (self.serve_fd >= 0) {
			_ = linux.close(self.serve_fd);
			self.serve_fd = -1;
		}
	}

	fn setServeState(self: *Lupa, running: bool, message: []const u8) void {
		const copy: []u8 = dupeText(self.allocator, message) catch &.{};
		self.mutex.lockUncancelable(self.io);
		self.running = running;
		freeText(self.allocator, self.serve_error);
		self.serve_error = copy;
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	pub fn call(self: *Lupa, method: []const u8, args: json.Value, allocator: Allocator) ![]u8 {
		return catalog.dispatchCall(Lupa, self, Lupa.calls, method, args, allocator);
	}

	fn applySingle(self: *Lupa, name: []const u8, field: json.Value, outer: ?json.Value) !void {
		var map: std.json.ObjectMap = .empty;
		defer map.deinit(self.allocator);
		try map.put(self.allocator, name, field);
		if (std.mem.eql(u8, name, "confirm") and field == .string) {
			if (outer) |whole| if (json.field(whole, "yes")) |yes| try map.put(self.allocator, "yes", yes);
		}
		const value: json.Value = .{ .object = map };
		var out: Writer.Allocating = .init(self.allocator);
		defer out.deinit();
		const export_path = if (json.field(value, "memory_export") != null) try memoryExportPath(self.io, self.allocator) else null;
		defer if (export_path) |path| self.allocator.free(path);
		const count = try writeCommand(value, &out.writer, export_path);
		if (count == 0) return;
		try out.writer.writeByte('\n');
		if (!self.forward(out.written())) {
			self.mutex.lockUncancelable(self.io);
			self.running = false;
			self.mutex.unlock(self.io);
			self.hub.publish();
		}
	}

	fn forwardCatalogue(self: *Lupa) void {
		if (self.cmd_path.len == 0 or self.cmd_path.len >= 108) return;
		const version = self.hub.commandsVersion();
		self.mutex.lockUncancelable(self.io);
		const already = self.catalog_sent and self.catalog_sent_version == version;
		self.mutex.unlock(self.io);
		if (already) return;
		const body = self.hub.visibleCommands(self.allocator) catch return;
		defer self.allocator.free(body);
		var line: Writer.Allocating = .init(self.allocator);
		defer line.deinit();
		line.writer.writeAll("{\"catalog\":") catch return;
		line.writer.writeAll(body) catch return;
		line.writer.writeAll("}\n") catch return;
		if (!self.forward(line.written())) return;
		self.mutex.lockUncancelable(self.io);
		self.catalog_sent = true;
		self.catalog_sent_version = version;
		self.mutex.unlock(self.io);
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
			.action = @tagName(agent.action),
			.cursor = agent.cursor,
		};

		const strokes = try arena.alloc(StrokeOut, self.strokes.len);
		for (self.strokes, 0..) |stroke, index| strokes[index] = .{
			.id = stroke.id,
			.agent = stroke.agent,
			.points = stroke.points,
			.fading = stroke.fading,
			.by = @tagName(stroke.by),
		};

		const bubbles = try arena.alloc(BubbleOut, self.bubbles.len);
		for (self.bubbles, 0..) |bubble, index| bubbles[index] = .{
			.id = bubble.id,
			.agent = bubble.agent,
			.kind = @tagName(bubble.kind),
			.text = bubble.text,
			.ts_ms = bubble.ts_ms,
		};

		const command_rows = try arena.alloc(CommandOut, self.fast_commands.len);
		for (self.fast_commands, 0..) |command, index| command_rows[index] = .{
			.id = command.id,
			.label = command.label,
			.phrases = command.phrases,
			.arg = @tagName(command.arg),
			.risky = command.risky,
		};

		const tools = try arena.alloc(ToolOut, self.tools.len);
		for (self.tools, 0..) |tool, index| tools[index] = .{
			.id = tool.id,
			.label = tool.label,
			.icon = tool.icon,
			.active = tool.active,
		};

		const out = Out{
			.running = self.running,
			.@"error" = self.serve_error,
			.listening = self.listening,
			.speaking = self.speaking,
			.thinking = self.thinking,
			.levels = self.levels,
			.ttsLevels = self.tts_levels,
			.transcript = self.transcript,
			.partial = self.partial,
			.agents = agents,
			.target = self.target,
			.strokes = strokes,
			.bubbles = bubbles,
			.confirm = if (self.confirm) |confirm| ConfirmOut{
				.id = confirm.id,
				.agent = confirm.agent,
				.action = confirm.action,
				.deadlineMs = confirm.deadline_ms,
			} else null,
			.autonomous = self.autonomous,
			.commands = command_rows,
			.tools = tools,
			.memory = self.memory,
		};
		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}

	fn applyState(self: *Lupa, value: json.Value) !void {
		var update = try parseUpdate(self.allocator, value);
		defer update.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);
		if (update.running) |flag| self.running = flag;
		if (update.listening) |flag| self.listening = flag;
		if (update.speaking) |flag| self.speaking = flag;
		if (update.thinking) |flag| self.thinking = flag;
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
		if (update.bubbles) |bubbles| {
			freeBubbles(self.allocator, self.bubbles);
			self.bubbles = bubbles;
			update.bubbles = null;
		}
		if (update.confirm_set) {
			if (self.confirm) |confirm| freeConfirm(self.allocator, confirm);
			self.confirm = update.confirm;
			update.confirm = null;
		}
		if (update.commands) |next_commands| {
			freeCommands(self.allocator, self.fast_commands);
			self.fast_commands = next_commands;
			update.commands = null;
		}
		if (update.tools) |tools| {
			freeTools(self.allocator, self.tools);
			self.tools = tools;
			update.tools = null;
		}
		if (update.memory) |memory| {
			freeMemory(self.allocator, self.memory);
			self.memory = memory;
			update.memory = null;
		}
		self.mutex.unlock(self.io);
		self.forwardCatalogue();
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
		self.stopServe();
		self.mutex.lockUncancelable(self.io);
		freeText(self.allocator, self.serve_bin);
		freeText(self.allocator, self.serve_log);
		freeText(self.allocator, self.serve_error);
		self.serve_bin = &.{};
		self.serve_log = &.{};
		self.serve_error = &.{};
		freeText(self.allocator, self.transcript);
		freeText(self.allocator, self.partial);
		freeAgents(self.allocator, self.agents);
		freeText(self.allocator, self.target.window);
		freeText(self.allocator, self.target.agent);
		freeStrokes(self.allocator, self.strokes);
		freeBubbles(self.allocator, self.bubbles);
		if (self.confirm) |confirm| freeConfirm(self.allocator, confirm);
		freeCommands(self.allocator, self.fast_commands);
		freeTools(self.allocator, self.tools);
		freeMemory(self.allocator, self.memory);
		self.transcript = &.{};
		self.partial = &.{};
		self.agents = &.{};
		self.target = .{};
		self.strokes = &.{};
		self.bubbles = &.{};
		self.confirm = null;
		self.fast_commands = &.{};
		self.tools = &.{};
		self.memory = .{};
		self.mutex.unlock(self.io);
		self.scratch.deinit();
	}
};

fn resolveServeBin(io: Io, allocator: Allocator) ![]u8 {
	if (proc.env(io, allocator, "LUPA_BIN")) |path| {
		if (path.len > 0) return allocator.dupe(u8, path);
	}
	const local = try std.fs.path.join(allocator, &.{ proc.home(io, allocator), ".local", "bin", "lupa" });
	if (proc.exists(io, local)) return local;
	allocator.free(local);
	const repo = proc.repo(io, allocator);
	const built = try std.fs.path.join(allocator, &.{ repo, "lupa", "target", "release", "lupa" });
	if (proc.exists(io, built)) return built;
	allocator.free(built);
	for ([_][]const u8{ "/usr/local/bin/lupa", "/usr/bin/lupa" }) |path| {
		if (proc.exists(io, path)) return allocator.dupe(u8, path);
	}
	return allocator.dupe(u8, "lupa");
}

fn defaultServeLog(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/lupa/serve.log", .{proc.cacheHome(io, allocator)});
}

fn memoryExportPath(io: Io, allocator: Allocator) ![]u8 {
	const offset = localtime.offsetMs(io, allocator) orelse 0;
	const date = try localtime.strftime(allocator, fmt.nowMs(io), offset, "%Y-%m-%d");
	defer allocator.free(date);
	return std.fmt.allocPrint(allocator, "{s}/Documents/lupa-memory-{s}.md", .{ proc.home(io, allocator), date });
}

fn actionField(field: json.Value) !void {
	switch (field) {
		.bool => |flag| if (!flag) return error.Invalid,
		.null => {},
		.object => |object| if (object.count() != 0) return error.Invalid,
		else => return error.Invalid,
	}
}

fn writeCommand(value: json.Value, writer: *Writer, export_path: ?[]const u8) !usize {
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

	if (json.field(value, "tool")) |field| {
		if (field != .object) return error.Invalid;
		const id = try requiredText(field, "id", max_id, false);
		const on = try boolValue(json.field(field, "on") orelse return error.Invalid);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"tool\":{\"id\":");
		try json.encodeText(writer, id);
		try writer.writeAll(",\"on\":");
		try writer.print("{}", .{on});
		try writer.writeByte('}');
		count += 1;
	}

	if (json.field(value, "ink")) |field| {
		if (field != .object) return error.Invalid;
		const points_field = json.field(field, "points") orelse return error.Invalid;
		if (points_field != .array) return error.Invalid;
		const items = points_field.array.items;
		if (items.len > max_ink_points) return error.Invalid;
		for (items) |item| _ = try parseInkPoint(item);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"ink\":{\"points\":[");
		for (items, 0..) |item, index| {
			if (index > 0) try writer.writeByte(',');
			const point = try parseInkPoint(item);
			try writer.print("[{d},{d}]", .{ point[0], point[1] });
		}
		try writer.writeAll("]}");
		count += 1;
	}

	if (json.field(value, "memory_forget")) |field| {
		const id = if (field == .object)
			try requiredInt(field, "id", 0, std.math.maxInt(i64))
		else
			try intValue(field, 0, std.math.maxInt(i64));
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"memory.forget\":{\"id\":");
		try writer.print("{d}", .{id});
		try writer.writeByte('}');
		count += 1;
	}

	if (json.field(value, "memory_forget_all")) |field| {
		try actionField(field);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"memory.forget_all\":{}");
		count += 1;
	}

	if (json.field(value, "memory_pause")) |field| {
		try actionField(field);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"memory.pause\":{}");
		count += 1;
	}

	if (json.field(value, "memory_resume")) |field| {
		try actionField(field);
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"memory.resume\":{}");
		count += 1;
	}

	if (json.field(value, "memory_export")) |field| {
		try actionField(field);
		const path = export_path orelse return error.Invalid;
		if (count > 0) try writer.writeByte(',');
		try writer.writeAll("\"memory.export\":{\"path\":");
		try json.encodeText(writer, path);
		try writer.writeByte('}');
		count += 1;
	}

	try writer.writeByte('}');
	return count;
}

fn parseInkPoint(value: json.Value) ![2]f64 {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len != 2) return error.Invalid;
	return .{ try finiteNumber(items[0]), try finiteNumber(items[1]) };
}

fn finiteNumber(value: json.Value) !f64 {
	return switch (value) {
		.integer => |integer| @floatFromInt(integer),
		.float => |float| {
			if (!std.math.isFinite(float)) return error.Invalid;
			return float;
		},
		else => error.Invalid,
	};
}

fn parseUpdate(allocator: Allocator, value: json.Value) !Update {
	if (value != .object) return error.Invalid;
	var update: Update = .{};
	errdefer update.deinit(allocator);

	if (try optBool(value, "running")) |flag| update.running = flag;
	if (try optBool(value, "listening")) |flag| update.listening = flag;
	if (try optBool(value, "speaking")) |flag| update.speaking = flag;
	if (try optBool(value, "thinking")) |flag| update.thinking = flag;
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
	if (json.field(value, "bubbles")) |field| update.bubbles = try parseBubbles(allocator, field);
	if (json.field(value, "confirm")) |field| {
		update.confirm_set = true;
		if (field != .null) update.confirm = try parseConfirm(allocator, field);
	}
	if (json.field(value, "commands")) |field| update.commands = try parseCommands(allocator, field);
	if (json.field(value, "tools")) |field| update.tools = try parseTools(allocator, field);
	if (json.field(value, "memory")) |field| update.memory = try parseMemory(allocator, field);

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
	if (try optString(value, "action", max_action)) |text| agent.action = std.meta.stringToEnum(AgentAction, text) orelse return error.Invalid;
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
	if (try optString(value, "by", max_kind)) |text| stroke.by = std.meta.stringToEnum(StrokeBy, text) orelse return error.Invalid;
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

fn parseTools(allocator: Allocator, value: json.Value) ![]Tool {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_tools) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(Tool, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |tool| freeTool(allocator, tool);
		allocator.free(list);
	}
	for (items) |item| {
		list[count] = try parseTool(allocator, item);
		count += 1;
	}
	return list;
}

fn parseTool(allocator: Allocator, value: json.Value) !Tool {
	if (value != .object) return error.Invalid;
	var tool: Tool = .{};
	errdefer freeTool(allocator, tool);

	tool.id = try dupeText(allocator, try requiredText(value, "id", max_id, false));
	tool.label = try dupeText(allocator, try requiredText(value, "label", max_label, true));
	tool.icon = try dupeText(allocator, try requiredText(value, "icon", max_icon, true));
	tool.active = try boolValue(json.field(value, "active") orelse return error.Invalid);
	return tool;
}

fn parseMemory(allocator: Allocator, value: json.Value) !Memory {
	if (value != .object) return error.Invalid;
	var memory: Memory = .{};
	errdefer freeMemory(allocator, memory);

	memory.count = try requiredInt(value, "count", 0, std.math.maxInt(i64));
	memory.paused = try boolValue(json.field(value, "paused") orelse return error.Invalid);
	memory.items = try parseMemoryItems(allocator, json.field(value, "items") orelse return error.Invalid);
	return memory;
}

fn parseMemoryItems(allocator: Allocator, value: json.Value) ![]MemoryItem {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_memory_items) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(MemoryItem, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |item| freeMemoryItem(allocator, item);
		allocator.free(list);
	}
	for (items) |item| {
		list[count] = try parseMemoryItem(allocator, item);
		count += 1;
	}
	return list;
}

fn parseMemoryItem(allocator: Allocator, value: json.Value) !MemoryItem {
	if (value != .object) return error.Invalid;
	var item: MemoryItem = .{};
	errdefer freeMemoryItem(allocator, item);

	item.id = try requiredInt(value, "id", 0, std.math.maxInt(i64));
	const kind = try requiredText(value, "kind", max_kind, false);
	item.kind = std.meta.stringToEnum(MemoryKind, kind) orelse return error.Invalid;
	item.text = try dupeText(allocator, try requiredText(value, "text", max_transcript, true));
	item.created = try requiredInt(value, "created", 0, std.math.maxInt(i64));
	return item;
}

fn parseBubbles(allocator: Allocator, value: json.Value) ![]Bubble {
	if (value != .array) return error.Invalid;
	const items = value.array.items;
	if (items.len > max_bubbles) return error.Invalid;
	if (items.len == 0) return &.{};

	const list = try allocator.alloc(Bubble, items.len);
	var count: usize = 0;
	errdefer {
		for (list[0..count]) |bubble| freeBubble(allocator, bubble);
		allocator.free(list);
	}
	for (items) |item| {
		if (item != .object) return error.Invalid;
		var bubble: Bubble = .{
			.id = 0,
			.agent = 0,
			.kind = .say,
			.text = &.{},
			.ts_ms = 0,
		};
		errdefer freeBubble(allocator, bubble);
		bubble.id = try requiredInt(item, "id", 0, std.math.maxInt(i64));
		bubble.agent = try requiredInt(item, "agent", 0, std.math.maxInt(i64));
		const kind = try requiredText(item, "kind", max_kind, false);
		bubble.kind = std.meta.stringToEnum(BubbleKind, kind) orelse return error.Invalid;
		bubble.text = try dupeText(allocator, try requiredText(item, "text", max_bubble_text, true));
		bubble.ts_ms = try requiredInt(item, "ts_ms", 0, std.math.maxInt(i64));
		list[count] = bubble;
		count += 1;
	}
	return list;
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

fn requiredInt(value: json.Value, key: []const u8, min: i64, max: i64) !i64 {
	return try optInt(value, key, min, max) orelse error.Invalid;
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
	return try intValue(field, min, max);
}

fn intValue(field: json.Value, min: i64, max: i64) !i64 {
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

fn freeBubble(allocator: Allocator, bubble: Bubble) void {
	freeText(allocator, bubble.text);
}

fn freeBubbles(allocator: Allocator, bubbles: []Bubble) void {
	for (bubbles) |bubble| freeBubble(allocator, bubble);
	if (bubbles.len > 0) allocator.free(bubbles);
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

fn freeCommands(allocator: Allocator, list: []Command) void {
	for (list) |command| freeCommand(allocator, command);
	if (list.len > 0) allocator.free(list);
}

fn freeTool(allocator: Allocator, tool: Tool) void {
	freeText(allocator, tool.id);
	freeText(allocator, tool.label);
	freeText(allocator, tool.icon);
}

fn freeTools(allocator: Allocator, tools: []Tool) void {
	for (tools) |tool| freeTool(allocator, tool);
	if (tools.len > 0) allocator.free(tools);
}

fn freeMemoryItem(allocator: Allocator, item: MemoryItem) void {
	freeText(allocator, item.text);
}

fn freeMemoryItems(allocator: Allocator, items: []MemoryItem) void {
	for (items) |item| freeMemoryItem(allocator, item);
	if (items.len > 0) allocator.free(items);
}

fn freeMemory(allocator: Allocator, memory: Memory) void {
	freeMemoryItems(allocator, memory.items);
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
		\\{"running":true,"listening":true,"speaking":false,"thinking":true,"levels":[0.1,0.2,0.3,0.4,0.5],"ttsLevels":[0.5,0.4,0.3,0.2,0.1],
		\\"transcript":"hello","partial":"hel","agents":[{"id":"a1","name":"Agent 1","color":2,"status":"working","window":"0x1","action":"click","cursor":{"x":10.5,"y":20,"visible":true}}],
		\\"target":{"window":"0x1","agent":"a1"},"strokes":[{"id":"s1","agent":"a1","points":[[1,2],[3,4]],"fading":true,"by":"user"},{"id":"s2","agent":"lupa","points":[[5,6]]}],
		\\"confirm":{"id":"c1","agent":"a1","action":"send mail","deadlineMs":123456},"autonomous":true,
		\\"commands":[{"id":"open","label":"Open","phrases":["open it"],"arg":"target","risky":true}],
		\\"tools":[{"id":"cursor","label":"Cursor","icon":"cursor","active":true}]}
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
	try std.testing.expect(json.flag(section, "thinking"));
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
	try std.testing.expectEqualStrings("click", json.textAt(agents[0], "action"));
	const cursor = json.field(agents[0], "cursor").?;
	try std.testing.expectEqual(@as(f64, 10.5), json.numberAt(cursor, "x"));
	try std.testing.expectEqual(@as(f64, 20), json.numberAt(cursor, "y"));
	try std.testing.expect(json.flag(cursor, "visible"));

	const target = json.field(section, "target").?;
	try std.testing.expectEqualStrings("0x1", json.textAt(target, "window"));
	try std.testing.expectEqualStrings("a1", json.textAt(target, "agent"));

	const strokes = json.listAt(section, "strokes");
	try std.testing.expectEqual(@as(usize, 2), strokes.len);
	const points = json.listAt(strokes[0], "points");
	try std.testing.expectEqual(@as(usize, 2), points.len);
	try std.testing.expectEqual(@as(f64, 1), json.number(points[0].array.items[0]));
	try std.testing.expectEqual(@as(f64, 4), json.number(points[1].array.items[1]));
	try std.testing.expect(json.flag(strokes[0], "fading"));
	try std.testing.expectEqualStrings("user", json.textAt(strokes[0], "by"));
	try std.testing.expectEqualStrings("lupa", json.textAt(strokes[1], "by"));

	const confirm = json.field(section, "confirm").?;
	try std.testing.expectEqualStrings("c1", json.textAt(confirm, "id"));
	try std.testing.expectEqualStrings("send mail", json.textAt(confirm, "action"));
	try std.testing.expectEqual(@as(i64, 123456), json.field(confirm, "deadlineMs").?.integer);

	const listed = json.listAt(section, "commands");
	try std.testing.expectEqual(@as(usize, 1), listed.len);
	try std.testing.expectEqualStrings("Open", json.textAt(listed[0], "label"));
	try std.testing.expectEqualStrings("open it", json.listAt(listed[0], "phrases")[0].string);
	try std.testing.expectEqualStrings("target", json.textAt(listed[0], "arg"));
	try std.testing.expect(json.flag(listed[0], "risky"));

	const tools = json.listAt(section, "tools");
	try std.testing.expectEqual(@as(usize, 1), tools.len);
	try std.testing.expectEqualStrings("cursor", json.textAt(tools[0], "id"));
	try std.testing.expectEqualStrings("Cursor", json.textAt(tools[0], "label"));
	try std.testing.expectEqualStrings("cursor", json.textAt(tools[0], "icon"));
	try std.testing.expect(json.flag(tools[0], "active"));

	const cleared_tools = try json.parse(a, "{\"tools\":[]}");
	_ = try lupa.call("state", cleared_tools.value, a);
	const after_clear = json.field((try json.parse(a, try hub.snapshot(a))).value, "lupa").?;
	try std.testing.expectEqual(@as(usize, 0), json.listAt(after_clear, "tools").len);
}

test "memory state parses empty, unicode, 50 items and keeps last when missing" {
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

	const empty = try json.parse(a, "{\"memory\":{\"count\":0,\"paused\":false,\"items\":[]}}");
	_ = try lupa.call("state", empty.value, a);
	var body = try hub.snapshot(a);
	var memory = json.field(json.field((try json.parse(a, body)).value, "lupa").?, "memory").?;
	try std.testing.expectEqual(@as(i64, 0), json.field(memory, "count").?.integer);
	try std.testing.expect(!json.flag(memory, "paused"));
	try std.testing.expectEqual(@as(usize, 0), json.listAt(memory, "items").len);

	const unicode = try json.parse(a, "{\"memory\":{\"count\":1,\"paused\":true,\"items\":[{\"id\":7,\"kind\":\"preference\",\"text\":\"Prefers café — 日本語\",\"created\":1797530000}]}}");
	_ = try lupa.call("state", unicode.value, a);
	body = try hub.snapshot(a);
	memory = json.field(json.field((try json.parse(a, body)).value, "lupa").?, "memory").?;
	try std.testing.expectEqual(@as(i64, 1), json.field(memory, "count").?.integer);
	try std.testing.expect(json.flag(memory, "paused"));
	var items = json.listAt(memory, "items");
	try std.testing.expectEqual(@as(usize, 1), items.len);
	try std.testing.expectEqual(@as(i64, 7), json.field(items[0], "id").?.integer);
	try std.testing.expectEqualStrings("preference", json.textAt(items[0], "kind"));
	try std.testing.expectEqualStrings("Prefers café — 日本語", json.textAt(items[0], "text"));
	try std.testing.expectEqual(@as(i64, 1797530000), json.field(items[0], "created").?.integer);

	const missing = try json.parse(a, "{\"transcript\":\"no memory here\"}");
	_ = try lupa.call("state", missing.value, a);
	body = try hub.snapshot(a);
	memory = json.field(json.field((try json.parse(a, body)).value, "lupa").?, "memory").?;
	try std.testing.expectEqual(@as(i64, 1), json.field(memory, "count").?.integer);
	try std.testing.expectEqual(@as(usize, 1), json.listAt(memory, "items").len);

	var writer: Writer.Allocating = .init(a);
	try writer.writer.writeAll("{\"memory\":{\"count\":50,\"paused\":false,\"items\":[");
	for (0..max_memory_items) |index| {
		if (index > 0) try writer.writer.writeByte(',');
		const kind = if (index % 3 == 0) "fact" else if (index % 3 == 1) "preference" else "note";
		try writer.writer.print("{{\"id\":{d},\"kind\":\"{s}\",\"text\":\"note {d}\",\"created\":{d}}}", .{ index + 1, kind, index, 1797530000 + index });
	}
	try writer.writer.writeAll("]}}");
	_ = try lupa.call("state", (try json.parse(a, writer.written())).value, a);
	body = try hub.snapshot(a);
	memory = json.field(json.field((try json.parse(a, body)).value, "lupa").?, "memory").?;
	try std.testing.expectEqual(@as(i64, 50), json.field(memory, "count").?.integer);
	items = json.listAt(memory, "items");
	try std.testing.expectEqual(@as(usize, max_memory_items), items.len);
	try std.testing.expectEqual(@as(i64, 1), json.field(items[0], "id").?.integer);
	try std.testing.expectEqualStrings("fact", json.textAt(items[0], "kind"));
	try std.testing.expectEqualStrings("note 0", json.textAt(items[0], "text"));
	try std.testing.expectEqual(@as(i64, 50), json.field(items[49], "id").?.integer);
	try std.testing.expectEqualStrings("preference", json.textAt(items[49], "kind"));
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
	var listed = json.listAt(json.field((try json.parse(a, body)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 2), listed.len);
	try std.testing.expectEqualStrings("click", json.textAt(listed[0], "id"));
	try std.testing.expectEqualStrings("target", json.textAt(listed[0], "arg"));
	try std.testing.expectEqualStrings("type", json.textAt(listed[1], "id"));
	try std.testing.expectEqualStrings("none", json.textAt(listed[1], "arg"));
	try std.testing.expect(!json.flag(listed[1], "risky"));

	const invalid = try json.parse(a, "{\"commands\":[{\"id\":\"bad\",\"arg\":\"bogus\"}]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", invalid.value, a));
	const unchanged = try hub.snapshot(a);
	listed = json.listAt(json.field((try json.parse(a, unchanged)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 2), listed.len);

	const cleared = try json.parse(a, "{\"commands\":[]}");
	_ = try lupa.call("state", cleared.value, a);
	const empty = try hub.snapshot(a);
	listed = json.listAt(json.field((try json.parse(a, empty)).value, "lupa").?, "commands");
	try std.testing.expectEqual(@as(usize, 0), listed.len);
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

	var tools_writer: Writer.Allocating = .init(a);
	try tools_writer.writer.writeAll("{\"tools\":[");
	for (0..max_tools + 1) |index| {
		if (index > 0) try tools_writer.writer.writeByte(',');
		try tools_writer.writer.print("{{\"id\":\"t{d}\",\"label\":\"T\",\"icon\":\"i\",\"active\":true}}", .{index});
	}
	try tools_writer.writer.writeAll("]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, tools_writer.written())).value, a));

	const long_icon = try a.alloc(u8, max_icon + 1);
	@memset(long_icon, 'i');
	const long_icon_body = try std.fmt.allocPrint(a, "{{\"tools\":[{{\"id\":\"t\",\"label\":\"T\",\"icon\":\"{s}\",\"active\":true}}]}}", .{long_icon});
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, long_icon_body)).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"tools\":[{\"id\":\"t\",\"label\":\"T\",\"icon\":\"i\",\"active\":\"yes\"}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"tools\":[{\"id\":\"t\",\"label\":\"T\",\"icon\":\"i\"}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"tools\":[{\"label\":\"T\",\"icon\":\"i\",\"active\":true}]}")).value, a));

	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"levels\":[0,0,0,0,0,0]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"thinking\":\"yes\"}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"memory\":{\"count\":1,\"paused\":false}}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"memory\":{\"count\":1,\"paused\":false,\"items\":[{\"id\":1,\"kind\":\"episode\",\"text\":\"x\",\"created\":1}]}}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"memory\":{\"count\":1,\"paused\":false,\"items\":[{\"id\":1,\"kind\":\"fact\",\"text\":\"x\"}]}}")).value, a));

	var memory_writer: Writer.Allocating = .init(a);
	try memory_writer.writer.writeAll("{\"memory\":{\"count\":51,\"paused\":false,\"items\":[");
	for (0..max_memory_items + 1) |index| {
		if (index > 0) try memory_writer.writer.writeByte(',');
		try memory_writer.writer.print("{{\"id\":{d},\"kind\":\"fact\",\"text\":\"x\",\"created\":1}}", .{index + 1});
	}
	try memory_writer.writer.writeAll("]}}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, memory_writer.written())).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"agents\":[{\"id\":\"a1\",\"color\":6}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"agents\":[{\"id\":\"a1\",\"action\":\"jump\"}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"transcript\":\"changed\",\"levels\":[0,0,0,0,0,0]}")).value, a));

	var points: Writer.Allocating = .init(a);
	try points.writer.writeAll("{\"strokes\":[{\"id\":\"s\",\"points\":[");
	for (0..max_points + 1) |index| {
		if (index > 0) try points.writer.writeByte(',');
		try points.writer.writeAll("[0,0]");
	}
	try points.writer.writeAll("]}]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, points.written())).value, a));

	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"strokes\":[{\"id\":\"s\",\"points\":[[0,0]],\"by\":\"other\"}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"id\":\"a1\",\"x\":2000000,\"y\":0}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"id\":\"a1\",\"x\":\"bad\",\"y\":0}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("cursor", (try json.parse(a, "{\"cursors\":[{\"id\":\"a1\",\"x\":1,\"y\":2},{\"id\":\"a2\",\"x\":0}]}")).value, a));

	const body = try hub.snapshot(a);
	const section = json.field((try json.parse(a, body)).value, "lupa").?;
	try std.testing.expectEqualStrings("keep", json.textAt(section, "transcript"));
	const agent = json.listAt(section, "agents")[0];
	try std.testing.expectEqualStrings("idle", json.textAt(agent, "action"));
	try std.testing.expectEqual(@as(f64, 1), json.numberAt(json.field(agent, "cursor").?, "x"));
	try std.testing.expectEqual(@as(f64, 2), json.numberAt(json.field(agent, "cursor").?, "y"));
}

const CatalogProbe = struct {
	pub const commands = [_]catalog.Command(CatalogProbe){
		.{ .spec = .{ .name = "ping", .summary = "Probe command", .args = &.{}, .safety = .safe }, .run = run },
	};

	fn run(_: *CatalogProbe, _: json.Value) void {}

	pub fn render(_: *CatalogProbe, writer: *Writer) !void {
		try writer.writeAll("{}");
	}
};

test "catalogue forwards on app state once and again when providers change" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = allocator, .io = io };
	defer {
		hub.providers.deinit(allocator);
		if (hub.last_body) |body| allocator.free(body);
		allocator.free(hub.last_spans);
	}

	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-catalog-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};

	var server = try sock.Server.init(path);

	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.cmd_path = path,
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const state = try json.parse(a, "{\"running\":true}");
	_ = try lupa.call("state", state.value, a);

	const line = try readCatalogLine(&server, a);
	const root = try json.parse(a, line);
	const list = json.listAt(root.value, "catalog");
	try std.testing.expectEqual(@as(usize, 14), list.len);
	try std.testing.expect(std.mem.indexOf(u8, line, "\"name\":\"lupa.send\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, line, "\"safety\":\"confirm\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, line, "\"name\":\"lupa.state\"") == null);
	try std.testing.expect(std.mem.indexOf(u8, line, "\"name\":\"lupa.cursor\"") == null);

	const version = hub.commandsVersion();
	_ = try lupa.call("state", state.value, a);
	var fds = [_]std.os.linux.pollfd{.{ .fd = server.fd, .events = std.os.linux.POLL.IN, .revents = 0 }};
	try std.testing.expectEqual(@as(i32, 0), std.os.linux.poll(&fds, 1, 20));

	var probe: CatalogProbe = .{};
	try hub.add(hubmod.Provider.of(CatalogProbe, "probe", &probe));
	try std.testing.expect(hub.commandsVersion() != version);
	_ = try lupa.call("state", state.value, a);
	const next_line = try readCatalogLine(&server, a);
	const next_root = try json.parse(a, next_line);
	const next_list = json.listAt(next_root.value, "catalog");
	try std.testing.expectEqual(@as(usize, 15), next_list.len);
	try std.testing.expect(std.mem.indexOf(u8, next_line, "\"name\":\"probe.ping\"") != null);

	server.close();
	try std.Io.Dir.cwd().deleteFile(io, path);
}

fn readCatalogLine(server: *sock.Server, allocator: Allocator) ![]const u8 {
	const fd = try server.accept();
	const buffer = try allocator.alloc(u8, 1 << 16);
	var connection: sock.Connection = .{ .fd = fd, .buffer = buffer };
	defer connection.close();
	return allocator.dupe(u8, (try connection.readLine()) orelse return error.NoLine);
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

	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-cmd-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};
	lupa.cmd_path = path;

	var server = try sock.Server.init(path);
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const export_path = try memoryExportPath(io, a);
	var export_expected: Writer.Allocating = .init(a);
	try export_expected.writer.writeAll("{\"memory.export\":{\"path\":");
	try json.encodeText(&export_expected.writer, export_path);
	try export_expected.writer.writeAll("}}");

	const cases = [_]struct { input: []const u8, expected: []const u8 }{
		.{ .input = "{\"send\":\"hi \\\"there\\\"\"}", .expected = "{\"send\":\"hi \\\"there\\\"\"}" },
		.{ .input = "{\"listen\":true}", .expected = "{\"listen\":true}" },
		.{ .input = "{\"confirm\":{\"id\":\"c1\",\"yes\":false}}", .expected = "{\"confirm\":{\"id\":\"c1\",\"yes\":false}}" },
		.{ .input = "{\"autonomy\":false}", .expected = "{\"autonomy\":false}" },
		.{ .input = "{\"stop\":true}", .expected = "{\"stop\":true}" },
		.{ .input = "{\"kill\":true}", .expected = "{\"kill\":true}" },
		.{ .input = "{\"invoke\":\"open\"}", .expected = "{\"invoke\":\"open\"}" },
		.{ .input = "{\"tool\":{\"id\":\"cursor\",\"on\":true}}", .expected = "{\"tool\":{\"id\":\"cursor\",\"on\":true}}" },
		.{ .input = "{\"ink\":{\"points\":[[1.5,-2],[3,4]]}}", .expected = "{\"ink\":{\"points\":[[1.5,-2],[3,4]]}}" },
		.{ .input = "{\"memory_forget\":17}", .expected = "{\"memory.forget\":{\"id\":17}}" },
		.{ .input = "{\"memory_forget\":{\"id\":18}}", .expected = "{\"memory.forget\":{\"id\":18}}" },
		.{ .input = "{\"memory_forget_all\":{}}", .expected = "{\"memory.forget_all\":{}}" },
		.{ .input = "{\"memory_pause\":true}", .expected = "{\"memory.pause\":{}}" },
		.{ .input = "{\"memory_resume\":{}}", .expected = "{\"memory.resume\":{}}" },
		.{ .input = "{\"memory_export\":{}}", .expected = export_expected.written() },
	};
	for (cases) |case| {
		catalog.dispatchCommand(Lupa, &lupa, Lupa.commands, (try json.parse(a, case.input)).value);
		const fd = try server.accept();
		var read_buffer: [1024]u8 = undefined;
		var connection: sock.Connection = .{ .fd = fd, .buffer = &read_buffer };
		defer connection.close();
		const line = (try connection.readLine()) orelse return error.NoLine;
		try std.testing.expectEqualStrings(case.expected, line);
	}

	server.close();
	try std.Io.Dir.cwd().deleteFile(io, path);

	const running = try json.parse(a, "{\"running\":true}");
	_ = try lupa.call("state", running.value, a);
	catalog.dispatchCommand(Lupa, &lupa, Lupa.commands, (try json.parse(a, "{\"send\":\"lost\"}")).value);
	try std.testing.expect(!lupa.running);

	const body = try hub.snapshot(a);
	const section = json.field((try json.parse(a, body)).value, "lupa").?;
	try std.testing.expect(!json.flag(section, "running"));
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

	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-lupa-call-ui-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(io, path) catch {};
	lupa.cmd_path = path;

	var server = try sock.Server.init(path);
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const export_path = try memoryExportPath(io, a);
	var export_expected: Writer.Allocating = .init(a);
	try export_expected.writer.writeAll("{\"memory.export\":{\"path\":");
	try json.encodeText(&export_expected.writer, export_path);
	try export_expected.writer.writeAll("}}");

	const cases = [_]struct { method: []const u8, args: []const u8, expected: []const u8 }{
		.{ .method = "listen", .args = "true", .expected = "{\"listen\":true}" },
		.{ .method = "listen", .args = "\"toggle\"", .expected = "{\"listen\":\"toggle\"}" },
		.{ .method = "send", .args = "\"hello\"", .expected = "{\"send\":\"hello\"}" },
		.{ .method = "confirm", .args = "{\"id\":\"c1\",\"yes\":true}", .expected = "{\"confirm\":{\"id\":\"c1\",\"yes\":true}}" },
		.{ .method = "autonomy", .args = "true", .expected = "{\"autonomy\":true}" },
		.{ .method = "stop", .args = "true", .expected = "{\"stop\":true}" },
		.{ .method = "kill", .args = "true", .expected = "{\"kill\":true}" },
		.{ .method = "invoke", .args = "\"open\"", .expected = "{\"invoke\":\"open\"}" },
		.{ .method = "tool", .args = "{\"id\":\"cursor\",\"on\":false}", .expected = "{\"tool\":{\"id\":\"cursor\",\"on\":false}}" },
		.{ .method = "ink", .args = "{\"points\":[[0.5,1.25]]}", .expected = "{\"ink\":{\"points\":[[0.5,1.25]]}}" },
		.{ .method = "memory_forget", .args = "17", .expected = "{\"memory.forget\":{\"id\":17}}" },
		.{ .method = "memory_forget_all", .args = "true", .expected = "{\"memory.forget_all\":{}}" },
		.{ .method = "memory_pause", .args = "{}", .expected = "{\"memory.pause\":{}}" },
		.{ .method = "memory_resume", .args = "true", .expected = "{\"memory.resume\":{}}" },
		.{ .method = "memory_export", .args = "{}", .expected = export_expected.written() },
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
	try std.testing.expectError(error.Invalid, lupa.call("tool", (try json.parse(a, "{\"id\":\"cursor\"}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("tool", (try json.parse(a, "{\"id\":\"cursor\",\"on\":\"yes\"}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("ink", (try json.parse(a, "{\"points\":[[1]]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("ink", (try json.parse(a, "{\"points\":[[1e400,0]]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("memory_forget", json.Value{ .integer = -1 }, a));
	try std.testing.expectError(error.Invalid, lupa.call("memory_forget", json.Value{ .string = "bad" }, a));
	try std.testing.expectError(error.Invalid, lupa.call("memory_forget_all", json.Value{ .bool = false }, a));
	try std.testing.expectError(error.Invalid, lupa.call("memory_export", (try json.parse(a, "{\"path\":\"/tmp/x\"}")).value, a));

	var ink_writer: Writer.Allocating = .init(a);
	try ink_writer.writer.writeAll("{\"points\":[");
	for (0..max_ink_points + 1) |index| {
		if (index > 0) try ink_writer.writer.writeByte(',');
		try ink_writer.writer.writeAll("[0,0]");
	}
	try ink_writer.writer.writeAll("]}");
	try std.testing.expectError(error.Invalid, lupa.call("ink", (try json.parse(a, ink_writer.written())).value, a));

	server.close();
}

fn countLinesStarting(io: Io, allocator: Allocator, path: []const u8, prefix: []const u8) usize {
	const body = proc.readFileOr(io, allocator, path);
	defer if (body.len > 0) allocator.free(body);
	var count: usize = 0;
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		if (std.mem.startsWith(u8, line, prefix)) count += 1;
	}
	return count;
}

test "supervisor starts a fake lupa, restarts after a crash and stops" {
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
	const dir = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}", .{tmp.sub_path});
	defer allocator.free(dir);
	const script_path = try std.fmt.allocPrint(allocator, "{s}/lupa-fake", .{dir});
	defer allocator.free(script_path);
	const runs_path = try std.fmt.allocPrint(allocator, "{s}/runs", .{dir});
	defer allocator.free(runs_path);
	const log_path = try std.fmt.allocPrint(allocator, "{s}/serve.log", .{dir});

	const script = try std.fmt.allocPrint(allocator,
		\\#!/bin/sh
		\\f="{s}"
		\\n=0
		\\[ -f "$f" ] && n=$(wc -l < "$f")
		\\n=$((n + 1))
		\\echo "run $$" >> "$f"
		\\if [ "$n" -lt 2 ]; then
		\\  sleep 0.05
		\\  exit 1
		\\fi
		\\trap 'echo "stop $$" >> "$f"; exit 0' TERM INT
		\\while :; do sleep 0.05; done
	, .{runs_path});
	defer allocator.free(script);
	const file = try tmp.dir.createFile(io, "lupa-fake", .{ .truncate = true, .permissions = @enumFromInt(0o755) });
	try file.writeStreamingAll(io, script);
	file.close(io);

	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.serve_bin = try allocator.dupe(u8, script_path),
		.serve_log = log_path,
	};
	defer lupa.close();
	try hub.add(lupa.provider());

	try lupa.startServe();
	var waited: usize = 0;
	while ((countLinesStarting(io, allocator, runs_path, "run ") < 2 or !lupa.running) and waited < 400) : (waited += 1) sleep.ms(10);
	try std.testing.expect(countLinesStarting(io, allocator, runs_path, "run ") >= 2);
	try std.testing.expect(lupa.running);

	lupa.stopServe();
	try std.testing.expect(!lupa.running);
	waited = 0;
	while (countLinesStarting(io, allocator, runs_path, "stop ") == 0 and waited < 200) : (waited += 1) sleep.ms(10);
	try std.testing.expect(countLinesStarting(io, allocator, runs_path, "stop ") >= 1);
}

test "supervisor publishes the spawn error" {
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
	const log_path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/serve.log", .{tmp.sub_path});
	var lupa: Lupa = .{
		.allocator = allocator,
		.io = io,
		.hub = &hub,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.serve_bin = try allocator.dupe(u8, "/nonexistent/lupa-binary"),
		.serve_log = log_path,
	};
	defer lupa.close();
	try hub.add(lupa.provider());
	try lupa.startServe();
	var waited: usize = 0;
	while (waited < 200) : (waited += 1) {
		lupa.mutex.lockUncancelable(io);
		const failed = lupa.serve_error.len > 0;
		lupa.mutex.unlock(io);
		if (failed) break;
		sleep.ms(10);
	}
	lupa.mutex.lockUncancelable(io);
	try std.testing.expect(lupa.serve_error.len > 0);
	lupa.mutex.unlock(io);
	lupa.stopServe();
}

test "bubbles merge, keep until cleared and validate caps" {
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

	const first = try json.parse(a, "{\"bubbles\":[{\"id\":17,\"agent\":1,\"kind\":\"say\",\"text\":\"Reviewing the latest designs with Alex.\",\"ts_ms\":1797530000000},{\"id\":18,\"agent\":0,\"kind\":\"status\",\"text\":\"listening\",\"ts_ms\":1797530001000}]}");
	_ = try lupa.call("state", first.value, a);

	const omitted = try json.parse(a, "{\"transcript\":\"kept\"}");
	_ = try lupa.call("state", omitted.value, a);

	const body = try hub.snapshot(a);
	var section = json.field((try json.parse(a, body)).value, "lupa").?;
	var bubbles = json.listAt(section, "bubbles");
	try std.testing.expectEqual(@as(usize, 2), bubbles.len);
	try std.testing.expectEqual(@as(i64, 17), json.field(bubbles[0], "id").?.integer);
	try std.testing.expectEqual(@as(i64, 1), json.field(bubbles[0], "agent").?.integer);
	try std.testing.expectEqualStrings("say", json.textAt(bubbles[0], "kind"));
	try std.testing.expectEqualStrings("Reviewing the latest designs with Alex.", json.textAt(bubbles[0], "text"));
	try std.testing.expectEqual(@as(i64, 1797530000000), json.field(bubbles[0], "ts_ms").?.integer);
	try std.testing.expectEqualStrings("status", json.textAt(bubbles[1], "kind"));
	try std.testing.expectEqual(@as(i64, 0), json.field(bubbles[1], "agent").?.integer);

	var many: Writer.Allocating = .init(a);
	try many.writer.writeAll("{\"bubbles\":[");
	for (0..max_bubbles + 1) |index| {
		if (index > 0) try many.writer.writeByte(',');
		try many.writer.print("{{\"id\":{d},\"agent\":0,\"kind\":\"say\",\"text\":\"a\",\"ts_ms\":1}}", .{index});
	}
	try many.writer.writeAll("]}");
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, many.written())).value, a));

	const long = try a.alloc(u8, max_bubble_text + 1);
	@memset(long, 'a');
	const long_body = try std.fmt.allocPrint(a, "{{\"bubbles\":[{{\"id\":1,\"agent\":0,\"kind\":\"say\",\"text\":\"{s}\",\"ts_ms\":1}}]}}", .{long});
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, long_body)).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"bubbles\":[{\"id\":1,\"agent\":0,\"kind\":\"other\",\"text\":\"a\",\"ts_ms\":1}]}")).value, a));
	try std.testing.expectError(error.Invalid, lupa.call("state", (try json.parse(a, "{\"bubbles\":[{\"id\":1,\"agent\":0,\"kind\":\"say\",\"text\":\"a\"}]}")).value, a));

	section = json.field((try json.parse(a, try hub.snapshot(a))).value, "lupa").?;
	bubbles = json.listAt(section, "bubbles");
	try std.testing.expectEqual(@as(usize, 2), bubbles.len);

	const cleared = try json.parse(a, "{\"bubbles\":[]}");
	_ = try lupa.call("state", cleared.value, a);
	section = json.field((try json.parse(a, try hub.snapshot(a))).value, "lupa").?;
	bubbles = json.listAt(section, "bubbles");
	try std.testing.expectEqual(@as(usize, 0), bubbles.len);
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

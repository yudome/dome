const std = @import("std");
const ipc = @import("ipc.zig");
const fmt = @import("../lib/text/fmt.zig");
const sleep = @import("../lib/sys/sleep.zig");
const json = @import("../lib/text/json.zig");
const catalog = @import("catalog.zig");

/// Snapshots are full renders, so a burst of provider events only needs one of them: the last
/// one wins. Everything queued behind a render collapses into the next pass.
const publish_gap_ms: i64 = 16;
const trim_after_ms: i64 = 30_000;

extern fn malloc_trim(padding: usize) c_int;

pub const Io = std.Io;
pub const Allocator = std.mem.Allocator;
pub const Writer = std.Io.Writer;

pub const Notify = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, app: []const u8, summary: []const u8, body: []const u8, timeout: i32) void,
};

pub const Idle = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque) void,
};

pub const Provider = struct {
	key: []const u8,
	ctx: *anyopaque,
	render: *const fn (ctx: *anyopaque, writer: *Writer) anyerror!void,
	command: ?*const fn (ctx: *anyopaque, value: json.Value) void = null,
	call: ?*const fn (ctx: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 = null,
	catalog_commands: []const catalog.Spec = &.{},
	catalog_calls: []const catalog.Spec = &.{},

	/// Builds the vtable from `T`'s `render`, and its `commands` and `calls` tables when it has them.
	pub fn of(comptime T: type, key: []const u8, self: *T) Provider {
		const has_commands = @hasDecl(T, "commands");
		const has_calls = @hasDecl(T, "calls");
		if (@hasDecl(T, "onCommand")) @compileError("declare a commands table instead of onCommand");
		if (!has_calls and @hasDecl(T, "call")) @compileError("declare a calls table instead of call");
		const Thunks = struct {
			fn render(ctx: *anyopaque, writer: *Writer) anyerror!void {
				return T.render(@ptrCast(@alignCast(ctx)), writer);
			}
			fn commandTable(ctx: *anyopaque, value: json.Value) void {
				const me: *T = @ptrCast(@alignCast(ctx));
				catalog.dispatchCommand(T, me, T.commands, value);
			}
			fn callTable(ctx: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
				const me: *T = @ptrCast(@alignCast(ctx));
				return catalog.dispatchCall(T, me, T.calls, method, args, allocator);
			}
			fn callMethod(ctx: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
				const me: *T = @ptrCast(@alignCast(ctx));
				return T.call(me, method, args, allocator);
			}
		};
		const command_ptr = if (has_commands) Thunks.commandTable else null;
		const call_ptr = if (has_calls) blk: {
			if (@hasDecl(T, "use_call") and T.use_call) break :blk Thunks.callMethod;
			break :blk Thunks.callTable;
		} else null;
		return .{
			.key = key,
			.ctx = self,
			.render = Thunks.render,
			.command = command_ptr,
			.call = call_ptr,
			.catalog_commands = if (has_commands) catalog.specsOf(T.commands) else if (@hasDecl(T, "command_specs")) T.command_specs else &.{},
			.catalog_calls = if (has_calls) catalog.specsOf(T.calls) else if (@hasDecl(T, "call_specs")) T.call_specs else &.{},
		};
	}
};

const Span = struct { start: usize, end: usize };

pub const Hub = struct {
	allocator: Allocator,
	io: Io,
	providers: std.ArrayList(Provider) = .empty,
	revision: std.atomic.Value(u64) = .init(0),
	commands_version: std.atomic.Value(u64) = .init(0),
	ipc: ?*ipc.Ipc = null,
	publish_mutex: std.Io.Mutex = .init,
	gap_mutex: std.Io.Mutex = .init,
	dirty: std.atomic.Value(bool) = .init(false),
	last_publish_ms: std.atomic.Value(i64) = .init(0),
	work_ms: std.atomic.Value(i64) = .init(0),
	trimmed: std.atomic.Value(bool) = .init(true),
	idle: ?Idle = null,
	last_body: std.ArrayList(u8) = .empty,
	scratch: std.ArrayList(u8) = .empty,
	last_spans: []Span = &.{},
	scratch_spans: []Span = &.{},

	pub fn deinit(self: *Hub) void {
		self.providers.deinit(self.allocator);
		self.last_body.deinit(self.allocator);
		self.scratch.deinit(self.allocator);
		self.allocator.free(self.last_spans);
		self.allocator.free(self.scratch_spans);
	}

	pub fn add(self: *Hub, provider: Provider) !void {
		try self.providers.append(self.allocator, provider);
		_ = self.commands_version.fetchAdd(1, .monotonic);
	}

	pub fn commands(self: *Hub, allocator: Allocator) ![]u8 {
		return catalog.buildJson(self.providers.items, allocator);
	}

	pub fn visibleCommands(self: *Hub, allocator: Allocator) ![]u8 {
		return catalog.buildVisibleJson(self.providers.items, allocator);
	}

	pub fn commandsVersion(self: *Hub) u64 {
		return self.commands_version.load(.monotonic);
	}

	fn find(self: *Hub, key: []const u8) ?Provider {
		for (self.providers.items) |provider| if (std.mem.eql(u8, provider.key, key)) return provider;
		return null;
	}

	pub fn noteWork(self: *Hub) void {
		self.noteWorkAt(fmt.nowMs(self.io));
	}

	fn noteWorkAt(self: *Hub, now: i64) void {
		self.work_ms.store(now, .monotonic);
		self.trimmed.store(false, .release);
	}

	fn trimDue(self: *Hub, now: i64) bool {
		if (self.trimmed.load(.acquire)) return false;
		if (now - self.work_ms.load(.monotonic) < trim_after_ms) return false;
		return !self.trimmed.swap(true, .acq_rel);
	}

	pub fn trimIfIdle(self: *Hub) bool {
		if (!self.trimDue(fmt.nowMs(self.io))) return false;
		_ = malloc_trim(0);
		if (self.idle) |hook| hook.run(hook.ctx);
		return true;
	}

	/// Hands each `{key: body}` field of a command to the provider with that key.
	pub fn command(self: *Hub, value: json.Value) void {
		self.noteWork();
		if (value != .object) return;
		var it = value.object.iterator();
		while (it.next()) |entry| {
			const provider = self.find(entry.key_ptr.*) orelse continue;
			if (provider.command) |run| run(provider.ctx, entry.value_ptr.*);
		}
	}

	/// Null when `target` answers `method` as a command; the caller then sends `asCommand`.
	pub fn call(self: *Hub, target: []const u8, method: []const u8, args: json.Value, allocator: Allocator) !?[]u8 {
		self.noteWork();
		const provider = self.find(target) orelse return null;
		const run = provider.call orelse return null;
		if (!listed(provider.catalog_calls, method) and listed(provider.catalog_commands, method)) return null;
		return try run(provider.ctx, method, args, allocator);
	}

	pub fn spec(self: *Hub, target: []const u8, method: []const u8) ?catalog.Spec {
		const provider = self.find(target) orelse return null;
		for ([_][]const catalog.Spec{ provider.catalog_calls, provider.catalog_commands }) |specs| {
			for (specs) |item| if (std.mem.eql(u8, item.name, method)) return item;
		}
		return null;
	}

	fn listed(specs: []const catalog.Spec, method: []const u8) bool {
		for (specs) |item| if (std.mem.eql(u8, item.name, method)) return true;
		return false;
	}

	pub fn asCommand(target: []const u8, method: []const u8, args: json.Value, allocator: Allocator) !json.Value {
		var inner: std.json.ObjectMap = .empty;
		try inner.put(allocator, method, args);
		var outer: std.json.ObjectMap = .empty;
		try outer.put(allocator, target, if (args == .object and args.object.contains(method)) args else .{ .object = inner });
		return .{ .object = outer };
	}

	pub fn snapshot(self: *Hub, allocator: Allocator) ![]u8 {
		var out: Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try self.render(&out.writer, null);
		return out.toOwnedSlice();
	}

	fn render(self: *Hub, writer: *Writer, spans: ?[]Span) !void {
		const rev = self.revision.load(.monotonic);
		try writer.print("{{\"rev\":{d},\"ts\":{d}", .{ rev, fmt.nowMs(self.io) });

		for (self.providers.items, 0..) |provider, index| {
			try writer.print(",\"{s}\":", .{provider.key});
			const start = writer.end;
			provider.render(provider.ctx, writer) catch try writer.writeAll("{}");
			if (spans) |list| list[index] = .{ .start = start, .end = writer.end };
		}

		try writer.writeAll("}");
	}

	pub fn snapshots(self: *Hub) ipc.Snapshots {
		return .{ .ctx = self, .base = baseThunk, .sync = syncThunk };
	}

	fn baseThunk(ctx: *anyopaque, allocator: Allocator) anyerror![]u8 {
		const self: *Hub = @ptrCast(@alignCast(ctx));
		return self.base(allocator);
	}

	fn syncThunk(ctx: *anyopaque, allocator: Allocator) anyerror![]u8 {
		const self: *Hub = @ptrCast(@alignCast(ctx));
		return self.syncSnapshot(allocator);
	}

	pub fn base(self: *Hub, allocator: Allocator) ![]u8 {
		self.noteWork();
		self.publish_mutex.lockUncancelable(self.io);
		defer self.publish_mutex.unlock(self.io);

		if (self.last_body.items.len != 0) return allocator.dupe(u8, self.last_body.items);
		return self.snapshot(allocator);
	}

	pub fn syncSnapshot(self: *Hub, allocator: Allocator) ![]u8 {
		self.noteWork();
		self.publish_mutex.lockUncancelable(self.io);
		defer self.publish_mutex.unlock(self.io);

		_ = self.revision.fetchAdd(1, .monotonic);
		return self.snapshot(allocator);
	}

	pub fn publish(self: *Hub) void {
		self.dirty.store(true, .release);

		self.gap_mutex.lockUncancelable(self.io);
		defer self.gap_mutex.unlock(self.io);

		self.publish_mutex.lockUncancelable(self.io);
		defer self.publish_mutex.unlock(self.io);

		while (self.dirty.swap(false, .acq_rel)) {
			self.waitGap();
			self.publishOnce();
		}
	}

	fn waitGap(self: *Hub) void {
		const now = fmt.nowMs(self.io);
		const last = self.last_publish_ms.load(.monotonic);

		if (last > 0 and now - last < publish_gap_ms) {
			sleep.ms(@intCast(publish_gap_ms - (now - last)));
		}
	}

	fn publishOnce(self: *Hub) void {
		_ = self.revision.fetchAdd(1, .monotonic);
		self.last_publish_ms.store(fmt.nowMs(self.io), .monotonic);

		if (self.scratch_spans.len != self.providers.items.len) {
			self.scratch_spans = self.allocator.realloc(self.scratch_spans, self.providers.items.len) catch return;
		}
		const spans = self.scratch_spans;
		self.scratch.clearRetainingCapacity();
		var out = Writer.Allocating.fromArrayList(self.allocator, &self.scratch);
		defer out.deinit();
		out.ensureTotalCapacityPrecise(self.last_body.items.len) catch return;
		self.render(&out.writer, spans) catch return;
		self.scratch = out.toArrayList();
		const previous = self.last_body.items;
		if (self.scratch.capacity > @max(64 * 1024, self.scratch.items.len * 2)) {
			self.scratch.shrinkAndFree(self.allocator, self.scratch.items.len);
		}
		const body = self.scratch.items;

		// A provider tick that worked out to the same state as the last one
		// has nothing to say. The header carries a fresh revision and stamp
		// every time, so only the providers are compared. Revisions skip the
		// passes that are dropped.
		if (previous.len != 0 and std.mem.eql(u8, providerBody(previous), providerBody(body))) return;

		if (self.ipc) |server| {
			const line = if (server.wantsDelta()) self.delta(body, spans) catch null else null;
			defer if (line) |owned| self.allocator.free(owned);
			server.broadcastPair(body, line orelse body);
		}

		std.mem.swap(std.ArrayList(u8), &self.last_body, &self.scratch);
		std.mem.swap([]Span, &self.last_spans, &self.scratch_spans);
		if (self.scratch.capacity > @max(64 * 1024, body.len * 2)) self.scratch.clearAndFree(self.allocator);
	}

	fn delta(self: *Hub, body: []const u8, spans: []const Span) !?[]u8 {
		const previous = self.last_body.items;
		if (previous.len == 0) return null;
		if (self.last_spans.len != spans.len) return null;

		const first_same = for (spans, self.last_spans, 0..) |now, was, i| {
			if (std.mem.eql(u8, body[now.start..now.end], previous[was.start..was.end])) break i;
		} else return null;

		var out: Writer.Allocating = .init(self.allocator);
		errdefer out.deinit();

		const head = body[0 .. std.mem.indexOf(u8, body, ",\"ts\":") orelse return null];
		const stamp = providerBody(body);
		try out.writer.print("{s},\"ts\":{s},\"t\":\"delta\",\"base\":{d}", .{ head, body[head.len + 6 .. body.len - stamp.len], ipc.bodyRev(previous) orelse 0 });

		for (self.providers.items, spans, self.last_spans, 0..) |provider, now, was, i| {
			if (i == first_same) continue;
			const value = body[now.start..now.end];
			if (i > first_same and std.mem.eql(u8, value, previous[was.start..was.end])) continue;
			try out.writer.print(",\"{s}\":{s}", .{ provider.key, value });
		}

		try out.writer.writeAll("}");
		return try out.toOwnedSlice();
	}

	pub fn publishOne(self: *Hub, key: []const u8) void {
		self.publish_mutex.lockUncancelable(self.io);
		defer self.publish_mutex.unlock(self.io);

		const body = self.part(self.allocator, key) catch return;
		defer self.allocator.free(body);

		if (self.ipc) |server| server.broadcast(body);
	}

	pub fn part(self: *Hub, allocator: Allocator, key: []const u8) ![]u8 {
		for (self.providers.items) |provider| {
			if (!std.mem.eql(u8, provider.key, key)) continue;
			var out: Writer.Allocating = .init(allocator);
			errdefer out.deinit();
			try out.writer.print("{{\"t\":\"part\",\"key\":\"{s}\",\"value\":", .{key});
			provider.render(provider.ctx, &out.writer) catch try out.writer.writeAll("{}");
			try out.writer.writeAll("}");
			return out.toOwnedSlice();
		}
		return error.UnknownProvider;
	}

	pub fn publishGaze(self: *Hub, x: f64, y: f64) void {
		const server = self.ipc orelse return;
		server.broadcastGaze(x, y);
	}

	pub fn gazeWanted(self: *Hub) bool {
		const server = self.ipc orelse return false;
		return server.gazeSubscribers() > 0;
	}
};

/// The providers of a snapshot, without the revision and stamp that lead it.
/// Those two move on every render, so a comparison that kept them would never
/// find two snapshots alike.
fn providerBody(body: []const u8) []const u8 {
	const marker = "\"ts\":";
	const at = std.mem.indexOf(u8, body, marker) orelse return body;

	var i = at + marker.len;
	while (i < body.len and std.ascii.isDigit(body[i])) i += 1;

	return body[i..];
}

test "trim waits for idle and runs once until new work" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	hub.noteWorkAt(1000);
	try std.testing.expect(!hub.trimDue(30_999));
	try std.testing.expect(hub.trimDue(31_000));
	try std.testing.expect(!hub.trimDue(100_000));
	hub.noteWorkAt(120_000);
	try std.testing.expect(!hub.trimDue(149_999));
	try std.testing.expect(hub.trimDue(150_000));
}

test "trimIfIdle runs the idle hook once per idle period" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var count: u32 = 0;
	const IdleProbe = struct {
		fn run(ctx: *anyopaque) void {
			const n: *u32 = @ptrCast(@alignCast(ctx));
			n.* += 1;
		}
	};
	hub.idle = .{ .ctx = &count, .run = IdleProbe.run };
	hub.noteWorkAt(1000);
	try std.testing.expect(hub.trimIfIdle());
	try std.testing.expectEqual(@as(u32, 1), count);
	try std.testing.expect(!hub.trimIfIdle());
	hub.noteWorkAt(1000);
	try std.testing.expect(hub.trimIfIdle());
	try std.testing.expectEqual(@as(u32, 2), count);
}

test "providerBody drops the header and keeps the providers" {
	const a = "{\"rev\":7,\"ts\":1700000000000,\"system\":{\"cpu\":1}}";
	const b = "{\"rev\":8,\"ts\":1700000000999,\"system\":{\"cpu\":1}}";
	const c = "{\"rev\":9,\"ts\":1700000001000,\"system\":{\"cpu\":2}}";

	try std.testing.expectEqualStrings(",\"system\":{\"cpu\":1}}", providerBody(a));
	try std.testing.expect(std.mem.eql(u8, providerBody(a), providerBody(b)));
	try std.testing.expect(!std.mem.eql(u8, providerBody(a), providerBody(c)));
}

const Counter = struct {
	value: u32 = 0,

	fn render(ctx: *anyopaque, writer: *Writer) anyerror!void {
		const self: *Counter = @ptrCast(@alignCast(ctx));
		try writer.print("{{\"n\":{d}}}", .{self.value});
	}
};

test "a delta carries only the providers that changed, on the base it follows" {
	const allocator = std.testing.allocator;
	var hub: Hub = .{ .allocator = allocator, .io = std.testing.io };
	defer hub.deinit();
	var a: Counter = .{};
	var b: Counter = .{};
	try hub.add(.{ .key = "a", .ctx = &a, .render = Counter.render });
	try hub.add(.{ .key = "b", .ctx = &b, .render = Counter.render });

	hub.publishOnce();
	const first = ipc.bodyRev(hub.last_body.items).?;
	b.value = 7;

	const spans = try allocator.alloc(Span, 2);
	defer allocator.free(spans);
	_ = hub.revision.fetchAdd(1, .monotonic);
	var out: Writer.Allocating = .init(allocator);
	defer out.deinit();
	try hub.render(&out.writer, spans);
	const body = out.written();
	const line = (try hub.delta(body, spans)).?;
	defer allocator.free(line);

	const parsed = try std.json.parseFromSlice(std.json.Value, allocator, line, .{});
	defer parsed.deinit();
	const object = parsed.value.object;
	try std.testing.expectEqualStrings("delta", object.get("t").?.string);
	try std.testing.expectEqual(@as(i64, @intCast(first)), object.get("base").?.integer);
	try std.testing.expect(object.get("rev").?.integer > object.get("base").?.integer);
	try std.testing.expect(object.get("a") == null);
	try std.testing.expectEqual(@as(i64, 7), object.get("b").?.object.get("n").?.integer);
}

test "a part carries one provider under its key" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.providers.deinit(std.testing.allocator);
	var probe: Probe = .{};
	try hub.add(.{ .key = "a", .ctx = &probe, .render = probeThunk });
	try hub.add(.{ .key = "launcher", .ctx = &probe, .render = probeThunk });

	const body = try hub.part(std.testing.allocator, "launcher");
	defer std.testing.allocator.free(body);
	try std.testing.expectEqualStrings("{\"t\":\"part\",\"key\":\"launcher\",\"value\":{}}", body);
	try std.testing.expectEqual(@as(usize, 1), probe.count);
	try std.testing.expectError(error.UnknownProvider, hub.part(std.testing.allocator, "nope"));
}

const Probe = struct {
	mutex: std.Io.Mutex = .init,
	stamps: [64]i64 = @splat(0),
	count: usize = 0,

	fn render(self: *Probe, writer: *Writer) !void {
		self.mutex.lockUncancelable(std.testing.io);
		defer self.mutex.unlock(std.testing.io);

		if (self.count < self.stamps.len) {
			self.stamps[self.count] = fmt.nowMs(std.testing.io);
			self.count += 1;
		}

		try writer.writeAll("{}");
	}
};

fn probeThunk(ctx: *anyopaque, writer: *Writer) anyerror!void {
	const probe: *Probe = @ptrCast(@alignCast(ctx));
	try probe.render(writer);
}

test "a burst of publishes never renders faster than the gap" {
	const io = std.testing.io;
	var hub: Hub = .{ .allocator = std.heap.smp_allocator, .io = io };

	var probe: Probe = .{};
	try hub.add(.{ .key = "t", .ctx = &probe, .render = probeThunk });

	const burst = struct {
		fn run(target: *Hub) void {
			for (0..8) |_| target.publish();
		}
	};

	var threads: [4]std.Thread = undefined;
	for (&threads) |*thread| thread.* = try std.Thread.spawn(.{}, burst.run, .{&hub});
	for (&threads) |thread| thread.join();

	probe.mutex.lockUncancelable(io);
	defer probe.mutex.unlock(io);

	try std.testing.expect(probe.count > 0);
	try std.testing.expect(probe.count <= 32);

	var index: usize = 1;
	while (index < probe.count) : (index += 1) {
		try std.testing.expect(probe.stamps[index] - probe.stamps[index - 1] >= publish_gap_ms - 1);
	}
}

const Echo = struct {
	got: i64 = 0,

	pub const commands = [_]catalog.Command(Echo){
		.{ .spec = .{ .name = "set", .summary = "Set the echo value", .args = &.{catalog.i("set")}, .safety = .safe }, .run = cmdSet },
	};

	pub fn render(_: *Echo, writer: *Writer) !void {
		try writer.writeAll("{}");
	}

	fn cmdSet(self: *Echo, value: json.Value) void {
		self.got = json.integer(json.field(value, "set"));
	}
};

test "commands and calls reach the provider named by their key" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.providers.deinit(std.testing.allocator);
	var echo: Echo = .{};
	try hub.add(Provider.of(Echo, "echo", &echo));

	hub.command((try json.parse(arena.allocator(), "{\"echo\":{\"set\":3},\"nope\":{}}")).value);
	try std.testing.expectEqual(@as(i64, 3), echo.got);
	try std.testing.expectEqual(@as(?[]u8, null), try hub.call("echo", "set", .{ .integer = 4 }, arena.allocator()));
}

test "a large snapshot shrinks both buffers and an unchanged tick keeps the base" {
	const Blob = struct {
		fn render(ctx: *anyopaque, writer: *Writer) !void {
			const size: *usize = @ptrCast(@alignCast(ctx));
			try writer.writeByte('"');
			try writer.splatByteAll('x', size.*);
			try writer.writeByte('"');
		}
	};
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	defer hub.deinit();
	var size: usize = 256 * 1024;
	try hub.add(.{ .key = "blob", .ctx = &size, .render = Blob.render });
	hub.publishOnce();
	hub.publishOnce();
	try std.testing.expect(hub.scratch.capacity >= size);
	size = 8;
	var out: Writer.Allocating = .init(hub.allocator);
	defer out.deinit();
	var spans: [1]Span = undefined;
	try hub.render(&out.writer, &spans);
	try std.testing.expect(try hub.delta(out.written(), &spans) == null);
	hub.publishOnce();
	try std.testing.expect(hub.last_body.capacity <= 64 * 1024);
	try std.testing.expect(hub.scratch.capacity <= 64 * 1024);
	const base_body = try hub.base(hub.allocator);
	defer hub.allocator.free(base_body);
	hub.publishOnce();
	try std.testing.expectEqualStrings(base_body, hub.last_body.items);
	try std.testing.expect(std.mem.endsWith(u8, base_body, "\"blob\":\"xxxxxxxx\"}"));
}

const std = @import("std");
const sock = @import("../lib/sys/sock.zig");
const json = @import("../lib/text/json.zig");
const exec = @import("../lib/sys/exec.zig");

pub const Io = std.Io;
pub const Allocator = std.mem.Allocator;

pub const Snapshots = struct {
	ctx: *anyopaque,
	base: *const fn (ctx: *anyopaque, allocator: Allocator) anyerror![]u8,
	sync: *const fn (ctx: *anyopaque, allocator: Allocator) anyerror![]u8,
};

pub const Hooks = struct {
	ctx: *anyopaque,
	snapshots: ?Snapshots = null,
	snapshot: ?*const fn (ctx: *anyopaque, allocator: Allocator) anyerror![]u8 = null,
	dismiss: ?*const fn (ctx: *anyopaque, id: []const u8) void = null,
	refresh: ?*const fn (ctx: *anyopaque) void = null,
	command: ?*const fn (ctx: *anyopaque, value: json.Value) void = null,
	call: ?*const fn (ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 = null,
	act: ?*const fn (ctx: *anyopaque, target: []const u8, method: []const u8, args: json.Value, op: json.Value, allocator: Allocator) anyerror![]u8 = null,
};

pub const Client = struct {
	fd: i32,
	connection: *sock.Connection,
	write_mutex: std.Io.Mutex = .init,
	alive: std.atomic.Value(bool) = .init(true),
	users: usize = 1,
	gaze: bool = false,
	push: bool = true,
	delta: std.atomic.Value(bool) = .init(false),
	rev: u64 = 0,
};

pub const Ipc = struct {
	allocator: Allocator,
	io: Io,
	server: ?sock.Server,
	vsock: ?sock.VsockServer = null,
	key: []const u8 = "",
	hooks: Hooks,
	mutex: std.Io.Mutex = .init,
	clients: std.ArrayList(*Client) = .empty,
	gaze_count: std.atomic.Value(usize) = .init(0),

	pub fn init(allocator: Allocator, io: Io, path: []const u8, hooks: Hooks) !*Ipc {
		const self = try allocator.create(Ipc);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.server = try sock.Server.init(path),
			.hooks = hooks,
		};

		return self;
	}

	pub fn initAgent(allocator: Allocator, io: Io, hooks: Hooks, key: []const u8) !*Ipc {
		const self = try allocator.create(Ipc);
		self.* = .{ .allocator = allocator, .io = io, .server = null, .hooks = hooks, .key = key };
		return self;
	}

	pub fn start(self: *Ipc) !void {
		const thread = try std.Thread.spawn(.{}, acceptLoop, .{ self, false });
		thread.detach();
	}

	pub fn startVsock(self: *Ipc, port: u32) !void {
		self.vsock = try sock.VsockServer.init(port);

		const thread = try std.Thread.spawn(.{}, acceptLoop, .{ self, true });
		thread.detach();
	}

	fn acceptLoop(self: *Ipc, comptime is_vsock: bool) void {
		while (true) {
			const fd = (if (is_vsock) self.vsock.?.accept() else self.server.?.accept()) catch continue;
			self.adopt(fd, if (is_vsock) 4 * 1024 * 1024 else 64 * 1024, !is_vsock) catch {
				_ = std.os.linux.close(fd);
			};
		}
	}

	fn adopt(self: *Ipc, fd: i32, buffer_len: usize, push: bool) !void {
		const connection = try self.allocator.create(sock.Connection);
		errdefer self.allocator.destroy(connection);
		const buffer = try self.allocator.alloc(u8, buffer_len);
		errdefer self.allocator.free(buffer);
		connection.* = .{ .fd = fd, .buffer = buffer };

		const client = try self.allocator.create(Client);
		errdefer self.allocator.destroy(client);
		client.* = .{ .fd = fd, .connection = connection, .push = push };

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		try self.clients.append(self.allocator, client);
		errdefer _ = self.clients.pop();

		const thread = try std.Thread.spawn(.{}, readLoop, .{ self, client });
		thread.detach();
	}

	fn readLoop(self: *Ipc, client: *Client) void {
		while (true) {
			const maybe = client.connection.readLine() catch break;
			if (maybe == null) break;

			const message = maybe.?;
			if (message.len == 0) continue;

			self.handle(client, message);
		}

		self.markDead(client);
	}

	fn handle(self: *Ipc, client: *Client, message: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), message) catch return;
		const root = parsed.value;
		if (self.key.len > 0 and !std.mem.eql(u8, self.key, json.textAt(root, "key"))) return;

		if (json.field(root, "gaze")) |value| {
			const wanted = switch (value) {
				.bool => |flag| flag,
				.integer => |n| n != 0,
				else => false,
			};

			if (wanted != client.gaze) {
				client.gaze = wanted;
				if (wanted) {
					_ = self.gaze_count.fetchAdd(1, .monotonic);
				} else {
					_ = self.gaze_count.fetchSub(1, .monotonic);
				}
			}
		}

		const dismiss = json.textAt(root, "dismiss");
		if (dismiss.len > 0) {
			if (self.hooks.dismiss) |hook| hook(self.hooks.ctx, dismiss);
		}

		if (json.flag(root, "refresh")) {
			if (self.hooks.refresh) |hook| hook(self.hooks.ctx);
		}

		if (json.field(root, "cmd")) |value| {
			if (self.hooks.command) |hook| hook(self.hooks.ctx, value);
		}

		if (json.field(root, "exec")) |request| {
			const list = json.listAt(request, "argv");
			const argv = arena.allocator().alloc([]const u8, list.len) catch return;

			for (list, 0..) |item, index| argv[index] = json.text(item);

			const result = exec.runWith(self.io, self.allocator, argv, .{ .limit = 32 * 1024 * 1024 }) catch |err| {
				var out: std.Io.Writer.Allocating = .init(arena.allocator());
				out.writer.print("{{\"ok\":false,\"error\":\"{s}\"}}", .{@errorName(err)}) catch {};
				sendLine(self.io, client, out.written());
				return;
			};
			defer result.deinit(self.allocator);

			var out: std.Io.Writer.Allocating = .init(arena.allocator());
			const writer = &out.writer;
			writer.print("{{\"ok\":true,\"code\":{d},\"out\":", .{result.code}) catch return;
			json.encodeText(writer, result.out) catch return;
			writer.writeAll(",\"err\":") catch return;
			json.encodeText(writer, result.err) catch return;
			writer.writeAll("}") catch return;

			sendLine(self.io, client, out.written());
			return;
		}

		if (json.field(root, "call")) |request| {
			const hook = self.hooks.call orelse return;
			const target = json.textAt(request, "target");
			const method = json.textAt(request, "method");
			const args = json.field(request, "args") orelse json.Value{ .null = {} };

			const op = json.field(request, "op");
			const outcome = if (op) |value|
				if (self.hooks.act) |act| act(self.hooks.ctx, target, method, args, value, arena.allocator()) else error.NoActions
			else
				hook(self.hooks.ctx, target, method, args, arena.allocator());
			const result = outcome catch |err| {
				var out: std.Io.Writer.Allocating = .init(arena.allocator());
				out.writer.print("{{\"ok\":false,\"error\":\"{s}\"}}", .{@errorName(err)}) catch {};
				sendLine(self.io, client, out.written());
				return;
			};

			var out: std.Io.Writer.Allocating = .init(arena.allocator());
			const writer = &out.writer;
			writer.writeAll("{\"ok\":true,\"result\":") catch return;
			writer.writeAll(if (result.len > 0) result else "null") catch return;
			writer.writeAll("}") catch return;

			sendLine(self.io, client, out.written());
			return;
		}

		if (json.flag(root, "sync")) {
			const body = if (self.hooks.snapshots) |snaps| blk: {
				if (json.flag(root, "delta")) client.delta.store(true, .monotonic);
				break :blk (if (client.delta.load(.monotonic)) snaps.base(snaps.ctx, self.allocator) else snaps.sync(snaps.ctx, self.allocator)) catch return;
			} else (self.hooks.snapshot orelse return)(self.hooks.ctx, self.allocator) catch return;
			defer self.allocator.free(body);

			sendLine(self.io, client, body);
		}
	}

	fn markDead(self: *Ipc, client: *Client) void {
		self.mutex.lockUncancelable(self.io);

		client.alive.store(false, .monotonic);

		var index: usize = 0;
		while (index < self.clients.items.len) : (index += 1) {
			if (self.clients.items[index] != client) continue;

			_ = self.clients.swapRemove(index);
			break;
		}

		self.mutex.unlock(self.io);

		_ = std.os.linux.shutdown(client.fd, std.os.linux.SHUT.RDWR);
		self.release(client);
	}

	fn release(self: *Ipc, client: *Client) void {
		self.mutex.lockUncancelable(self.io);
		client.users -= 1;
		const last = client.users == 0;
		self.mutex.unlock(self.io);
		if (!last) return;

		_ = std.os.linux.close(client.fd);
		retire(self.allocator, client, &self.gaze_count);
	}

	pub fn gazeSubscribers(self: *Ipc) usize {
		return self.gaze_count.load(.monotonic);
	}

	pub fn broadcast(self: *Ipc, line: []const u8) void {
		self.sendAll(line, line, false);
	}

	pub fn wantsDelta(self: *Ipc) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.clients.items) |client| {
			if (client.push and client.delta.load(.monotonic)) return true;
		}
		return false;
	}

	pub fn broadcastPair(self: *Ipc, full: []const u8, delta: []const u8) void {
		self.sendAll(full, delta, false);
	}

	pub fn broadcastGaze(self: *Ipc, x: f64, y: f64) void {
		var buffer: [128]u8 = undefined;
		const line = std.fmt.bufPrint(&buffer, "{{\"t\":\"gaze\",\"x\":{d:.4},\"y\":{d:.4}}}", .{ x, y }) catch return;

		self.sendAll(line, line, true);
	}

	fn sendAll(self: *Ipc, line: []const u8, delta: []const u8, gaze_only: bool) void {
		var targets: [64]*Client = undefined;
		var count: usize = 0;

		self.mutex.lockUncancelable(self.io);

		for (self.clients.items) |client| {
			if (count == targets.len) break;
			if (!client.alive.load(.monotonic)) continue;
			if (!client.push) continue;
			if (gaze_only and !client.gaze) continue;

			client.users += 1;
			targets[count] = client;
			count += 1;
		}

		self.mutex.unlock(self.io);

		for (targets[0..count]) |client| {
			defer self.release(client);
			if (!client.alive.load(.monotonic)) continue;

			sendLine(self.io, client, if (client.delta.load(.monotonic)) delta else line);
		}
	}
};

fn sendLine(io: Io, client: *Client, line: []const u8) void {
	client.write_mutex.lockUncancelable(io);
	defer client.write_mutex.unlock(io);

	if (!client.delta.load(.monotonic)) {
		if (bodyRev(line)) |rev| {
			if (rev < client.rev) return;
			client.rev = rev;
		}
	}

	sock.writeAll(client.fd, line) catch {
		drop(client);
		return;
	};

	sock.writeAll(client.fd, "\n") catch drop(client);
}

pub fn bodyRev(line: []const u8) ?u64 {
	const head = "{\"rev\":";
	if (!std.mem.startsWith(u8, line, head)) return null;

	const rest = line[head.len..];
	const end = std.mem.indexOfScalar(u8, rest, ',') orelse return null;

	return std.fmt.parseInt(u64, rest[0..end], 10) catch null;
}

fn drop(client: *Client) void {
	client.alive.store(false, .monotonic);
	_ = std.os.linux.shutdown(client.fd, std.os.linux.SHUT.RDWR);
}

fn retire(allocator: Allocator, client: *Client, gaze: *std.atomic.Value(usize)) void {
	if (client.gaze) {
		_ = gaze.fetchSub(1, .monotonic);
		client.gaze = false;
	}

	allocator.free(client.connection.buffer);
	allocator.destroy(client.connection);
	allocator.destroy(client);
}

test "gaze lines stay valid json" {
	var buffer: [128]u8 = undefined;
	const line = try std.fmt.bufPrint(&buffer, "{{\"t\":\"gaze\",\"x\":{d:.4},\"y\":{d:.4}}}", .{ 0.5, -0.25 });

	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const parsed = try json.parse(arena.allocator(), line);
	try std.testing.expectEqualStrings("gaze", json.textAt(parsed.value, "t"));
}

var probe_count: i64 = 0;

fn probeSnapshot(ctx: *anyopaque, allocator: Allocator) anyerror![]u8 {
	_ = ctx;
	return std.fmt.allocPrint(allocator, "{{\"rev\":1,\"bumped\":{d}}}", .{probe_count});
}

fn probeCommand(ctx: *anyopaque, value: json.Value) void {
	_ = ctx;
	probe_count = json.integer(json.field(value, "bump"));
}

test "a fresh connection is answered after the commands it sent" {
	const io = std.testing.io;
	const allocator = std.heap.smp_allocator;

	probe_count = 0;

	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-ipc-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);

	const server = try Ipc.init(allocator, io, path, .{
		.ctx = @ptrFromInt(1),
		.snapshot = probeSnapshot,
		.command = probeCommand,
	});
	try server.start();

	var buffer: [4096]u8 = undefined;
	var connection = try sock.Connection.connect(path, &buffer);
	defer connection.close();

	try connection.writeLine("{\"cmd\":{\"bump\":7}}");
	try connection.writeLine(sock.sync);

	const line = (try connection.readLine()) orelse return error.NoReply;
	try std.testing.expectEqualStrings("{\"rev\":1,\"bumped\":7}", line);
}

test "a keyed server answers only who holds the key" {
	const allocator = std.heap.smp_allocator;
	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-key-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	const server = try Ipc.init(allocator, std.testing.io, path, .{ .ctx = @ptrFromInt(1), .snapshot = probeSnapshot });
	server.key = "right";
	try server.start();

	var buffer: [4096]u8 = undefined;
	var connection = try sock.Connection.connect(path, &buffer);
	defer connection.close();
	try connection.writeLine("{\"exec\":{\"argv\":[\"false\"]}}");
	try connection.writeLine("{\"exec\":{\"argv\":[\"false\"]},\"key\":\"wrong\"}");
	try connection.writeLine("{\"exec\":{\"argv\":[\"true\"]},\"key\":\"right\"}");
	const line = (try connection.readLine()) orelse return error.NoReply;
	try std.testing.expect(std.mem.indexOf(u8, line, "\"code\":0") != null);
}

test "a client that leaves during a broadcast outlives it" {
	const io = std.testing.io;
	const allocator = std.heap.smp_allocator;
	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-leave-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);
	const server = try Ipc.init(allocator, io, path, .{ .ctx = @ptrFromInt(1), .snapshot = probeSnapshot });
	try server.start();

	var buffer: [256]u8 = undefined;
	var connection = try sock.Connection.connect(path, &buffer);
	try connection.writeLine(sock.sync);
	_ = (try connection.readLine()) orelse return error.NoReply;

	const client = server.clients.items[0];
	while (!client.write_mutex.tryLock()) try io.sleep(.fromMilliseconds(1), .awake);
	const thread = try std.Thread.spawn(.{}, Ipc.broadcast, .{ server, "{}" });
	while (client.write_mutex.state.load(.acquire) != .contended) try io.sleep(.fromMilliseconds(1), .awake);

	connection.close();
	while (true) {
		server.mutex.lockUncancelable(io);
		const left = server.clients.items.len;
		server.mutex.unlock(io);
		if (left == 0) break;
		try io.sleep(.fromMilliseconds(1), .awake);
	}
	try io.sleep(.fromMilliseconds(50), .awake);
	server.mutex.lockUncancelable(io);
	const users = client.users;
	server.mutex.unlock(io);
	try std.testing.expectEqual(1, users);
	client.write_mutex.unlock(io);
	thread.join();
}

test "a socket client receives the broadcasts" {
	const io = std.testing.io;
	const allocator = std.heap.smp_allocator;

	const path = try std.fmt.allocPrint(allocator, "/tmp/yudae-push-{d}.sock", .{std.os.linux.getpid()});
	defer allocator.free(path);

	const server = try Ipc.init(allocator, io, path, .{
		.ctx = @ptrFromInt(1),
		.snapshot = probeSnapshot,
		.command = probeCommand,
	});
	try server.start();

	var buffer: [4096]u8 = undefined;
	var connection = try sock.Connection.connect(path, &buffer);
	defer connection.close();

	try connection.writeLine(sock.sync);
	_ = (try connection.readLine()) orelse return error.NoReply;

	server.broadcast("{\"pushed\":true}");

	const line = (try connection.readLine()) orelse return error.NoPush;
	try std.testing.expectEqualStrings("{\"pushed\":true}", line);
}

test "only push clients requesting deltas need a delta render" {
	const allocator = std.testing.allocator;
	var server: Ipc = .{ .allocator = allocator, .io = std.testing.io, .server = null, .hooks = .{ .ctx = @ptrFromInt(1) } };
	defer server.clients.deinit(allocator);
	var client: Client = .{ .fd = -1, .connection = undefined };
	try server.clients.append(allocator, &client);
	try std.testing.expect(!server.wantsDelta());
	client.delta.store(true, .monotonic);
	try std.testing.expect(server.wantsDelta());
	client.push = false;
	try std.testing.expect(!server.wantsDelta());
}

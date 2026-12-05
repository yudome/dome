const std = @import("std");

pub const Io = std.Io;
pub const Allocator = std.mem.Allocator;
pub const Headers = std.http.Client.Request.Headers;

pub const Reply = struct {
	status: std.http.Status,
	body: []u8,

	pub fn deinit(self: Reply, allocator: Allocator) void {
		allocator.free(self.body);
	}

	pub fn ok(self: Reply) bool {
		return self.status == .ok or self.status == .created or self.status == .no_content;
	}
};

pub const Client = struct {
	allocator: Allocator,
	io: Io,
	http: std.http.Client,
	user_agent: []const u8 = "yudaemond",

	pub fn init(allocator: Allocator, io: Io) Client {
		return .{
			.allocator = allocator,
			.io = io,
			.http = .{ .allocator = allocator, .io = io },
		};
	}

	pub fn get(self: *Client, allocator: Allocator, url: []const u8, auth: ?[]const u8, extra: []const std.http.Header) !Reply {
		return self.send(allocator, try std.Uri.parse(url), null, auth, extra);
	}

	pub fn getUnix(self: *Client, allocator: Allocator, socket_path: []const u8, url: []const u8, extra: []const std.http.Header) !Reply {
		const uri = try std.Uri.parse(url);
		if (!std.mem.eql(u8, uri.scheme, "http")) return error.UnsupportedUriScheme;

		return self.send(allocator, uri, try self.connectUnix(socket_path), null, extra);
	}

	fn connectUnix(self: *Client, socket_path: []const u8) !*std.http.Client.Connection {
		const address = try std.Io.net.UnixAddress.init(socket_path);
		const socket = try address.connect(self.io);
		errdefer socket.close(self.io);

		const host_len = socket_path.len;
		const alloc_len = @sizeOf(std.http.Client.Connection) + host_len + self.http.read_buffer_size + self.http.write_buffer_size;
		const base = try self.http.allocator.alignedAlloc(u8, .of(std.http.Client.Connection), alloc_len);
		errdefer self.http.allocator.free(base);

		const host = base[@sizeOf(std.http.Client.Connection)..][0..host_len];
		@memcpy(host, socket_path);

		const read_buffer = host.ptr[host.len..][0..self.http.read_buffer_size];
		const write_buffer = read_buffer.ptr[read_buffer.len..][0..self.http.write_buffer_size];

		const connection: *std.http.Client.Connection = @ptrCast(base.ptr);
		connection.* = .{
			.client = &self.http,
			.stream_writer = socket.writer(self.io, write_buffer),
			.stream_reader = socket.reader(self.io, read_buffer),
			.pool_node = .{},
			.port = 0,
			.host_len = @intCast(host_len),
			.proxied = false,
			.closing = false,
			.protocol = .plain,
		};

		try self.http.connection_pool.addUsed(self.io, connection);

		return connection;
	}

	fn send(self: *Client, allocator: Allocator, uri: std.Uri, connection: ?*std.http.Client.Connection, auth: ?[]const u8, extra: []const std.http.Header) !Reply {
		var out: std.Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();

		var headers: Headers = .{
			.user_agent = .{ .override = self.user_agent },
			.accept_encoding = .{ .override = "identity" },
		};

		if (auth) |value| headers.authorization = .{ .override = value };

		var request = try self.http.request(.GET, uri, .{
			.headers = headers,
			.extra_headers = extra,
			.keep_alive = false,
			.connection = connection,
		});
		defer request.deinit();

		try request.sendBodiless();

		var redirect_buffer: [8192]u8 = undefined;
		var response = try request.receiveHead(&redirect_buffer);

		const reader = response.reader(&.{});
		_ = reader.streamRemaining(&out.writer) catch |err| switch (err) {
			error.ReadFailed => return response.bodyErr() orelse error.ReadFailed,
			else => |e| return e,
		};

		return .{ .status = response.head.status, .body = try out.toOwnedSlice() };
	}

	pub fn getJson(self: *Client, allocator: Allocator, url: []const u8, auth: ?[]const u8, extra: []const std.http.Header) !std.json.Parsed(std.json.Value) {
		const reply = try self.get(allocator, url, auth, extra);
		defer reply.deinit(allocator);

		return std.json.parseFromSlice(std.json.Value, allocator, reply.body, .{ .allocate = .alloc_always });
	}

	pub fn stream(self: *Client, url: []const u8, auth: ?[]const u8, ctx: *anyopaque, on_line: *const fn (*anyopaque, []const u8) void) !void {
		var headers: Headers = .{
			.user_agent = .{ .override = "yudaemond" },
			.accept_encoding = .{ .override = "identity" },
		};

		if (auth) |value| headers.authorization = .{ .override = value };

		var request = try self.http.request(.GET, try std.Uri.parse(url), .{
			.headers = headers,
			.keep_alive = true,
		});
		defer request.deinit();

		try request.sendBodiless();

		var redirect_buffer: [8192]u8 = undefined;
		var response = try request.receiveHead(&redirect_buffer);

		if (response.head.status != .ok) return error.HttpStatus;

		var transfer: [8192]u8 = undefined;
		const reader = response.reader(&transfer);

		while (try reader.takeDelimiter('\n')) |line| {
			on_line(ctx, line);
		}
	}
};

pub fn basicAuth(allocator: Allocator, user: []const u8, password: []const u8) ![]u8 {
	const pair = try std.fmt.allocPrint(allocator, "{s}:{s}", .{ user, password });
	defer allocator.free(pair);

	const encoder = std.base64.standard.Encoder;
	const out = try allocator.alloc(u8, "Basic ".len + encoder.calcSize(pair.len));
	@memcpy(out[0..6], "Basic ");
	_ = encoder.encode(out[6..], pair);

	return out;
}

pub fn bearer(allocator: Allocator, token: []const u8) ![]u8 {
	return std.fmt.allocPrint(allocator, "Bearer {s}", .{token});
}

pub fn encodeQuery(allocator: Allocator, value: []const u8) ![]u8 {
	var out: std.ArrayList(u8) = .empty;
	errdefer out.deinit(allocator);

	for (value) |byte| {
		const plain = (byte >= 'a' and byte <= 'z') or (byte >= 'A' and byte <= 'Z') or
			(byte >= '0' and byte <= '9') or byte == '-' or byte == '_' or byte == '.' or byte == '~';
		if (plain) {
			try out.append(allocator, byte);
		} else {
			try out.print(allocator, "%{X:0>2}", .{byte});
		}
	}

	return out.toOwnedSlice(allocator);
}

test "basic auth encodes the pair" {
	const allocator = std.testing.allocator;

	const value = try basicAuth(allocator, "opencode", "secret");
	defer allocator.free(value);

	try std.testing.expectEqualStrings("Basic b3BlbmNvZGU6c2VjcmV0", value);
}

test "query encoding escapes slashes and spaces" {
	const allocator = std.testing.allocator;

	const value = try encodeQuery(allocator, "/home/a b");
	defer allocator.free(value);

	try std.testing.expectEqualStrings("%2Fhome%2Fa%20b", value);
}

pub const FakeServer = struct {
	status: []const u8 = "200 OK",
	body: []const u8 = "",
	seen: [2048]u8 = undefined,
	seen_len: usize = 0,
	hits: std.atomic.Value(u32) = .init(0),

	pub fn serve(io: Io, server: *std.Io.net.Server, self: *FakeServer) void {
		while (true) {
			const stream = server.accept(io) catch return;
			defer stream.close(io);
			_ = self.hits.fetchAdd(1, .acq_rel);

			var read_buffer: [2048]u8 = undefined;
			var reader = std.Io.net.Stream.Reader.init(stream, io, &read_buffer);

			while (self.seen_len < self.seen.len) {
				self.seen[self.seen_len] = reader.interface.takeByte() catch return;
				self.seen_len += 1;
				if (std.mem.endsWith(u8, self.seen[0..self.seen_len], "\r\n\r\n")) break;
			}

			var write_buffer: [256]u8 = undefined;
			var writer = std.Io.net.Stream.Writer.init(stream, io, &write_buffer);
			writer.interface.print("HTTP/1.1 {s}\r\ncontent-length: {d}\r\nconnection: close\r\n\r\n", .{ self.status, self.body.len }) catch return;
			writer.interface.writeAll(self.body) catch return;
			writer.interface.flush() catch {};
		}
	}
};

test "a unix socket answers a get" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/tailscaled.sock", .{tmp.sub_path});
	defer allocator.free(path);

	const address = try std.Io.net.UnixAddress.init(path);
	var server = try address.listen(io, .{});
	defer server.deinit(io);

	var fake = FakeServer{ .body = "{\"ok\":true}" };
	var task = try io.concurrent(FakeServer.serve, .{ io, &server, &fake });
	defer _ = task.cancel(io);

	var client = Client.init(allocator, io);
	const reply = try client.getUnix(allocator, path, "http://local-tailscaled.sock/localapi/v0/status", &.{});
	defer reply.deinit(allocator);

	try std.testing.expectEqual(.ok, reply.status);
	try std.testing.expectEqualStrings("{\"ok\":true}", reply.body);
	try std.testing.expect(std.mem.find(u8, fake.seen[0..fake.seen_len], "host: local-tailscaled.sock\r\n") != null);
}

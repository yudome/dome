const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const busmod = @import("../../lib/desktop/bus.zig");
const exec = @import("../../lib/sys/exec.zig");
const http = @import("../../lib/net/http.zig");
const paths = @import("../../lib/sys/paths.zig");
const net = @import("../../services/fetch.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const setStr = @import("../../lib/text/str.zig").setStr;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const playing_ms: u64 = 1_000;
const idle_ms: u64 = 4_000;
const quick_ms: u64 = 100;
const quick_checks: u32 = 10;
const max_players = 4;
const prefix = "org.mpris.MediaPlayer2.";
const bus_path = "/org/mpris/MediaPlayer2";
const player_interface = "org.mpris.MediaPlayer2.Player";
const props_interface = "org.freedesktop.DBus.Properties";

const Out = struct {
	name: []const u8,
	playing: bool,
	title: []const u8,
	artist: []const u8,
	album: []const u8,
	art: []const u8,
	picture: []const u8,
	elapsed: []const u8,
	total: []const u8,
	percent: f64,
	known: bool,
	wanted: bool,
};

pub const Media = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	bus: busmod.Bus = .{},
	bus_mutex: std.Io.Mutex = .init,
	runner: looper.Loop = .{ .interval_ms = idle_ms },
	quick: std.atomic.Value(u32) = .init(0),
	scratch: std.heap.ArenaAllocator,
	name: []u8 = &.{},
	playing: bool = false,
	title: []u8 = &.{},
	artist: []u8 = &.{},
	album: []u8 = &.{},
	art: []u8 = &.{},
	picture: []u8 = &.{},
	shown: []u8 = &.{},
	cached: bool = false,
	http: ?*http.Client = null,
	length_us: i64 = 0,
	position_us: i64 = 0,
	signature: []u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Media {
		const self = try allocator.create(Media);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};

		return self;
	}

	pub const raw_command = true;

	const specs = struct {
		const play_pause = catalog.Spec{ .name = "playPause", .summary = "Play or pause the active media player", .args = &.{}, .safety = .safe };
		const next = catalog.Spec{ .name = "next", .summary = "Skip to the next track", .args = &.{}, .safety = .safe };
		const previous = catalog.Spec{ .name = "previous", .summary = "Return to the previous track", .args = &.{}, .safety = .safe };
	};

	pub const commands = [_]catalog.Command(Media){
		.{ .spec = specs.play_pause, .run = cmdAction },
		.{ .spec = specs.next, .run = cmdAction },
		.{ .spec = specs.previous, .run = cmdAction },
	};

	pub const calls = [_]catalog.Call(Media){
		.{ .spec = specs.play_pause, .run = callPlayPause },
		.{ .spec = specs.next, .run = callNext },
		.{ .spec = specs.previous, .run = callPrevious },
	};

	pub fn provider(self: *Media) hubmod.Provider {
		return hubmod.Provider.of(Media, "media", self);
	}

	fn cmdAction(self: *Media, value: json.Value) void {
		self.action(json.text(value));
	}

	fn reply(self: *Media, what: []const u8, alloc: Allocator) ![]u8 {
		self.action(what);
		return alloc.dupe(u8, "{\"ok\":true}");
	}

	fn callPlayPause(self: *Media, _: json.Value, alloc: Allocator) ![]u8 {
		return self.reply("playPause", alloc);
	}

	fn callNext(self: *Media, _: json.Value, alloc: Allocator) ![]u8 {
		return self.reply("next", alloc);
	}

	fn callPrevious(self: *Media, _: json.Value, alloc: Allocator) ![]u8 {
		return self.reply("previous", alloc);
	}

	pub fn call(self: *Media, method: []const u8, args: json.Value, alloc: Allocator) ![]u8 {
		return catalog.dispatchCall(Media, self, Media.calls, method, args, alloc);
	}


	pub fn start(self: *Media) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Media) void {
		self.runner.run(Media, self, tick);
	}

	fn tick(self: *Media) looper.Next {
		self.poll();

		self.mutex.lockUncancelable(self.io);
		const playing = self.playing;
		self.mutex.unlock(self.io);

		const left = self.quick.load(.acquire);
		if (left > 0 and self.quick.cmpxchgStrong(left, left - 1, .acq_rel, .acquire) == null) return .{ .after = quick_ms };

		return .{ .after = if (playing) playing_ms else idle_ms };
	}

	fn poll(self: *Media) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const players = self.names(arena.allocator());

		var found = false;
		var snapshot: Snapshot = .{};

		for (players) |name| {
			const props = self.properties(arena.allocator(), name) orelse continue;

			if (!found or props.playing) {
				snapshot = props;
				snapshot.name = name;
				found = true;
			}

			if (props.playing) break;
		}

		const signature = std.fmt.allocPrint(arena.allocator(), "{s}|{d}|{s}|{s}|{s}|{s}|{d}|{d}", .{
			snapshot.name,
			@intFromBool(snapshot.playing),
			snapshot.title,
			snapshot.artist,
			snapshot.album,
			snapshot.art,
			snapshot.length_us,
			snapshot.position_us,
		}) catch return;

		self.mutex.lockUncancelable(self.io);
		const same = std.mem.eql(u8, self.signature, signature);
		self.mutex.unlock(self.io);

		if (same) return;

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.signature, signature) catch {};
		setStr(self.allocator, &self.name, snapshot.name) catch {};
		setStr(self.allocator, &self.title, snapshot.title) catch {};
		setStr(self.allocator, &self.artist, snapshot.artist) catch {};
		setStr(self.allocator, &self.album, snapshot.album) catch {};
		setStr(self.allocator, &self.art, snapshot.art) catch {};
		self.playing = snapshot.playing;
		self.length_us = snapshot.length_us;
		self.position_us = snapshot.position_us;
		self.mutex.unlock(self.io);

		self.hub.publish();
		self.findPicture(arena.allocator(), snapshot.art);
	}

	fn findPicture(self: *Media, arena: Allocator, art: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const known = std.mem.eql(u8, self.shown, art);
		const old: ?[]const u8 = if (self.cached) arena.dupe(u8, self.picture) catch null else null;
		self.mutex.unlock(self.io);

		if (known) return;

		const remote = std.ascii.startsWithIgnoreCase(art, "https://") or std.ascii.startsWithIgnoreCase(art, "http://");
		const found = if (remote) self.fetchPicture(arena, art) else localPicture(arena, art);

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.shown, art) catch {};
		setStr(self.allocator, &self.picture, found) catch {};
		self.cached = remote and found.len > 0;
		self.mutex.unlock(self.io);

		self.hub.publish();

		if (old) |path| {
			if (!std.mem.eql(u8, path, found)) std.Io.Dir.cwd().deleteFile(self.io, path) catch {};
		}
	}

	fn fetchPicture(self: *Media, arena: Allocator, url: []const u8) []const u8 {
		const client = self.http orelse return "";
		const rel = std.fmt.allocPrint(arena, "media/{x:0>16}", .{std.hash.Wyhash.hash(0, url)}) catch return "";
		const path = paths.cacheFile(self.io, arena, rel);

		return (net.download(client, arena, url, path, std.time.ms_per_day, net.default_timeout_ms) catch null) orelse "";
	}

	fn names(self: *Media, arena: Allocator) []const [:0]const u8 {
		self.bus_mutex.lockUncancelable(self.io);
		defer self.bus_mutex.unlock(self.io);

		const got = self.bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", null) catch return &.{};
		defer got.deinit();

		var out: std.ArrayList([:0]const u8) = .empty;
		if (!got.enter('a', "s")) return &.{};

		while (got.text()) |name| {
			if (!std.mem.startsWith(u8, name, prefix)) continue;
			out.append(arena, arena.dupeSentinel(u8, name, 0) catch break) catch break;
		}

		sortmod.stable([:0]const u8, out.items, {}, struct {
			fn before(_: void, a: [:0]const u8, b: [:0]const u8) bool {
				return std.mem.lessThan(u8, a, b);
			}
		}.before);

		return out.items[0..@min(out.items.len, max_players)];
	}

	const Snapshot = struct {
		name: []const u8 = "",
		playing: bool = false,
		title: []const u8 = "",
		artist: []const u8 = "",
		album: []const u8 = "",
		art: []const u8 = "",
		length_us: i64 = 0,
		position_us: i64 = 0,
	};

	fn properties(self: *Media, arena: Allocator, name: [:0]const u8) ?Snapshot {
		self.bus_mutex.lockUncancelable(self.io);
		defer self.bus_mutex.unlock(self.io);

		const got = self.bus.call(name, bus_path, props_interface, "GetAll", player_interface) catch return null;
		defer got.deinit();

		var out = Snapshot{};
		read(got, arena, &out) catch return null;
		return out;
	}

	fn read(got: busmod.Reply, arena: Allocator, out: *Snapshot) !void {
		if (!got.enter('a', "{sv}")) return;
		defer got.exit();

		while (got.enter('e', "sv")) {
			defer got.exit();
			const key = got.text() orelse return;

			if (std.mem.eql(u8, key, "Metadata")) {
				if (!got.variant("a{sv}")) continue;
				defer got.exit();
				try read(got, arena, out);
			} else if (std.mem.eql(u8, key, "PlaybackStatus")) {
				out.playing = std.mem.eql(u8, got.variantText(), "Playing");
			} else if (std.mem.eql(u8, key, "Position")) {
				out.position_us = got.variantInteger();
			} else if (std.mem.eql(u8, key, "mpris:length")) {
				out.length_us = got.variantInteger();
			} else if (std.mem.eql(u8, key, "mpris:artUrl")) {
				out.art = try arena.dupe(u8, got.variantText());
			} else if (std.mem.eql(u8, key, "xesam:title")) {
				out.title = try arena.dupe(u8, got.variantText());
			} else if (std.mem.eql(u8, key, "xesam:album")) {
				out.album = try arena.dupe(u8, got.variantText());
			} else if (std.mem.eql(u8, key, "xesam:artist")) {
				if (!got.variant("as")) continue;
				defer got.exit();
				if (!got.enter('a', "s")) continue;
				defer got.exit();
				out.artist = try join(arena, got);
			} else got.skip();
		}
	}

	fn press(self: *Media, name: [:0]const u8, method: [*:0]const u8) bool {
		self.bus_mutex.lockUncancelable(self.io);
		defer self.bus_mutex.unlock(self.io);

		const got = self.bus.call(name, bus_path, player_interface, method, null) catch return false;
		got.deinit();
		return true;
	}

	pub fn action(self: *Media, what: []const u8) void {
		const method = actionMethod(what) orelse return;

		self.mutex.lockUncancelable(self.io);
		const name = self.allocator.dupeSentinel(u8, self.name, 0) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(name);

		if (name.len == 0) return;

		if (!self.press(name, method)) return;

		self.poll();
		self.quick.store(quick_checks, .release);
		self.runner.wake();
	}

	pub fn render(self: *Media, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const length = @divTrunc(@max(self.length_us, 0), 1_000_000);
		const at = if (self.length_us > 0) @min(@max(self.position_us, 0), self.length_us) else 0;
		const seconds = @divTrunc(at, 1_000_000);

		const out = Out{
			.name = self.name,
			.playing = self.playing,
			.title = self.title,
			.artist = self.artist,
			.album = self.album,
			.art = self.art,
			.picture = self.picture,
			.elapsed = timeText(arena, seconds),
			.total = timeText(arena, length),
			.percent = if (self.length_us > 0) 100.0 * @as(f64, @floatFromInt(at)) / @as(f64, @floatFromInt(self.length_us)) else 0,
			.known = self.length_us > 0,
			.wanted = self.playing or self.title.len > 0,
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

fn localPicture(arena: Allocator, art: []const u8) []const u8 {
	if (std.mem.startsWith(u8, art, "/")) return art;
	if (!std.ascii.startsWithIgnoreCase(art, "file:///")) return "";

	return std.Uri.percentDecodeInPlace(arena.dupe(u8, art["file://".len..]) catch return "");
}

fn actionMethod(what: []const u8) ?[*:0]const u8 {
	if (std.mem.eql(u8, what, "playPause")) return "PlayPause";
	if (std.mem.eql(u8, what, "next")) return "Next";
	if (std.mem.eql(u8, what, "previous")) return "Previous";
	return null;
}

fn join(arena: Allocator, reply: busmod.Reply) ![]const u8 {
	var out: std.ArrayList(u8) = .empty;

	while (reply.text()) |text| {
		if (text.len == 0) continue;

		if (out.items.len > 0) try out.appendSlice(arena, ", ");
		try out.appendSlice(arena, text);
	}

	return out.items;
}

fn timeText(arena: Allocator, seconds: i64) []const u8 {
	const total = @max(seconds, 0);
	const minutes = @divTrunc(total, 60);
	const rest = @mod(total, 60);

	if (minutes < 60) return std.fmt.allocPrint(arena, "{d}:{d:0>2}", .{ minutes, @as(u8, @intCast(rest)) }) catch "";

	return std.fmt.allocPrint(arena, "{d}:{d:0>2}:{d:0>2}", .{
		@divTrunc(minutes, 60),
		@as(u8, @intCast(@mod(minutes, 60))),
		@as(u8, @intCast(rest)),
	}) catch "";
}

test "time text matches the clock" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const inner = arena.allocator();

	try std.testing.expectEqualStrings("3:07", timeText(inner, 187));
	try std.testing.expectEqualStrings("0:00", timeText(inner, 0));
	try std.testing.expectEqualStrings("4:41", timeText(inner, 281));
	try std.testing.expectEqualStrings("1:02:03", timeText(inner, 3723));
	try std.testing.expectEqualStrings("0:00", timeText(inner, -4));
}

test "call routes media actions and rejects unknown methods" {
	const allocator = std.testing.allocator;
	var hub: Hub = .{ .allocator = allocator, .io = std.testing.io };
	const media = try Media.create(allocator, std.testing.io, &hub);
	defer {
		media.scratch.deinit();
		allocator.destroy(media);
	}

	for ([_][]const u8{ "playPause", "next", "previous" }) |method| {
		const reply = try media.call(method, .{ .object = .empty }, allocator);
		defer allocator.free(reply);
		try std.testing.expectEqualStrings("{\"ok\":true}", reply);
	}

	try std.testing.expectError(error.UnknownMethod, media.call("stop", .{ .object = .empty }, allocator));
}

test "a local picture is a plain path and anything else is none" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const inner = arena.allocator();

	try std.testing.expectEqualStrings("/tmp/a b.png", localPicture(inner, "file:///tmp/a%20b.png"));
	try std.testing.expectEqualStrings("/tmp/a%20b.png", localPicture(inner, "/tmp/a%20b.png"));
	try std.testing.expectEqualStrings("", localPicture(inner, "data:image/png;base64,AA=="));
	try std.testing.expectEqualStrings("", localPicture(inner, ""));
}

const Fake = struct {
	extern fn sd_bus_request_name(bus: *anyopaque, name: [*:0]const u8, flags: u64) c_int;
	extern fn sd_bus_process(bus: *anyopaque, out: *?*anyopaque) c_int;
	extern fn sd_bus_wait(bus: *anyopaque, usec: u64) c_int;
	extern fn sd_bus_send(bus: *anyopaque, message: *anyopaque, cookie: ?*u64) c_int;
	extern fn sd_bus_message_unref(message: *anyopaque) ?*anyopaque;
	extern fn sd_bus_message_get_member(message: *anyopaque) ?[*:0]const u8;
	extern fn sd_bus_message_new_method_return(call: *anyopaque, out: *?*anyopaque) c_int;
	extern fn sd_bus_message_append(message: *anyopaque, types: [*:0]const u8, ...) c_int;

	bus: busmod.Bus,
	stop: std.atomic.Value(bool) = .init(false),
	nexts: std.atomic.Value(u32) = .init(0),

	fn run(self: *Fake) void {
		const raw = self.bus.raw.?;
		while (!self.stop.load(.monotonic)) {
			var message: ?*anyopaque = null;
			if (sd_bus_process(raw, &message) == 0) _ = sd_bus_wait(raw, 20_000);
			const call = message orelse continue;
			defer _ = sd_bus_message_unref(call);
			const member = std.mem.span(sd_bus_message_get_member(call) orelse continue);

			var reply: ?*anyopaque = null;
			if (sd_bus_message_new_method_return(call, &reply) < 0) continue;
			defer _ = sd_bus_message_unref(reply.?);

			if (std.mem.eql(u8, member, "Next")) _ = self.nexts.fetchAdd(1, .monotonic);
			if (std.mem.eql(u8, member, "GetAll")) _ = sd_bus_message_append(reply.?, "a{sv}", @as(c_int, 4), "Rate", "d", @as(f64, 1), "Metadata", "a{sv}", @as(c_int, 5), "xesam:title", "s", "Come Down", "xesam:artist", "as", @as(c_int, 2), "Anderson .Paak", "Kendrick Lamar", "xesam:album", "i", @as(c_int, 7), "mpris:length", "t", @as(u64, 187_000_000), "mpris:artUrl", "s", "file:///a.png", "Position", "x", @as(i64, 61_000_000), "PlaybackStatus", "s", "Playing");
			_ = sd_bus_send(raw, reply.?, null);
		}
	}
};

test "a player on the bus is read and controlled over one connection" {
	const allocator = std.testing.allocator;
	const io = std.testing.io;
	const socket = "/tmp/yudae-media-test-bus";
	std.Io.Dir.cwd().deleteFile(io, socket) catch {};
	defer std.Io.Dir.cwd().deleteFile(io, socket) catch {};

	var daemon = exec.spawn(io, .{ .argv = &.{ "dbus-daemon", "--session", "--nofork", "--address=unix:path=" ++ socket }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.SkipZigTest;
	defer daemon.kill(io);

	var fake = Fake{ .bus = .{ .address = "unix:path=" ++ socket } };
	defer fake.bus.close();
	for (0..100) |_| {
		const reply = fake.bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetId", null) catch {
			sleep.ms(20);
			continue;
		};
		reply.deinit();
		break;
	} else return error.NoBus;
	try std.testing.expect(Fake.sd_bus_request_name(fake.bus.raw.?, prefix ++ "fake", 0) >= 0);

	const thread = try std.Thread.spawn(.{}, Fake.run, .{&fake});
	defer thread.join();
	defer fake.stop.store(true, .monotonic);

	var hub: Hub = .{ .allocator = allocator, .io = io };
	const media = try Media.create(allocator, io, &hub);
	media.bus.address = "unix:path=" ++ socket;
	defer {
		media.bus.close();
		hub.deinit();
		media.scratch.deinit();
		for ([_][]u8{ media.name, media.title, media.artist, media.album, media.art, media.signature, media.shown, media.picture }) |text| allocator.free(text);
		allocator.destroy(media);
	}

	media.action("next");
	try std.testing.expectEqual(@as(u32, 0), fake.nexts.load(.monotonic));

	media.poll();
	try std.testing.expectEqualStrings(prefix ++ "fake", media.name);
	try std.testing.expectEqualStrings("Come Down", media.title);
	try std.testing.expectEqualStrings("Anderson .Paak, Kendrick Lamar", media.artist);
	try std.testing.expectEqualStrings("", media.album);
	try std.testing.expectEqualStrings("file:///a.png", media.art);
	try std.testing.expectEqual(@as(i64, 187_000_000), media.length_us);
	try std.testing.expectEqual(@as(i64, 61_000_000), media.position_us);
	try std.testing.expect(media.playing);

	const raw = media.bus.raw;
	try std.testing.expectEqual(looper.Next{ .after = playing_ms }, media.tick());
	media.action("next");
	for (0..quick_checks) |_| try std.testing.expectEqual(looper.Next{ .after = quick_ms }, media.tick());
	try std.testing.expectEqual(looper.Next{ .after = playing_ms }, media.tick());
	try std.testing.expectEqual(@as(u32, 1), fake.nexts.load(.monotonic));
	try std.testing.expectEqual(raw, media.bus.raw);
}

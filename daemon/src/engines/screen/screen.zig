const std = @import("std");
const json = @import("../../lib/text/json.zig");
const sock = @import("../../lib/sys/sock.zig");
const capture = @import("../../lib/desktop/capture.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const space = @import("../../lib/input/space.zig");
const stage = @import("../../services/stage.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const Wanted = extern struct {
	in_w: c_int,
	in_h: c_int,
	w: c_int,
	h: c_int,
	fps: c_int,
	bitrate: i64,
	h264: c_int,
	sharp: c_int,
};

const Encoder = opaque {};
extern fn enc_open(wish: *const Wanted) ?*Encoder;
extern fn enc_name(e: *Encoder) [*:0]const u8;
extern fn enc_picture(e: *Encoder, px: [*]const u8, at: i64, key: c_int, out: *[*]const u8, len: *usize, is_key: *c_int) c_int;
extern fn enc_bitrate(e: *Encoder, bitrate: i64) void;
extern fn enc_close(e: *Encoder) void;

const least_rate = 300_000;
const most_rate = 200_000_000;
const usual_rate = 10_000_000;
const usual_most = 3;

pub const Wish = struct {
	output: []const u8 = "",
	width: i64 = 0,
	height: i64 = 0,
	fps: i64 = 60,
	rate: i64 = usual_rate,
	most: i64 = usual_most,
	h264: bool = false,
	sharp: bool = false,
	window: stage.Size = .of(0, 0),

	pub fn read(value: json.Value) Wish {
		const window = json.list(json.field(value, "window"));
		return .{
			.output = json.textAt(value, "output"),
			.width = std.math.clamp(json.integer(json.field(value, "width")), 0, 7680),
			.height = std.math.clamp(json.integer(json.field(value, "height")), 0, 4320),
			.fps = within(value, "fps", 60, 1, 240),
			.rate = within(value, "rate", usual_rate, least_rate, most_rate),
			.most = within(value, "most", usual_most, 1, 32),
			.h264 = json.flag(value, "h264"),
			.sharp = json.flag(value, "sharp"),
			.window = if (window.len == 2) .of(json.integer(window[0]), json.integer(window[1])) else .of(0, 0),
		};
	}
};

fn bounded(found: i64, usual: i64, low: i64, high: i64) i64 {
	return if (found == 0) usual else std.math.clamp(found, low, high);
}

fn within(value: json.Value, name: []const u8, usual: i64, low: i64, high: i64) i64 {
	return bounded(json.integer(json.field(value, name)), usual, low, high);
}

pub fn fit(in_w: i64, in_h: i64, w: i64, h: i64) [2]i64 {
	if (w <= 0 or h <= 0 or (in_w <= w and in_h <= h)) return .{ even(in_w), even(in_h) };
	return if (in_w * h > in_h * w) .{ even(w), even(@divTrunc(in_h * w, in_w)) } else .{ even(@divTrunc(in_w * h, in_h)), even(h) };
}

fn even(n: i64) i64 {
	return @max(2, n - @mod(n, 2));
}

const Control = struct {
	sent: std.atomic.Value(i64) = .init(0),
	done: std.atomic.Value(i64) = .init(0),
	most: std.atomic.Value(i64),
	rate: std.atomic.Value(i64),
	key: std.atomic.Value(bool) = .init(true),
	over: std.atomic.Value(bool) = .init(false),

	fn full(self: *Control) bool {
		return self.sent.load(.monotonic) - self.done.load(.monotonic) >= self.most.load(.monotonic);
	}

	fn hear(self: *Control, value: json.Value) void {
		if (json.field(value, "done")) |done| {
			const last = json.integer(done);
			if (last <= self.sent.load(.monotonic)) _ = self.done.fetchMax(last, .monotonic);
		}
		if (json.flag(value, "key")) self.key.store(true, .monotonic);
		if (json.field(value, "rate")) |rate| self.rate.store(bounded(json.integer(rate), usual_rate, least_rate, most_rate), .monotonic);
		if (json.field(value, "most")) |most| self.most.store(bounded(json.integer(most), usual_most, 1, 32), .monotonic);
	}

	fn listen(self: *Control, allocator: Allocator) void {
		defer self.over.store(true, .monotonic);
		var buffer: [4096]u8 = undefined;
		var lines: sock.Connection = .{ .fd = 0, .buffer = &buffer };
		while (lines.readLine() catch null) |line| {
			const parsed = json.parse(allocator, line) catch continue;
			defer parsed.deinit();
			self.hear(parsed.value);
		}
	}
};

fn micros(io: Io) i64 {
	return @intCast(@divTrunc(Io.Clock.now(.awake, io).nanoseconds, 1000));
}

fn say(comptime format: []const u8, args: anytype) !void {
	var text: [2048]u8 = undefined;
	try sock.writeAll(1, try std.fmt.bufPrint(&text, format ++ "\n", args));
}

pub fn main(io: Io, allocator: Allocator, args: []const []const u8) !void {
	const parsed = try json.parse(allocator, if (args.len > 0) args[0] else "{}");
	defer parsed.deinit();
	const wish = Wish.read(parsed.value);
	run(io, allocator, wish) catch |err| {
		say("{{\"trouble\":\"{t}\"}}", .{err}) catch {};
		return err;
	};
}

/// The monitors to choose from, as JSON. Empty when they can't be read, so the picture still comes.
fn names(allocator: Allocator, monitors: []const json.Value) ![]u8 {
	var out: Io.Writer.Allocating = .init(allocator);
	defer out.deinit();
	try out.writer.writeByte('[');
	for (monitors) |monitor| {
		const name = json.textAt(monitor, "name");
		if (std.mem.eql(u8, name, stage.spare)) continue;
		if (out.written().len > 1) try out.writer.writeByte(',');
		try json.encodeText(&out.writer, name);
	}
	try out.writer.writeByte(']');
	return out.toOwnedSlice();
}

const pointer_ms = 33;
const area_looks = 30;
const look_ms = 1000;
const around = 32;

/// Tells where the pointer is when the pictures do not show it.
const Pointer = struct {
	io: Io,
	allocator: Allocator,
	output: []const u8,
	out: *Io.Mutex,
	over: std.atomic.Value(bool) = .init(false),
	apart: bool = false,

	fn follow(self: *Pointer) void {
		var area: ?space.Area = null;
		var told: ?[2]f64 = null;
		var asked: ?[2]f64 = null;
		var looks: u32 = 0;
		while (!self.over.load(.monotonic)) : (looks +%= 1) {
			const slow = looks % area_looks == 0;
			if (slow) area = self.place() catch null;
			const at = if (area) |a| self.spot(a) catch null else null;
			if (slow and !self.apart and at != null and !std.meta.eql(at, asked)) {
				if (self.look(at.?) catch null) |apart| {
					self.apart = apart;
					asked = at;
				}
			}
			const news = if (self.apart) at else null;
			if (!std.meta.eql(news, told)) {
				self.tell(news) catch return;
				told = news;
			}
			self.io.sleep(.fromMilliseconds(pointer_ms), .awake) catch return;
		}
	}

	fn place(self: *Pointer) !space.Area {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const all = try json.parse(arena.allocator(), try hypr.request(self.io, arena.allocator(), "j/monitors"));
		return space.chosen(json.list(all.value), self.output);
	}

	fn spot(self: *Pointer, area: space.Area) !?[2]f64 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const at = try json.parse(arena.allocator(), try hypr.request(self.io, arena.allocator(), "j/cursorpos"));
		return space.within(area, json.numberAt(at.value, "x"), json.numberAt(at.value, "y"));
	}

	fn look(self: *Pointer, at: [2]f64) !?bool {
		var shots: [3]capture.Image = undefined;
		var made: usize = 0;
		defer for (shots[0..made]) |shot| shot.deinit(self.allocator);
		for (&shots, [_]bool{ false, true, false }) |*shot, cursor| {
			shot.* = try capture.output(self.allocator, self.output, cursor, look_ms);
			made += 1;
		}
		const a, const b, const c = shots;
		if (a.width != b.width or a.height != b.height or a.width != c.width or a.height != c.height) return null;
		return separate(a.pixels, b.pixels, c.pixels, a.width, a.height, at);
	}

	fn tell(self: *Pointer, at: ?[2]f64) !void {
		self.out.lockUncancelable(self.io);
		defer self.out.unlock(self.io);
		if (at) |p| try say("{{\"pointer\":[{d:.5},{d:.5}]}}", .{ p[0], p[1] }) else try say("{{\"pointer\":null}}", .{});
	}
};

/// Hyprland may paint the pointer into every picture, also when it says that it does not. A picture asked for with the
/// pointer differs from one without it only when it is apart. Null when the place itself changed meanwhile.
fn separate(without: []const u8, with: []const u8, again: []const u8, w: usize, h: usize, at: [2]f64) ?bool {
	const x: usize = @intFromFloat(at[0] * @as(f64, @floatFromInt(w)));
	const y: usize = @intFromFloat(at[1] * @as(f64, @floatFromInt(h)));
	const left = x -| around;
	const right = @min(w, x + around);
	const stride = without.len / h;
	const pixel = stride / w;
	var differs = false;
	for (y -| around..@min(h, y + around)) |row| {
		const from = row * stride + left * pixel;
		const to = row * stride + right * pixel;
		if (!std.mem.eql(u8, without[from..to], again[from..to])) return null;
		if (!std.mem.eql(u8, without[from..to], with[from..to])) differs = true;
	}
	return differs;
}

test "a pointer that is in the picture is not told a second time" {
	const w = 100;
	const empty: [w * w * 4]u8 = @splat(7);
	var arrow = empty;
	arrow[(50 * w + 50) * 4] = 255;
	const at = [2]f64{ 0.5, 0.5 };
	try std.testing.expectEqual(@as(?bool, true), separate(&empty, &arrow, &empty, w, w, at));
	try std.testing.expectEqual(@as(?bool, false), separate(&arrow, &arrow, &arrow, w, w, at));
	try std.testing.expectEqual(@as(?bool, null), separate(&empty, &arrow, &arrow, w, w, at));
	try std.testing.expectEqual(@as(?bool, false), separate(&empty, &arrow, &empty, w, w, .{ 0, 0 }));
}

/// A picture made while things move is rough. This many more of the same one make it sharp.
const sharpen = 4;

/// How often it is asked whether the monitor on show is still the right one.
const watch_us = 1_000_000;

const Scene = struct { output: []u8, names: []u8 };

fn scene(io: Io, allocator: Allocator, wanted: []const u8, except: []const u8) !?Scene {
	const text = try hypr.request(io, allocator, "j/monitors");
	defer allocator.free(text);
	const parsed = try json.parse(allocator, text);
	defer parsed.deinit();
	const output = try allocator.dupe(u8, stage.lit(json.list(parsed.value), wanted, except) orelse return null);
	errdefer allocator.free(output);
	return .{ .output = output, .names = try names(allocator, json.list(parsed.value)) };
}

fn run(io: Io, allocator: Allocator, wish: Wish) !void {
	var control: Control = .{ .most = .init(wish.most), .rate = .init(wish.rate) };
	const ears = try std.Thread.spawn(.{}, Control.listen, .{ &control, allocator });
	ears.detach();
	var spare: ?stage.Spare = null;
	defer if (spare) |*s| s.end(io);
	while (!control.over.load(.monotonic)) {
		if (spare) |*s| {
			s.end(io);
			spare = null;
		}
		const found = try scene(io, allocator, wish.output, "") orelse up: {
			spare = try stage.Spare.start(io, allocator, wish.window);
			break :up try scene(io, allocator, stage.spare, "") orelse return error.NoMonitor;
		};
		defer allocator.free(found.output);
		defer allocator.free(found.names);
		try show(io, allocator, wish, &control, found, spare != null);
	}
}

/// Whether another monitor should be on show: this one went dark, or a real one is lit again.
fn stale(io: Io, allocator: Allocator, on: []const u8, alone: bool) bool {
	const now = (scene(io, allocator, on, if (alone) on else "") catch return false) orelse return !alone;
	defer allocator.free(now.output);
	defer allocator.free(now.names);
	return !std.mem.eql(u8, now.output, on);
}

fn show(io: Io, allocator: Allocator, wish: Wish, control: *Control, found: Scene, alone: bool) !void {
	const all = found.names;
	var looked = micros(io);
	var live = try capture.Live.open(allocator, found.output);
	defer live.close();
	var output: Io.Writer.Allocating = .init(allocator);
	defer output.deinit();
	try json.encodeText(&output.writer, live.shown());
	var out: Io.Mutex = .init;
	var pointer: Pointer = .{ .io = io, .allocator = allocator, .output = live.shown(), .out = &out };
	const follower = try std.Thread.spawn(.{}, Pointer.follow, .{&pointer});
	defer {
		pointer.over.store(true, .monotonic);
		follower.join();
	}
	var encoder: ?*Encoder = null;
	defer if (encoder) |e| enc_close(e);
	var rate = wish.rate;
	var due: i64 = 0;
	const step = @divTrunc(1_000_000, wish.fps);
	var last: capture.Live.Shot = undefined;
	var again: u8 = 0;

	while (!control.over.load(.monotonic)) {
		const now = micros(io);
		if (now - looked > watch_us) {
			looked = now;
			if (stale(io, allocator, live.shown(), alone)) return;
		}
		if (now < due) try io.sleep(.fromMicroseconds(due - now), .awake);
		if (control.full()) {
			try io.sleep(.fromMilliseconds(1), .awake);
			continue;
		}
		const shot = switch (live.next(if (again > 0) 30 else 100) catch |err| return if (stale(io, allocator, live.shown(), alone)) {} else err) {
			.nothing => still: {
				if (again == 0) continue;
				again -= 1;
				break :still last;
			},
			.resized => {
				if (encoder) |e| enc_close(e);
				encoder = null;
				again = 0;
				continue;
			},
			.picture => |shot| new: {
				last = shot;
				again = sharpen;
				break :new shot;
			},
		};
		const at = micros(io);
		due = @max(due + step, at - step);
		const e = encoder orelse blk: {
			const size = fit(shot.w, shot.h, wish.width, wish.height);
			rate = control.rate.load(.monotonic);
			const made = enc_open(&.{ .in_w = shot.w, .in_h = shot.h, .w = @intCast(size[0]), .h = @intCast(size[1]), .fps = @intCast(wish.fps), .bitrate = rate, .h264 = @intFromBool(wish.h264), .sharp = @intFromBool(wish.sharp) }) orelse return error.NoEncoder;
			encoder = made;
			control.key.store(true, .monotonic);
			out.lockUncancelable(io);
			defer out.unlock(io);
			try say("{{\"screen\":{{\"w\":{d},\"h\":{d},\"full_w\":{d},\"full_h\":{d},\"by\":\"{s}\",\"output\":{s},\"names\":{s}}}}}", .{ size[0], size[1], shot.w, shot.h, enc_name(made), output.written(), all });
			break :blk made;
		};
		const wanted = control.rate.load(.monotonic);
		if (wanted != rate) {
			rate = wanted;
			enc_bitrate(e, rate);
		}
		var bytes: [*]const u8 = undefined;
		var len: usize = 0;
		var key: c_int = 0;
		const got = enc_picture(e, shot.px, at, @intFromBool(control.key.swap(false, .monotonic)), &bytes, &len, &key);
		if (got < 0) return error.EncoderFailed;
		if (got == 0) continue;
		const n = control.sent.fetchAdd(1, .monotonic) + 1;
		out.lockUncancelable(io);
		defer out.unlock(io);
		try say("{{\"picture\":{{\"n\":{d},\"at\":{d},\"took\":{d},\"key\":{},\"len\":{d}}}}}", .{ n, at, micros(io) - at, key != 0, len });
		try sock.writeAll(1, bytes[0..len]);
	}
}

test "a picture keeps its shape, never grows and has even sides" {
	try std.testing.expectEqual([2]i64{ 1920, 1080 }, fit(2560, 1440, 1920, 1080));
	try std.testing.expectEqual([2]i64{ 1280, 720 }, fit(1280, 720, 1920, 1080));
	try std.testing.expectEqual([2]i64{ 1920, 802 }, fit(3440, 1440, 1920, 1080));
	try std.testing.expectEqual([2]i64{ 606, 1080 }, fit(1080, 1921, 1920, 1080));
	try std.testing.expectEqual([2]i64{ 1366, 766 }, fit(1366, 767, 0, 0));
}

test "the virtual monitor is as big as the window that shows it" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectEqual(stage.Size{ .w = 1500, .h = 900 }, Wish.read((try json.parse(a, "{\"width\":1280,\"window\":[1501,900]}")).value).window);
	try std.testing.expectEqual(stage.Size{ .w = 1920, .h = 1080 }, Wish.read((try json.parse(a, "{\"width\":1280,\"window\":3}")).value).window);
}

test "the monitors are named for the picker" {
	const parsed = try json.parse(std.testing.allocator, "[{\"name\":\"DP-1\",\"id\":0},{\"name\":\"DOME-2\"},{\"name\":\"HDMI-A-1\"}]");
	defer parsed.deinit();
	const got = try names(std.testing.allocator, json.list(parsed.value));
	defer std.testing.allocator.free(got);
	try std.testing.expectEqualStrings("[\"DP-1\",\"HDMI-A-1\"]", got);
}

test "no picture is made while too many are on their way" {
	const a = std.testing.allocator;
	var control: Control = .{ .most = .init(2), .rate = .init(1) };
	const Said = struct {
		fn hear(to: *Control, text: []const u8) !void {
			const parsed = try json.parse(a, text);
			defer parsed.deinit();
			to.hear(parsed.value);
		}
	};
	control.sent.store(2, .monotonic);
	try std.testing.expect(control.full());
	try Said.hear(&control, "{\"done\":9}");
	try std.testing.expect(control.full());
	try Said.hear(&control, "{\"done\":1,\"rate\":5}");
	try std.testing.expect(!control.full());
	try std.testing.expectEqual(@as(i64, least_rate), control.rate.load(.monotonic));
	try Said.hear(&control, "{\"most\":1}");
	try std.testing.expect(control.full());
}

test "a picture is made and read as a key when asked" {
	const wish: Wanted = .{ .in_w = 320, .in_h = 200, .w = 160, .h = 100, .fps = 60, .bitrate = 1_000_000, .h264 = 1, .sharp = 0 };
	const e = enc_open(&wish) orelse return error.SkipZigTest;
	defer enc_close(e);
	const px = try std.testing.allocator.alloc(u8, 320 * 200 * 4);
	defer std.testing.allocator.free(px);
	@memset(px, 90);
	var bytes: [*]const u8 = undefined;
	var len: usize = 0;
	for ([_]c_int{ 1, 0, 1, 0 }, 0..) |key, i| {
		var is: c_int = -1;
		try std.testing.expectEqual(@as(c_int, 1), enc_picture(e, px.ptr, @intCast(i * 16_000), key, &bytes, &len, &is));
		try std.testing.expect(len > 0);
		try std.testing.expectEqual(key, is);
		if (key == 0) try std.testing.expect(len < 1_000_000 / 60 / 8 / 2);
	}
}

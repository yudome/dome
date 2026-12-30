const std = @import("std");
const linux = std.os.linux;
const exec = @import("../lib/sys/exec.zig");
const fmt = @import("../lib/text/fmt.zig");
const json = @import("../lib/text/json.zig");
const pathmod = @import("../lib/sys/proc.zig");
const sock = @import("../lib/sys/sock.zig");
const looper = @import("loop.zig");
const Settings = @import("settings.zig").Settings;

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Use = enum { chat, confirm, watch, dictation, launcher, captions, hear, notes, file, remote };

fn isOutput(use: Use) bool {
	return use == .captions or use == .hear;
}
pub const Phase = enum { idle, starting, listening, paused, reading };

pub const Event = union(enum) {
	partial: []const u8,
	final: []const u8,
	heard: struct { text: []const u8, at: i64 },
	failed: []const u8,
	ended,
	changed,
};

pub const Sink = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque, id: u64, event: Event) void,
};

pub const Options = struct {
	use: Use,
	hold: bool = false,
	silence_ms: i64 = 0,
	wait_ms: i64 = 8000,
	language: []const u8 = "",
	output: bool = false,
	device: []const u8 = "",
};

pub const Status = struct {
	use: ?Use = null,
	phase: Phase = .idle,
	level: f64 = 0,
	loaded: bool = false,
	hearing: bool = false,
};

const Live = struct { id: u64, use: Use, sink: Sink, phase: Phase = .starting, level: f64 = 0 };
const File = struct { id: u64, sink: Sink };

pub const Spawn = *const fn (io: Io, arena: Allocator) anyerror!std.process.Child;

pub const Speech = struct {
	allocator: Allocator,
	io: Io,
	spawn: Spawn = worker,
	idle_ms: i64 = 300_000,
	mutex: Io.Mutex = .init,
	write_mutex: Io.Mutex = .init,
	input: ?Io.File = null,
	generation: u64 = 0,
	next: u64 = 0,
	live: ?Live = null,
	out: ?Live = null,
	files: std.ArrayList(File) = .empty,
	used_ms: i64 = 0,
	loop: looper.Loop = .{ .interval_ms = 5000, .first_ms = 5000 },

	pub fn start(self: *Speech) !void {
		const thread = try std.Thread.spawn(.{}, tend, .{self});
		thread.detach();
	}

	fn tend(self: *Speech) void {
		self.loop.run(Speech, self, tick);
	}

	fn tick(self: *Speech) looper.Next {
		self.unloadIdle(fmt.nowMs(self.io));
		return .ok;
	}

	pub fn touch(self: *Speech) void {
		self.lock();
		defer self.unlock();
		self.used_ms = fmt.nowMs(self.io);
	}

	pub fn status(self: *Speech) Status {
		self.lock();
		defer self.unlock();
		const hearing = if (self.out) |out| out.use == .hear else false;
		const live = self.live orelse self.out orelse return .{ .loaded = self.input != null };
		return .{ .use = live.use, .phase = live.phase, .level = live.level, .loaded = self.input != null, .hearing = hearing };
	}

	pub fn listen(self: *Speech, options: Options, sink: Sink) !u64 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const hint = try Hint.load(self.io, a, options.language);

		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		self.lock();
		const output = options.output or isOutput(options.use);
		const old = if (output) self.out else self.live;
		if (old) |live| {
			const higher = if (output) rankOut(options.use) > rankOut(live.use) else rank(options.use) > rank(live.use);
			if (!higher) {
				self.unlock();
				return error.MicrophoneBusy;
			}
		}
		self.unlock();
		try self.ensure(a);
		self.lock();
		self.next += 1;
		const id = self.next;
		const fresh = Live{ .id = id, .use = options.use, .sink = sink };
		if (output) self.out = fresh else self.live = fresh;
		self.used_ms = fmt.nowMs(self.io);
		self.unlock();
		if (old) |live| live.sink.run(live.sink.ctx, live.id, .ended);
		const silence = if (options.silence_ms > 0) options.silence_ms else hint.silence_ms;
		self.send(a, .{ .start = .{
			.id = id, .hold = options.hold, .live = options.use == .captions, .silence = seconds(silence), .wait = seconds(options.wait_ms), .max = @as(f64, 600),
			.device = if (output) "" else if (options.device.len > 0) options.device else hint.device, .output = output, .lang = hint.language, .langs = hint.languages, .words = hint.words,
		} }) catch |err| {
			_ = self.take(id);
			return err;
		};
		return id;
	}

	pub fn transcribe(self: *Speech, path: []const u8, language: []const u8, sink: Sink) !u64 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const hint = try Hint.load(self.io, a, language);
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		try self.ensure(a);
		self.lock();
		self.next += 1;
		const id = self.next;
		self.files.append(self.allocator, .{ .id = id, .sink = sink }) catch |err| {
			self.unlock();
			return err;
		};
		self.unlock();
		self.send(a, .{ .file = .{ .id = id, .path = path, .lang = hint.language, .langs = hint.languages, .words = hint.words } }) catch |err| {
			_ = self.takeFile(id);
			return err;
		};
		return id;
	}

	pub fn warm(self: *Speech) !void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		self.used_ms = fmt.nowMs(self.io);
		try self.ensure(arena.allocator());
	}

	pub fn finish(self: *Speech, id: u64) void {
		self.tell(id, "stop");
	}

	pub fn pause(self: *Speech, id: u64) void {
		self.tell(id, "pause");
	}

	pub fn unpause(self: *Speech, id: u64) void {
		self.tell(id, "resume");
	}

	pub fn cancel(self: *Speech, id: u64) void {
		self.tell(id, "cancel");
		if (self.take(id) == null) _ = self.takeFile(id);
	}

	pub fn current(self: *Speech, use: ?Use) ?u64 {
		self.lock();
		defer self.unlock();
		if (self.live) |live| if (use == null or live.use == use.?) return live.id;
		if (self.out) |live| if (use == null or live.use == use.?) return live.id;
		return null;
	}

	pub fn halt(self: *Speech) void {
		self.haltWith(false);
	}

	pub fn haltLupa(self: *Speech) void {
		self.haltWith(true);
	}

	fn haltWith(self: *Speech, keep_captions: bool) void {
		var ids: [2]?u64 = .{ null, null };
		self.lock();
		if (self.live) |live| ids[0] = live.id;
		if (self.out) |live| if (!keep_captions or live.use != .captions) {
			ids[1] = live.id;
		};
		self.unlock();
		for (ids) |maybe| {
			const id = maybe orelse continue;
			self.tell(id, "cancel");
			if (self.take(id)) |live| live.sink.run(live.sink.ctx, id, .ended);
		}
	}

	fn tell(self: *Speech, id: u64, comptime verb: []const u8) void {
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		var buffer: [64]u8 = undefined;
		const file = self.input orelse return;
		const line = std.fmt.bufPrint(&buffer, "{{\"" ++ verb ++ "\":{d}}}\n", .{id}) catch return;
		sock.writeAll(file.handle, line) catch {};
	}

	fn send(self: *Speech, a: Allocator, order: anytype) !void {
		const file = self.input orelse return error.SpeechStopped;
		sock.writeAll(file.handle, try std.fmt.allocPrint(a, "{f}\n", .{std.json.fmt(order, .{})})) catch return error.SpeechStopped;
	}

	fn ensure(self: *Speech, a: Allocator) !void {
		if (self.input != null) return;
		var child = try self.spawn(self.io, a);
		self.lock();
		self.generation += 1;
		self.input = child.stdin;
		child.stdin = null;
		const generation = self.generation;
		self.unlock();
		const thread = std.Thread.spawn(.{}, read, .{ self, child, generation }) catch |err| {
			self.drop();
			child.kill(self.io);
			return err;
		};
		thread.detach();
	}

	fn drop(self: *Speech) void {
		self.lock();
		defer self.unlock();
		if (self.input) |file| file.close(self.io);
		self.input = null;
	}

	fn read(self: *Speech, spawned: std.process.Child, generation: u64) void {
		var child = spawned;
		defer _ = child.wait(self.io) catch {};
		const buffer = self.allocator.alloc(u8, 1024 * 1024) catch return;
		defer self.allocator.free(buffer);
		var lines: sock.Connection = .{ .fd = child.stdout.?.handle, .buffer = buffer };
		while (lines.readLine() catch null) |line| self.apply(line);

		self.write_mutex.lockUncancelable(self.io);
		const mine = self.generation == generation;
		if (mine) self.drop();
		self.write_mutex.unlock(self.io);
		if (mine) self.failAll("Speech stopped");
	}

	fn failAll(self: *Speech, why: []const u8) void {
		self.lock();
		const live = self.live;
		const out = self.out;
		self.live = null;
		self.out = null;
		var files = self.files;
		self.files = .empty;
		self.unlock();
		defer files.deinit(self.allocator);
		if (live) |one| one.sink.run(one.sink.ctx, one.id, .{ .failed = why });
		if (out) |one| one.sink.run(one.sink.ctx, one.id, .{ .failed = why });
		for (files.items) |file| file.sink.run(file.sink.ctx, file.id, .{ .failed = why });
	}

	fn apply(self: *Speech, line: []const u8) void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const value = (json.parse(arena.allocator(), line) catch return).value;
		const id: u64 = @intCast(@max(0, json.integer(json.field(value, "id"))));
		const text = json.textAt(value, "text");
		const kind = std.meta.stringToEnum(enum { ready, listening, paused, reading, level, partial, final, ended, @"error" }, json.textAt(value, "ev")) orelse return;
		switch (kind) {
			.ready => {},
			.listening => self.phase(id, .listening),
			.paused => self.phase(id, .paused),
			.reading => self.phase(id, .reading),
			.level => {
				self.lock();
				const sink = if (self.live) |*live| blk: {
					if (live.id != id) break :blk null;
					live.level = json.numberAt(value, "v");
					break :blk live.sink;
				} else if (self.out) |*live| blk: {
					if (live.id != id) break :blk null;
					live.level = json.numberAt(value, "v");
					break :blk live.sink;
				} else null;
				self.unlock();
				if (sink) |s| s.run(s.ctx, id, .changed);
			},
			.partial => if (self.sinkOf(id)) |sink| sink.run(sink.ctx, id, .{ .partial = text }),
			.final => if (self.close(id)) |live| {
				if (live.use == .hear) {
					const at = json.integer(json.field(value, "at"));
					live.sink.run(live.sink.ctx, id, .{ .heard = .{ .text = text, .at = at } });
				} else live.sink.run(live.sink.ctx, id, .{ .final = text });
			},
			.ended => if (self.close(id)) |live| live.sink.run(live.sink.ctx, id, .ended),
			.@"error" => if (id == 0) self.failAll(explain(text)) else if (self.close(id)) |live| live.sink.run(live.sink.ctx, id, .{ .failed = explain(text) }),
		}
	}

	fn phase(self: *Speech, id: u64, next: Phase) void {
		self.lock();
		var sink: ?Sink = null;
		if (self.live) |*live| if (live.id == id) {
			live.phase = next;
			live.level = 0;
			sink = live.sink;
		};
		if (self.out) |*live| if (live.id == id) {
			live.phase = next;
			live.level = 0;
			sink = live.sink;
		};
		self.unlock();
		if (sink) |s| s.run(s.ctx, id, .changed);
	}

	fn sinkOf(self: *Speech, id: u64) ?Sink {
		self.lock();
		defer self.unlock();
		if (self.live) |live| if (live.id == id) return live.sink;
		if (self.out) |live| if (live.id == id) return live.sink;
		for (self.files.items) |file| if (file.id == id) return file.sink;
		return null;
	}

	fn close(self: *Speech, id: u64) ?Live {
		if (self.take(id)) |live| return live;
		if (self.takeFile(id)) |sink| return .{ .id = id, .use = .file, .sink = sink };
		return null;
	}

	fn take(self: *Speech, id: u64) ?Live {
		self.lock();
		defer self.unlock();
		if (self.live) |live| if (live.id == id) {
			self.live = null;
			self.used_ms = fmt.nowMs(self.io);
			return live;
		};
		if (self.out) |live| if (live.id == id) {
			self.out = null;
			self.used_ms = fmt.nowMs(self.io);
			return live;
		};
		return null;
	}

	fn takeFile(self: *Speech, id: u64) ?Sink {
		self.lock();
		defer self.unlock();
		for (self.files.items, 0..) |file, index| if (file.id == id) {
			_ = self.files.orderedRemove(index);
			self.used_ms = fmt.nowMs(self.io);
			return file.sink;
		};
		return null;
	}

	pub fn unloadIdle(self: *Speech, now: i64) void {
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		self.lock();
		const idle = self.input != null and self.live == null and self.out == null and self.files.items.len == 0 and now - self.used_ms >= self.idle_ms;
		self.unlock();
		if (idle) self.drop();
	}

	fn lock(self: *Speech) void {
		self.mutex.lockUncancelable(self.io);
	}

	fn unlock(self: *Speech) void {
		self.mutex.unlock(self.io);
	}
};

fn rank(use: Use) u8 {
	return switch (use) {
		.watch => 0,
		.captions => 1,
		.confirm => 3,
		else => 2,
	};
}

fn rankOut(use: Use) u8 {
	return switch (use) {
		.hear => 1,
		else => 2,
	};
}

fn seconds(ms: i64) f64 {
	return @as(f64, @floatFromInt(ms)) / 1000;
}

fn explain(code: []const u8) []const u8 {
	const known = [_][2][]const u8{
		.{ "NoMicrophone", "No microphone found" },
		.{ "NoSpeechModel", "The speech model could not be loaded" },
		.{ "NoFile", "That file does not exist" },
		.{ "NoDecoder", "ffmpeg is needed to read this file" },
		.{ "BadAudio", "That file has no readable audio" },
	};
	for (known) |pair| if (std.mem.eql(u8, pair[0], code)) return pair[1];
	return "Speech recognition failed";
}

const Hint = struct {
	language: []const u8 = "auto",
	languages: []const []const u8 = &.{ "en", "es" },
	words: []const u8 = "",
	device: []const u8 = "",
	silence_ms: i64 = 900,

	fn load(io: Io, a: Allocator, language: []const u8) !Hint {
		var hint: Hint = .{};
		if (Settings.load(io, a)) |cfg| {
			defer cfg.deinit();
			if (cfg.text("speechLanguage", a)) |value| hint.language = value;
			const languages = cfg.list("speechLanguages", a) catch &.{};
			if (languages.len > 0) hint.languages = languages;
			hint.words = std.mem.join(a, ", ", cfg.list("speechVocabulary", a) catch &.{}) catch "";
			if (cfg.text("speechDevice", a)) |value| hint.device = value;
			hint.silence_ms = cfg.int("speechSilenceMs", hint.silence_ms);
		}
		if (language.len > 0) hint.language = language;
		return hint;
	}
};

fn worker(io: Io, a: Allocator) !std.process.Child {
	const cfg = Settings.load(io, a) orelse return error.NoSpeechModel;
	defer cfg.deinit();
	const home = pathmod.home(io, a);
	const model = try pathmod.expand(a, home, cfg.text("speechModel", a) orelse "");
	if (!pathmod.exists(io, model)) return error.NoSpeechModel;
	const program = try pathmod.beside(io, a, "dome-speech");
	return exec.spawn(io, .{ .argv = &.{ program, model }, .stdin = .pipe, .stdout = .pipe, .stderr = .inherit });
}

const Log = struct {
	io: Io = std.testing.io,
	mutex: Io.Mutex = .init,
	text: [512]u8 = undefined,
	len: usize = 0,

	fn run(ctx: *anyopaque, id: u64, event: Event) void {
		const self: *Log = @ptrCast(@alignCast(ctx));
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const text = switch (event) {
			.changed => return,
			.ended => "",
			.heard => |h| h.text,
			inline else => |t| t,
		};
		const out = std.fmt.bufPrint(self.text[self.len..], "{d}{s}:{s} ", .{ id, @tagName(event), text }) catch return;
		self.len += out.len;
	}

	fn wait(self: *Log, want: []const u8) !void {
		for (0..300) |_| {
			self.mutex.lockUncancelable(self.io);
			const hit = std.mem.eql(u8, self.text[0..self.len], want);
			self.mutex.unlock(self.io);
			if (hit) return;
			try self.io.sleep(.fromMilliseconds(10), .awake);
		}
		std.debug.print("got {s}\n", .{self.text[0..self.len]});
		return error.Missing;
	}

	fn sink(self: *Log) Sink {
		return .{ .ctx = self, .run = run };
	}
};

fn timedWorker(io: Io, _: Allocator) !std.process.Child {
	const script =
		\\echo '{"ev":"ready"}'
		\\while read -r line; do case "$line" in
		\\*'"start"'*) id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); echo "{\"ev\":\"listening\",\"id\":$id}"; case "$line" in *'"output":true'*) ;; *) echo "{\"ev\":\"partial\",\"id\":$id,\"text\":\"ho\"}";; esac;;
		\\*'"stop"'*) id=$(echo "$line" | tr -dc 0-9); echo "{\"ev\":\"final\",\"id\":$id,\"text\":\"pc words\",\"at\":1700000000123}";;
		\\esac; done
	;
	return exec.spawn(io, .{ .argv = &.{ "sh", "-c", script }, .stdin = .pipe, .stdout = .pipe, .stderr = .ignore });
}

fn fakeWorker(io: Io, _: Allocator) !std.process.Child {
	const script =
		\\echo '{"ev":"ready"}'
		\\while read -r line; do case "$line" in
		\\*'"start"'*) id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); echo "{\"ev\":\"listening\",\"id\":$id}"; echo "{\"ev\":\"partial\",\"id\":$id,\"text\":\"ho\"}";;
		\\*'"stop"'*) id=$(echo "$line" | tr -dc 0-9); echo "{\"ev\":\"final\",\"id\":$id,\"text\":\"hola\"}"; echo "{\"ev\":\"final\",\"id\":$id,\"text\":\"again\"}";;
		\\*'"pause"'*) exit 1;;
		\\esac; done
	;
	return exec.spawn(io, .{ .argv = &.{ "sh", "-c", script }, .stdin = .pipe, .stdout = .pipe, .stderr = .ignore });
}

test "one owner, one final, and a cancelled take never comes back" {
	var speech: Speech = .{ .allocator = std.testing.allocator, .io = std.testing.io, .spawn = fakeWorker };
	defer speech.files.deinit(std.testing.allocator);
	var log: Log = .{};
	const first = try speech.listen(.{ .use = .chat }, log.sink());
	try log.wait("1partial:ho ");
	try std.testing.expectError(error.MicrophoneBusy, speech.listen(.{ .use = .dictation }, log.sink()));
	speech.finish(first);
	try log.wait("1partial:ho 1final:hola ");
	const second = try speech.listen(.{ .use = .watch }, log.sink());
	try log.wait("1partial:ho 1final:hola 2partial:ho ");
	_ = try speech.listen(.{ .use = .confirm }, log.sink());
	try log.wait("1partial:ho 1final:hola 2partial:ho 2ended: 3partial:ho ");
	speech.finish(second);
	speech.cancel(3);
	speech.finish(3);
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
	try log.wait("1partial:ho 1final:hola 2partial:ho 2ended: 3partial:ho ");
	try std.testing.expect(speech.status().loaded);
	speech.unloadIdle(fmt.nowMs(std.testing.io));
	try std.testing.expect(speech.status().loaded);
	speech.unloadIdle(fmt.nowMs(std.testing.io) + 300_001);
	try std.testing.expect(!speech.status().loaded);
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
}

test "a worker that dies fails its take and the next one starts a new worker" {
	var speech: Speech = .{ .allocator = std.testing.allocator, .io = std.testing.io, .spawn = fakeWorker };
	defer speech.files.deinit(std.testing.allocator);
	var log: Log = .{};
	const first = try speech.listen(.{ .use = .chat }, log.sink());
	try log.wait("1partial:ho ");
	speech.pause(first);
	try log.wait("1partial:ho 1failed:Speech stopped ");
	_ = try speech.listen(.{ .use = .chat }, log.sink());
	try log.wait("1partial:ho 1failed:Speech stopped 2partial:ho ");
	speech.halt();
	try log.wait("1partial:ho 1failed:Speech stopped 2partial:ho 2ended: ");
	speech.unloadIdle(fmt.nowMs(std.testing.io) + 300_001);
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
}

test "the microphone and the computer's sound run together on one worker" {
	var speech: Speech = .{ .allocator = std.testing.allocator, .io = std.testing.io, .spawn = timedWorker };
	defer speech.files.deinit(std.testing.allocator);
	var mic: Log = .{};
	var cap: Log = .{};
	var hear: Log = .{};
	const a = try speech.listen(.{ .use = .chat }, mic.sink());
	try mic.wait("1partial:ho ");
	const b = try speech.listen(.{ .use = .captions, .output = true }, cap.sink());
	try std.testing.expectEqual(b, speech.current(.captions).?);
	try std.testing.expectEqual(a, speech.current(.chat).?);
	try std.testing.expectError(error.MicrophoneBusy, speech.listen(.{ .use = .hear, .output = true }, hear.sink()));
	try std.testing.expectError(error.MicrophoneBusy, speech.listen(.{ .use = .launcher }, mic.sink()));
	speech.cancel(b);
	const h = try speech.listen(.{ .use = .hear, .output = true }, hear.sink());
	try std.testing.expectEqual(h, speech.current(.hear).?);
	const status = speech.status();
	try std.testing.expectEqual(Use.chat, status.use.?);
	try std.testing.expect(status.hearing);
	speech.finish(h);
	try hear.wait("3heard:pc words ");
	try std.testing.expectEqual(@as(?u64, null), speech.current(.hear));
	try std.testing.expect(!speech.status().hearing);
	try std.testing.expectEqual(a, speech.current(.chat).?);
	const h2 = try speech.listen(.{ .use = .hear, .output = true }, hear.sink());
	try std.testing.expectEqual(h2, speech.current(.hear).?);
	speech.halt();
	try std.testing.expectEqual(@as(?u64, null), speech.current(.chat));
	try std.testing.expectEqual(@as(?u64, null), speech.current(.hear));
	speech.unloadIdle(fmt.nowMs(std.testing.io) + 300_001);
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
}

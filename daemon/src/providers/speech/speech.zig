const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");
const spoken = @import("../../lib/text/spoken.zig");
const setStr = @import("../../lib/text/str.zig").setStr;
const Settings = @import("../../services/settings.zig").Settings;
const service = @import("../../services/speech.zig");
const audiomod = @import("../system/audio.zig");
const inputmod = @import("../system/input.zig");
const launchermod = @import("../launcher/launcher.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const max_wait_s = 3600;

pub const Speech = struct {
	allocator: Allocator,
	io: Io,
	hub: *hubmod.Hub,
	service: *service.Speech,
	audio: *audiomod.Audio,
	input: *inputmod.Input,
	launcher: *launchermod.Launcher,
	mutex: Io.Mutex = .init,
	window: []u8 = &.{},
	kept: []u8 = &.{},
	captions: []u8 = &.{},
	failure: []u8 = &.{},
	far: []u8 = &.{},
	far_id: u64 = 0,
	far_state: enum { off, on, done, failed } = .off,

	pub const calls = [_]catalog.Call(Speech){
		.{ .spec = .{ .name = "listen", .summary = "Speak into the focused window, the launcher or live captions", .args = &.{ catalog.e("for", &.{ "dictation", "launcher", "captions" }), catalog.e("mode", &.{ "start", "stop", "toggle" }), catalog.opt(catalog.b("hold")), catalog.opt(catalog.s("language")) }, .safety = .safe, .hidden = true }, .run = callListen },
		.{ .spec = .{ .name = "pause", .summary = "Pause listening", .args = &.{}, .safety = .safe, .hidden = true }, .run = callPause },
		.{ .spec = .{ .name = "resume", .summary = "Go on listening after a pause", .args = &.{}, .safety = .safe, .hidden = true }, .run = callResume },
		.{ .spec = .{ .name = "stop", .summary = "Finish listening and use what was said", .args = &.{}, .safety = .safe, .hidden = true }, .run = callStop },
		.{ .spec = .{ .name = "cancel", .summary = "Throw away what is being said", .args = &.{}, .safety = .safe, .hidden = true }, .run = callCancel },
		.{ .spec = .{ .name = "insert", .summary = "Type the dictation that lost its window into the focused one", .args = &.{}, .safety = .safe, .hidden = true }, .run = callInsert },
		.{ .spec = .{ .name = "take", .summary = "Listen once and return the words to the caller only", .args = &.{ catalog.opt(catalog.s("language")), catalog.opt(catalog.b("hold")) }, .safety = .safe, .hidden = true }, .run = callTake },
		.{ .spec = .{ .name = "transcribe", .summary = "Turn an audio or video file into text", .args = &.{ catalog.s("path"), catalog.opt(catalog.s("language")) }, .safety = .safe, .reads = true }, .run = callTranscribe },
		.{ .spec = .{ .name = "remote", .summary = "Listen to the microphone of a paired computer, fed through a socket", .args = &.{ catalog.e("mode", &.{ "warm", "start", "stop", "cancel" }), catalog.opt(catalog.s("from")) }, .safety = .safe, .hidden = true }, .run = callRemote },
		.{ .spec = .{ .name = "devices", .summary = "List microphones", .args = &.{}, .safety = .safe, .reads = true }, .run = callDevices },
		.{ .spec = .{ .name = "status", .summary = "What the microphone is doing", .args = &.{}, .safety = .safe, .reads = true }, .run = callStatus },
	};

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub, speech: *service.Speech, audio: *audiomod.Audio, input: *inputmod.Input, launcher: *launchermod.Launcher) !*Speech {
		const self = try allocator.create(Speech);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .service = speech, .audio = audio, .input = input, .launcher = launcher };
		return self;
	}

	pub fn provider(self: *Speech) hubmod.Provider {
		return hubmod.Provider.of(Speech, "speech", self);
	}

	pub fn render(self: *Speech, writer: *Io.Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const now = self.service.status();
		try writer.print("{f}", .{std.json.fmt(.{
			.phase = now.phase, .@"for" = if (now.use) |use| @tagName(use) else "", .level = now.level, .loaded = now.loaded, .hearing = now.hearing,
			.captions = self.captions, .kept = self.kept, .failure = self.failure,
			.remote = .{ .id = self.far_id, .state = self.far_state, .text = self.far },
		}, .{})});
	}

	fn callListen(self: *Speech, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const use = std.meta.stringToEnum(service.Use, json.textAt(args, "for")) orelse return error.BadUse;
		if (use != .dictation and use != .launcher and use != .captions) return error.BadUse;
		const mode = std.meta.stringToEnum(enum { start, stop, toggle }, json.textAt(args, "mode")) orelse return error.BadMode;
		if (self.service.current(use)) |id| {
			if (mode == .start) return error.MicrophoneBusy;
			if (use == .captions) {
				self.service.cancel(id);
				self.set(&self.captions, "");
				self.hub.publishOne("speech");
			} else self.service.finish(id);
			return allocator.dupe(u8, "{}");
		}
		if (mode == .stop) return allocator.dupe(u8, "{}");
		if (hypr.locked(self.io, self.allocator)) return error.Locked;
		self.set(&self.kept, "");
		self.set(&self.failure, "");
		self.open(use, args, allocator) catch |err| {
			self.set(&self.failure, switch (err) {
				error.NoWindow => "No window to type into",
				error.MicrophoneBusy => "The microphone is in use",
				error.NoSpeechModel => "Enable dome.features.speech.enable in NixOS or set speechModel to an available model",
				else => "Voice could not start",
			});
			self.hub.publishOne("speech");
			return err;
		};
		return allocator.dupe(u8, "{}");
	}

	fn open(self: *Speech, use: service.Use, args: json.Value, allocator: Allocator) !void {
		if (use == .launcher) self.launcher.hear("");
		if (use == .dictation) {
			const window = try inputmod.focused(self.io, allocator);
			if (window.len == 0) return error.NoWindow;
			self.set(&self.window, window);
		}
		_ = try self.begin(use, json.flag(args, "hold"), json.textAt(args, "language"));
	}

	fn begin(self: *Speech, use: service.Use, hold: bool, language: []const u8) !u64 {
		return self.service.listen(.{ .use = use, .hold = hold, .language = language, .output = use == .captions, .wait_ms = if (use == .captions) 0 else 8000 }, .{ .ctx = self, .run = switch (use) {
			.dictation => onDictation,
			.launcher => onLauncher,
			else => onCaptions,
		} });
	}

	fn callPause(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.service.pause(self.service.current(null) orelse return error.NotListening);
		return allocator.dupe(u8, "{}");
	}

	fn callResume(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.service.unpause(self.service.current(null) orelse return error.NotListening);
		return allocator.dupe(u8, "{}");
	}

	fn callStop(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.service.finish(self.service.current(null) orelse return error.NotListening);
		return allocator.dupe(u8, "{}");
	}

	fn callCancel(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.service.halt();
		self.set(&self.kept, "");
		self.set(&self.failure, "");
		self.hub.publishOne("speech");
		return allocator.dupe(u8, "{}");
	}

	/// The launcher closed, so what is being said to it goes nowhere.
	pub fn hushLauncher(self: *Speech) void {
		if (self.service.current(.launcher)) |id| self.service.cancel(id);
	}

	fn callInsert(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.mutex.lockUncancelable(self.io);
		const text = allocator.dupe(u8, self.kept) catch |err| {
			self.mutex.unlock(self.io);
			return err;
		};
		self.mutex.unlock(self.io);
		if (text.len == 0) return error.NothingKept;
		try self.input.write(allocator, try inputmod.focused(self.io, allocator), text);
		self.set(&self.kept, "");
		self.hub.publishOne("speech");
		return allocator.dupe(u8, "{}");
	}

	fn callTake(self: *Speech, args: json.Value, allocator: Allocator) anyerror![]u8 {
		if (hypr.locked(self.io, self.allocator)) return error.Locked;
		var wait: Wait = .{ .allocator = allocator, .io = self.io };
		const id = try self.service.listen(.{ .use = .notes, .hold = json.flag(args, "hold"), .language = json.textAt(args, "language") }, .{ .ctx = &wait, .run = Wait.run });
		return wait.text(self.service, id, allocator);
	}

	fn callRemote(self: *Speech, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const mode = std.meta.stringToEnum(enum { warm, start, stop, cancel }, json.textAt(args, "mode")) orelse return error.BadMode;
		if (mode == .warm) {
			try self.service.warm();
			return allocator.dupe(u8, "{}");
		}
		if (mode == .start) {
			const from = json.textAt(args, "from");
			if (!std.fs.path.isAbsolute(from)) return error.NotAbsolute;
			const id = try self.service.listen(.{ .use = .remote, .hold = true, .device = from }, .{ .ctx = self, .run = onRemote });
			return std.fmt.allocPrint(allocator, "{{\"id\":{d}}}", .{id});
		}
		if (self.service.current(.remote)) |id| {
			if (mode == .stop) self.service.finish(id) else {
				self.service.cancel(id);
				self.tellRemote(id, .off, "");
			}
		}
		return allocator.dupe(u8, "{}");
	}

	fn onRemote(ctx: *anyopaque, id: u64, event: service.Event) void {
		const self: *Speech = @ptrCast(@alignCast(ctx));
		switch (event) {
			.partial => |text| self.tellRemote(id, .on, text),
			.final => |text| self.tellRemote(id, .done, text),
			.failed => |why| self.tellRemote(id, .failed, why),
			.ended => self.tellRemote(id, .off, ""),
			.heard => {},
			.changed => {},
		}
	}

	fn tellRemote(self: *Speech, id: u64, state: @FieldType(Speech, "far_state"), text: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		self.far_id = id;
		self.far_state = state;
		setStr(self.allocator, &self.far, text) catch {};
		self.mutex.unlock(self.io);
		self.hub.publishOne("speech");
	}

	fn callTranscribe(self: *Speech, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const path = json.textAt(args, "path");
		if (!std.fs.path.isAbsolute(path)) return error.NotAbsolute;
		var wait: Wait = .{ .allocator = allocator, .io = self.io };
		const id = try self.service.transcribe(path, json.textAt(args, "language"), .{ .ctx = &wait, .run = Wait.run });
		return wait.text(self.service, id, allocator);
	}

	fn callDevices(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.audio.microphones(allocator);
	}

	fn callStatus(self: *Speech, _: json.Value, allocator: Allocator) anyerror![]u8 {
		const now = self.service.status();
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .phase = now.phase, .@"for" = if (now.use) |use| @tagName(use) else "", .loaded = now.loaded, .hearing = now.hearing }, .{})});
	}

	fn set(self: *Speech, slot: *[]u8, text: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		setStr(self.allocator, slot, text) catch {};
	}

	fn onDictation(ctx: *anyopaque, _: u64, event: service.Event) void {
		const self: *Speech = @ptrCast(@alignCast(ctx));
		switch (event) {
			.final => |text| if (text.len > 0) self.insert(text),
			.failed => |why| self.set(&self.failure, why),
			else => {},
		}
		self.hub.publishOne("speech");
	}

	fn insert(self: *Speech, text: []const u8) void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const punctuation = if (Settings.load(self.io, a)) |cfg| cfg.flag("speechPunctuation", true) else true;
		const plain = spoken.literal(a, text, punctuation) catch return;
		self.mutex.lockUncancelable(self.io);
		const window = a.dupe(u8, self.window) catch "";
		self.mutex.unlock(self.io);
		const now = inputmod.focused(self.io, a) catch "";
		if (window.len > 0 and std.mem.eql(u8, now, window)) {
			if (self.input.write(a, window, plain)) |_| return else |err| std.debug.print("speech: {s}\n", .{@errorName(err)});
		}
		self.set(&self.kept, plain);
		self.set(&self.failure, "The window changed, so nothing was typed");
	}

	fn onLauncher(ctx: *anyopaque, _: u64, event: service.Event) void {
		const self: *Speech = @ptrCast(@alignCast(ctx));
		switch (event) {
			.partial, .final => |text| self.launcher.hear(std.mem.trimEnd(u8, text, ".!?…")),
			.failed => |why| self.set(&self.failure, why),
			else => {},
		}
		self.hub.publishOne("speech");
	}

	fn onCaptions(ctx: *anyopaque, id: u64, event: service.Event) void {
		const self: *Speech = @ptrCast(@alignCast(ctx));
		switch (event) {
			.partial => |text| self.set(&self.captions, tail(text, 240)),
			.final => |text| {
				if (text.len > 0) self.set(&self.captions, tail(text, 240));
				const thread = std.Thread.spawn(.{}, again, .{ self, id }) catch return;
				thread.detach();
			},
			.ended => self.set(&self.captions, ""),
			.failed => |why| {
				self.set(&self.captions, "");
				self.set(&self.failure, why);
			},
			.heard => {},
			.changed => {},
		}
		self.hub.publishOne("speech");
	}

	fn again(self: *Speech, _: u64) void {
		_ = self.begin(.captions, false, "") catch {};
	}
};

fn tail(text: []const u8, limit: usize) []const u8 {
	if (text.len <= limit) return text;
	const from = std.mem.indexOfScalarPos(u8, text, text.len - limit, ' ') orelse return text[text.len - limit ..];
	return text[from + 1 ..];
}

const Wait = struct {
	allocator: Allocator,
	io: Io,
	mutex: Io.Mutex = .init,
	done: std.atomic.Value(bool) = .init(false),
	words: []const u8 = "",
	failure: ?anyerror = null,

	fn run(ctx: *anyopaque, _: u64, event: service.Event) void {
		const self: *Wait = @ptrCast(@alignCast(ctx));
		switch (event) {
			.partial, .changed => return,
			.final => |words| self.words = self.allocator.dupe(u8, words) catch "",
			.ended => self.failure = error.Cancelled,
			.failed => |why| self.failure = if (std.mem.indexOf(u8, why, "exist") != null) error.NoFile else if (std.mem.indexOf(u8, why, "ffmpeg") != null) error.NoDecoder else if (std.mem.indexOf(u8, why, "microphone") != null) error.NoMicrophone else error.SpeechFailed,
			.heard => {},
		}
		self.done.store(true, .release);
	}

	fn text(self: *Wait, speech: *service.Speech, id: u64, allocator: Allocator) ![]u8 {
		var left: usize = max_wait_s * 50;
		while (!self.done.load(.acquire)) : (left -= 1) {
			if (left == 0) {
				speech.cancel(id);
				return error.TimedOut;
			}
			self.io.sleep(.fromMilliseconds(20), .awake) catch {};
		}
		if (self.failure) |failure| return failure;
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{ .text = self.words }, .{})});
	}
};

test "captions keep whole words of the latest text" {
	try std.testing.expectEqualStrings("three four", tail("one two three four", 12));
	try std.testing.expectEqualStrings("short", tail("short", 12));
}

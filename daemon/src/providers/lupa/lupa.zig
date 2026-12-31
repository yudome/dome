const std = @import("std");
const linux = std.os.linux;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const Place = @import("../../lib/store/place.zig").Place;
const spoken = @import("../../lib/text/spoken.zig");
const Settings = @import("../../services/settings.zig").Settings;
const Save = @import("../../services/settings.zig").Save;
const inputmod = @import("../system/input.zig");
const shelf = @import("shelf.zig");
const lookmod = @import("look.zig");
const storemod = @import("../../services/store.zig");
const schedule = @import("../../services/schedule.zig");
const fmt = @import("../../lib/text/fmt.zig");
const speechmod = @import("../../services/speech.zig");
const localtime = @import("../../lib/text/localtime.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const setStr = @import("../../lib/text/str.zig").setStr;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const max_turns = 20;
const max_text = 8 * 1024;
const max_steps = 6;
const reply_ms = 40;
const line_limit = 4 * 1024 * 1024;
const cheer_ms = 2600;
const sorry_ms = 9000;
const pill_len = 38;
const place_file = "lupa/position.txt";

const Source = enum { shell, voice, cli, job };
const State = enum { idle, thinking, looking, acting, closed };
const End = enum { completed, cancelled, timed_out, refused, partial, failed };
const Kind = enum { session, state, status, @"error", ask, reply, end, confirm, answered, models, open, show };
const Plan = enum { off, out, waiting, in };
const sign_in = "https://auth.openai.com/";
const usage_page = "https://chatgpt.com/settings/usage";
const Face = enum { idle, listening, thinking, working, blocked, @"error", done, controlling };

const Note = struct {
	arena: std.heap.ArenaAllocator,
	value: json.Value,
	text: []const u8 = "",
	guide: bool = false,

	fn keep(allocator: Allocator, line: []const u8) !Note {
		var arena: std.heap.ArenaAllocator = .init(allocator);
		errdefer arena.deinit();
		const own = try arena.allocator().dupe(u8, line);
		return .{ .value = (try json.parse(arena.allocator(), own)).value, .arena = arena };
	}

	fn part(self: Note, key: []const u8) json.Value {
		return json.field(self.value, key) orelse .null;
	}
};

const Asked = struct { text: []u8, yes: bool };

const Turn = struct {
	id: i64,
	from: Source,
	text: []u8,
	reply: std.ArrayList(u8) = .empty,
	asked: std.ArrayList(Asked) = .empty,
	end: ?End = null,

	fn deinit(self: *Turn, allocator: Allocator) void {
		allocator.free(self.text);
		self.reply.deinit(allocator);
		for (self.asked.items) |item| allocator.free(item.text);
		self.asked.deinit(allocator);
	}
};

const Want = enum { yes, pick, fill };

const Confirm = struct {
	id: i64,
	text: []u8,
	note: Note,
	want: Want = .yes,
	spoken: bool = false,
	typed: bool = false,
	tries: u8 = 0,

	fn read(self: Confirm, text: []const u8, spoken_words: bool) ?Answer {
		switch (self.want) {
			.yes => {
				const yes = (if (spoken_words) spoken.answer(text, self.text) else spoken.typed(text)) orelse return null;
				return if (yes) .{ .yes = "" } else .no;
			},
			.pick => {
				const said = std.mem.trim(u8, text, " \t\r\n.,!?");
				if (said.len == 0) return null;
				var hit: ?[]const u8 = null;
				for (json.listAt(self.note.value, "choices")) |choice| {
					const label = json.textAt(choice, "label");
					if (std.ascii.eqlIgnoreCase(label, said)) return .{ .yes = label };
					if (!spoken.within(said, label) and !spoken.within(label, said)) continue;
					if (hit != null) return null;
					hit = label;
				}
				if (hit) |label| return .{ .yes = label };
				return if (spoken.isStop(said) or spoken.typed(said) == false) .no else null;
			},
			.fill => return if (spoken.isStop(text)) .no else .{ .yes = std.mem.trim(u8, text, " \t\r\n") },
		}
	}
};

const Answer = union(enum) { yes: []const u8, no };

const Heard = struct { at: i64, text: []u8 };

pub const Harness = struct { ctx: *anyopaque, run: *const fn (ctx: *anyopaque) []const u8 };
pub const Cancel = struct { ctx: *anyopaque, run: *const fn (ctx: *anyopaque, task: []const u8) void };

pub const Lupa = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	path: []const u8,
	mutex: Io.Mutex = .init,
	ear_mutex: Io.Mutex = .init,
	write_mutex: Io.Mutex = .init,
	fd: ?i32 = null,
	state: State = .closed,
	speech: ?*speechmod.Speech = null,
	ear: u64 = 0,
	heard: []u8 = &.{},
	session: []u8 = &.{},
	status: []u8 = &.{},
	failure: []u8 = &.{},
	draft: []u8 = &.{},
	unsent: []u8 = &.{},
	plan: Plan = .off,
	steps: std.ArrayList([]u8) = .empty,
	note: ?Note = null,
	mood: Face = .idle,
	mood_until: i64 = 0,
	look: lookmod.Look = .{},
	place: ?Place = null,
	harness: ?Harness = null,
	save: ?Save = null,
	store: ?*storemod.Store = null,
	hands: ?*inputmod.Input = null,
	shown: i64 = 0,
	streaming: bool = false,
	settling: bool = false,
	turns: std.ArrayList(Turn) = .empty,
	confirm: ?Confirm = null,
	cancel: ?Cancel = null,
	locked: ?*const std.atomic.Value(bool) = null,
	jobs: ?*schedule.Schedule = null,
	pc_heard: std.ArrayList(Heard) = .empty,

	pub const calls = [_]catalog.Call(Lupa){
		.{ .spec = .{ .name = "open", .summary = "Connect to the Lupa agent", .args = &.{}, .safety = .safe, .hidden = true }, .run = callOpen },
		.{ .spec = .{ .name = "send", .summary = "Send a finished message to Lupa", .args = &.{ catalog.s("text"), catalog.opt(catalog.e("source", &.{ "shell", "voice" })), catalog.opt(catalog.b("private")) }, .safety = .safe, .hidden = true }, .run = callSend },
		.{ .spec = .{ .name = "listen", .summary = "Start, stop or toggle Lupa voice input", .args = &.{catalog.e("mode", &.{ "start", "hold", "stop", "toggle", "keep" })}, .safety = .safe, .hidden = true }, .run = callListen },
		.{ .spec = .{ .name = "confirm", .summary = "Answer the action Lupa is waiting on", .args = &.{ catalog.i("id"), catalog.b("yes"), catalog.opt(catalog.s("text")) }, .safety = .safe, .hidden = true }, .run = callConfirm },
		.{ .spec = .{ .name = "shelf", .summary = "List what Lupa knows, past requests, or what is planned", .args = &.{ catalog.e("tab", &.{ "memory", "history", "jobs" }), catalog.opt(catalog.s("query")) }, .safety = .safe, .hidden = true, .reads = true }, .run = callShelf },
		.{ .spec = .{ .name = "jobAdd", .summary = "Plan a request for later, once or again and again; with dry it only says when that would be", .args = &.{ catalog.s("text"), catalog.opt(catalog.s("at")), catalog.opt(catalog.s("days")), catalog.opt(catalog.s("date")), catalog.opt(catalog.i("every")), catalog.opt(catalog.i("in")), catalog.opt(catalog.b("dry")) }, .safety = .safe, .hidden = true }, .run = callJobAdd },
		.{ .spec = .{ .name = "jobDrop", .summary = "Take back a planned request", .args = &.{catalog.i("id")}, .safety = .safe, .hidden = true }, .run = callJobDrop },
		.{ .spec = .{ .name = "usage", .summary = "Add up the tokens and cost of the last days, by day and by model", .args = &.{catalog.ir("days", 1, 90)}, .safety = .safe, .hidden = true, .reads = true }, .run = callUsage },
		.{ .spec = .{ .name = "plan", .summary = "Sign in with a ChatGPT plan, sign out, or open its usage page", .args = &.{catalog.e("do", &.{ "in", "out", "usage" })}, .safety = .safe, .hidden = true }, .run = callPlan },
		.{ .spec = .{ .name = "look", .summary = "Change the colours of Lupa itself: the scheme of its face, or its bubbles", .args = &.{ catalog.opt(catalog.e("scheme", &lookmod.scheme_names)), catalog.opt(catalog.e("bubble", &lookmod.bubble_names)) }, .safety = .safe }, .run = callLook },
		.{ .spec = .{ .name = "retry", .summary = "Send the last message that failed again", .args = &.{}, .safety = .safe, .hidden = true }, .run = callRetry },
		.{ .spec = .{ .name = "place", .summary = "Keep where the user moved Lupa to", .args = &.{ catalog.i("x"), catalog.i("y") }, .safety = .safe, .hidden = true }, .run = callPlace },
		.{ .spec = .{ .name = "over", .summary = "The mouse is on Lupa, so Super and a drag move Lupa and not a window", .args = &.{catalog.b("on")}, .safety = .safe, .hidden = true }, .run = callOver },
		.{ .spec = .{ .name = "stop", .summary = "Stop everything Lupa is doing", .args = &.{}, .safety = .safe, .hidden = true }, .run = callStop },
		.{ .spec = .{ .name = "hear", .summary = "Hear what this computer plays while a task runs", .args = &.{catalog.b("on")}, .safety = .safe, .hidden = true }, .run = callHear },
		.{ .spec = .{ .name = "heard", .summary = "Take the words the computer played since the last call", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callHeard },
	};

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Lupa {
		const self = try allocator.create(Lupa);
		errdefer allocator.destroy(self);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.path = try std.fmt.allocPrint(allocator, "{s}/dome/agent.sock", .{proc.runtimeDir(io, allocator)}),
			.place = Place.load(io, allocator, place_file),
		};
		return self;
	}

	pub fn provider(self: *Lupa) hubmod.Provider {
		return hubmod.Provider.of(Lupa, "lupa", self);
	}

	pub fn call(self: *Lupa, method: []const u8, args: json.Value, allocator: Allocator) ![]u8 {
		return catalog.dispatchCall(Lupa, self, Lupa.calls, method, args, allocator);
	}

	fn callOpen(self: *Lupa, _: json.Value, allocator: Allocator) anyerror![]u8 {
		try self.connect();
		return allocator.dupe(u8, "{}");
	}

	fn callSend(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const raw = if (args == .string) args.string else json.textAt(args, "text");
		const text = std.mem.trim(u8, raw, " \t\r\n");
		if (text.len == 0) return error.NoText;
		if (text.len > max_text) return error.TooLong;
		const named = json.textAt(args, "source");
		const source: Source = if (named.len == 0) .shell else std.meta.stringToEnum(Source, named) orelse return error.BadSource;
		if (try self.reading(allocator, text)) |pending| {
			const said = pending.said orelse Answer.no;
			try self.tell(allocator, pending.id, said);
			if (pending.said != null) return allocator.dupe(u8, "{}");
		}
		try self.deliver(text, source, json.flag(args, "private"));
		return allocator.dupe(u8, "{}");
	}

	fn reading(self: *Lupa, allocator: Allocator, text: []const u8) !?struct { id: i64, said: ?Answer } {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const pending = self.confirm orelse return null;
		const said = pending.read(text, false) orelse return .{ .id = pending.id, .said = null };
		return .{ .id = pending.id, .said = if (said == .yes) .{ .yes = try allocator.dupe(u8, said.yes) } else said };
	}

	fn tell(self: *Lupa, allocator: Allocator, id: i64, said: Answer) !void {
		try self.write(allocator, .{ .confirm = .{ .id = id, .yes = said == .yes, .text = if (said == .yes) said.yes else "" } });
	}

	fn callLook(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const save = self.save orelse return error.NoSettings;
		const scheme = json.textAt(args, "scheme");
		const bubble = json.textAt(args, "bubble");
		if (scheme.len == 0 and bubble.len == 0) return error.NoColour;
		const inside = if (scheme.len == 0) null else lookmod.known(scheme, &lookmod.scheme_names) orelse return error.NoSuchColour;
		const outside = if (bubble.len == 0) null else lookmod.known(bubble, &lookmod.bubble_names) orelse return error.NoSuchColour;
		if (inside) |name| try save.run(save.ctx, allocator, "lupaScheme", .{ .string = name });
		if (outside) |name| try save.run(save.ctx, allocator, "lupaBubble", .{ .string = name });
		return allocator.dupe(u8, "{}");
	}

	fn callPlace(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const at: Place = .of(args);
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			self.place = at;
		}
		try at.save(self.io, allocator, place_file);
		self.hub.publishOne("lupa");
		return allocator.dupe(u8, "{}");
	}

	fn callOver(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		try hypr.windowDrag(self.io, allocator, !json.flag(args, "on"));
		return allocator.dupe(u8, "{}");
	}

	pub fn relook(ctx: *anyopaque) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const cfg = Settings.load(self.io, a) orelse return;
		const next = lookmod.Look.of(cfg.text("lupaScheme", a) orelse "", cfg.text("lupaBubble", a) orelse "");
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			if (std.meta.eql(self.look, next)) return;
			self.look = next;
		}
		self.hub.publishOne("lupa");
	}

	pub fn repaint(ctx: *anyopaque) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		self.hub.publishOne("lupa");
	}

	fn callRetry(self: *Lupa, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var source: Source = .shell;
		const text = blk: {
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			const turn = self.broken() orelse return error.NothingToRetry;
			source = if (turn.from == .job) .shell else turn.from;
			break :blk try allocator.dupe(u8, turn.text);
		};
		try self.deliver(text, source, false);
		return allocator.dupe(u8, "{}");
	}

	fn broken(self: *Lupa) ?*Turn {
		if (self.turns.items.len == 0) return null;
		const turn = &self.turns.items[self.turns.items.len - 1];
		const end = turn.end orelse return null;
		return if (end == .failed or end == .timed_out) turn else null;
	}

	fn pendingId(self: *Lupa) ?i64 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return if (self.confirm) |pending| pending.id else null;
	}

	fn callShelf(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const tab = std.meta.stringToEnum(shelf.Tab, json.textAt(args, "tab")) orelse return error.BadTab;
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		if (tab == .jobs) return std.fmt.allocPrint(allocator, "{{\"rows\":{f}}}", .{std.json.fmt(try (self.jobs orelse return error.NoSchedule).rows(arena.allocator(), json.textAt(args, "query")), .{})});
		const store = self.store orelse return error.NoStore;
		const view = store.view();
		defer view.release();
		const rows = try shelf.rows(arena.allocator(), view, tab, json.textAt(args, "query"));
		return std.fmt.allocPrint(allocator, "{{\"rows\":{f}}}", .{std.json.fmt(rows, .{})});
	}

	fn callJobAdd(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const jobs = self.jobs orelse return error.NoSchedule;
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const wanted = try schedule.read(args, fmt.nowMs(self.io));
		const job = if (json.flag(args, "dry")) wanted else try jobs.add(wanted);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(try schedule.Schedule.row(arena.allocator(), job), .{})});
	}

	fn callJobDrop(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const id = std.math.cast(u64, json.integer(json.field(args, "id"))) orelse return error.NoSuchJob;
		try (self.jobs orelse return error.NoSchedule).drop(id);
		return allocator.dupe(u8, "{}");
	}

	pub fn begin(ctx: *anyopaque, id: u64, text: []const u8) anyerror!void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		try self.connect();
		try self.write(self.allocator, .{ .ask = .{ .text = text, .from = "job", .job = id } });
	}

	fn callUsage(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const days = json.integer(json.field(args, "days"));
		if (days < 1 or days > 90) return error.BadDays;
		const store = self.store orelse return error.NoStore;
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		const view = store.view();
		defer view.release();
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(try shelf.usage(arena.allocator(), view, days, fmt.nowMs(self.io)), .{})});
	}

	fn callPlan(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const do = if (args == .string) args.string else json.textAt(args, "do");
		if (std.mem.eql(u8, do, "usage")) {
			try exec.detach(self.io, &.{ "xdg-open", usage_page });
		} else {
			try self.connect();
			try self.write(allocator, .{ .plan = std.mem.eql(u8, do, "in") });
		}
		return allocator.dupe(u8, "{}");
	}

	fn deliver(self: *Lupa, text: []const u8, source: Source, private: bool) !void {
		try self.connect();
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			try setStr(self.allocator, &self.unsent, text);
			try setStr(self.allocator, &self.draft, "");
		}
		try self.write(self.allocator, .{ .ask = .{ .text = text, .from = @tagName(source), .local = private } });
	}

	fn callHear(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const on = json.flag(args, "on");
		const speech = self.speech orelse return error.NoSpeech;
		if (!on) {
			if (speech.current(.hear)) |id| speech.cancel(id);
			return allocator.dupe(u8, "{}");
		}
		{
			self.mutex.lockUncancelable(self.io);
			const working = self.active() != null;
			self.mutex.unlock(self.io);
			if (!working) return error.NotWorking;
		}
		if (self.lockedNow()) return error.Locked;
		if (speech.current(.hear) == null) {
			self.clearHeard();
			self.startHear();
		}
		return allocator.dupe(u8, "{}");
	}

	fn clearHeard(self: *Lupa) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.pc_heard.items) |item| self.allocator.free(item.text);
		self.pc_heard.clearRetainingCapacity();
	}

	fn startHear(self: *Lupa) void {
		const speech = self.speech orelse return;
		if (speech.current(.hear) != null) return;
		if (self.lockedNow()) return;
		_ = speech.listen(.{ .use = .hear, .output = true, .wait_ms = 0, .silence_ms = 500 }, .{ .ctx = self, .run = onHear }) catch {};
	}

	fn onHear(ctx: *anyopaque, _: u64, event: speechmod.Event) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		switch (event) {
			.heard => |h| {
				self.addHeard(h.text, h.at);
				const thread = std.Thread.spawn(.{}, hearAgain, .{self}) catch return;
				thread.detach();
			},
			.failed => |why| self.fail(why),
			.ended => {},
			else => {},
		}
		self.hub.publishOne("lupa");
	}

	fn hearAgain(ctx: *anyopaque) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		{
			self.mutex.lockUncancelable(self.io);
			const working = self.active() != null;
			self.mutex.unlock(self.io);
			if (!working) return;
		}
		self.startHear();
	}

	fn addHeard(self: *Lupa, text: []const u8, at: i64) void {
		const trimmed = std.mem.trim(u8, text, " \t\r\n");
		if (trimmed.len == 0) return;
		const when = if (at > 0) at else fmt.nowMs(self.io);
		const copy = self.allocator.dupe(u8, trimmed) catch return;
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.pc_heard.items.len >= 400) {
			const old = self.pc_heard.orderedRemove(0);
			self.allocator.free(old.text);
		}
		self.pc_heard.append(self.allocator, .{ .at = when, .text = copy }) catch self.allocator.free(copy);
	}

	fn callHeard(self: *Lupa, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var items: std.ArrayList(Heard) = .empty;
		defer {
			for (items.items) |item| self.allocator.free(item.text);
			items.deinit(self.allocator);
		}
		self.mutex.lockUncancelable(self.io);
		std.mem.swap(std.ArrayList(Heard), &items, &self.pc_heard);
		self.mutex.unlock(self.io);
		var out: std.Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try out.writer.writeAll("{\"lines\":[");
		var arena: std.heap.ArenaAllocator = .init(allocator);
		defer arena.deinit();
		for (items.items, 0..) |item, index| {
			if (index > 0) try out.writer.writeByte(',');
			const offset = localtime.offsetAt(item.at);
			const clock = try localtime.strftime(arena.allocator(), item.at, offset, "%H:%M:%S");
			try out.writer.print("{{\"at\":{d},\"time\":", .{item.at});
			try json.encodeText(&out.writer, clock);
			try out.writer.writeAll(",\"text\":");
			try json.encodeText(&out.writer, item.text);
			try out.writer.writeByte('}');
		}
		try out.writer.writeAll("]}");
		return out.toOwnedSlice();
	}

	fn callListen(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const named = if (args == .string) args.string else json.textAt(args, "mode");
		const mode = std.meta.stringToEnum(enum { start, hold, stop, toggle, keep }, named) orelse return error.BadMode;
		const speech = self.speech orelse return error.NoSpeech;
		const live = speech.current(.chat);
		switch (mode) {
			.start, .hold => {},
			.stop => if (live) |id| speech.finish(id),
			.toggle => if (live) |id| speech.finish(id),
			.keep => if (live) |id| {
				speech.cancel(id);
				self.hear("");
				self.hub.publishOne("lupa");
			},
		}
		if (mode == .stop or mode == .keep or live != null) return allocator.dupe(u8, "{}");
		if (self.lockedNow()) return error.Locked;
		self.hear("");
		_ = speech.listen(.{ .use = .chat, .hold = mode == .hold }, .{ .ctx = self, .run = onChat }) catch |err| {
			self.fail(switch (err) {
				error.NoSpeechModel => "Enable dome.features.speech.enable in NixOS or set speechModel to an available model",
				error.MicrophoneBusy => "The microphone is in use",
				else => "Voice could not start",
			});
			self.hub.publishOne("lupa");
			return err;
		};
		self.connect() catch {};
		return allocator.dupe(u8, "{}");
	}

	fn lockedNow(self: *Lupa) bool {
		return if (self.locked) |flag| flag.load(.monotonic) else false;
	}

	fn hear(self: *Lupa, text: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		setStr(self.allocator, &self.heard, text) catch {};
	}

	fn onChat(ctx: *anyopaque, _: u64, event: speechmod.Event) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		switch (event) {
			.partial => |text| self.hear(text),
			.final => |text| {
				self.hear("");
				if (text.len > 0) self.spoke(text);
			},
			.ended => self.hear(""),
			.failed => |why| {
				self.hear("");
				self.fail(why);
			},
			.heard => {},
			.changed => {},
		}
		self.hub.publishOne("lupa");
	}

	fn spoke(self: *Lupa, text: []const u8) void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const review = if (Settings.load(self.io, arena.allocator())) |cfg| cfg.flag("speechReview", false) else false;
		if (!review) {
			if (self.deliver(text, .voice, false)) |_| return else |_| {}
		}
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		setStr(self.allocator, &self.draft, text) catch {};
	}

	fn earFor(self: *Lupa) void {
		const speech = self.speech orelse return;
		self.ear_mutex.lockUncancelable(self.io);
		defer self.ear_mutex.unlock(self.io);
		speech.touch();
		self.mutex.lockUncancelable(self.io);
		const busy = if (self.active()) |turn| turn.from == .voice else false;
		const asking = if (self.confirm) |pending| pending.spoken and pending.tries < 2 else false;
		self.mutex.unlock(self.io);
		const working = blk: {
			self.mutex.lockUncancelable(self.io);
			const at_work = self.active() != null;
			self.mutex.unlock(self.io);
			break :blk at_work;
		};
		if (!asking) if (speech.current(.confirm)) |id| speech.cancel(id);
		if (!busy) if (speech.current(.watch)) |id| speech.cancel(id);
		if (!working or self.lockedNow()) {
			if (speech.current(.hear)) |id| speech.cancel(id);
			if (!working) self.clearHeard();
		}
		if (asking and speech.current(.confirm) == null) {
			_ = speech.listen(.{ .use = .confirm, .silence_ms = 600, .wait_ms = 10_000 }, .{ .ctx = self, .run = onConfirm }) catch {};
		} else if (busy and !asking and speech.current(null) == null) {
			_ = speech.listen(.{ .use = .watch, .silence_ms = 400, .wait_ms = 0 }, .{ .ctx = self, .run = onWatch }) catch {};
		}
	}

	fn earLater(self: *Lupa) void {
		if (self.speech == null) return;
		const thread = std.Thread.spawn(.{}, earFor, .{self}) catch return;
		thread.detach();
	}

	fn onWatch(ctx: *anyopaque, _: u64, event: speechmod.Event) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		if (event != .final) return;
		if (spoken.isStop(event.final)) {
			interrupt(self);
		} else {
			if (event.final.len > 0) self.deliver(event.final, .voice, false) catch {};
			self.earLater();
		}
	}

	fn onConfirm(ctx: *anyopaque, _: u64, event: speechmod.Event) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		if (event != .final) return;
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		var id: i64 = 0;
		var said: ?Answer = null;
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			if (self.confirm) |*pending| {
				said = pending.read(event.final, true);
				if (said) |heard| if (heard == .yes) {
					said = .{ .yes = arena.allocator().dupe(u8, heard.yes) catch return };
				};
				id = pending.id;
				pending.tries += 1;
				if (said == null) setStr(self.allocator, &self.status, if (pending.want == .pick) "Say one of them, or cancel" else if (spoken.riskOf(pending.text) != null) "Say yes and what it does, or no" else "Say yes or no") catch {};
			} else return;
		}
		if (said) |heard| self.tell(self.allocator, id, heard) catch {} else self.earLater();
		self.hub.publishOne("lupa");
	}

	fn callConfirm(self: *Lupa, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const yes = json.field(args, "yes") orelse return error.NoAnswer;
		if (yes != .bool) return error.NoAnswer;
		const id = json.integer(json.field(args, "id"));
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			const pending = self.confirm orelse return error.NothingToConfirm;
			if (pending.id != id) return error.StaleConfirm;
			if (yes.bool and pending.want != .yes and json.textAt(args, "text").len == 0) return error.NoAnswer;
		}
		try self.tell(allocator, id, if (yes.bool) .{ .yes = json.textAt(args, "text") } else .no);
		return allocator.dupe(u8, "{}");
	}

	pub fn interrupt(ctx: *anyopaque) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		if (self.speech) |speech| speech.haltLupa();
		self.dropActions();
		self.write(self.allocator, .{ .stop = true }) catch {};
	}

	fn dropActions(self: *Lupa) void {
		const cancel = self.cancel orelse return;
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.turns.items) |turn| {
			if (turn.end != null) continue;
			var buffer: [128]u8 = undefined;
			cancel.run(cancel.ctx, std.fmt.bufPrint(&buffer, "{s}/{d}", .{ self.session, turn.id }) catch continue);
		}
	}

	fn callStop(self: *Lupa, _: json.Value, allocator: Allocator) anyerror![]u8 {
		if (self.speech) |speech| speech.haltLupa();
		self.dropActions();
		self.write(allocator, .{ .stop = true }) catch |err| switch (err) {
			error.NotConnected => {},
			else => return err,
		};
		return allocator.dupe(u8, "{}");
	}

	pub fn rejoin(ctx: *anyopaque) void {
		const self: *Lupa = @ptrCast(@alignCast(ctx));
		self.connect() catch {};
	}

	fn connect(self: *Lupa) !void {
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		if (self.current() != null) return;
		self.dial() catch |err| {
			self.fail("Lupa is not running");
			self.hub.publish();
			return err;
		};
	}

	fn dial(self: *Lupa) !void {
		const buffer = try self.allocator.alloc(u8, line_limit);
		errdefer self.allocator.free(buffer);
		var connection = try sock.Connection.connect(self.path, buffer);
		errdefer connection.close();
		sock.tune(connection.fd);
		try connection.writeLine("{\"sub\":true}");

		self.mutex.lockUncancelable(self.io);
		self.fd = connection.fd;
		self.mutex.unlock(self.io);
		errdefer {
			self.mutex.lockUncancelable(self.io);
			self.fd = null;
			self.mutex.unlock(self.io);
		}
		const thread = try std.Thread.spawn(.{}, read, .{ self, connection });
		thread.detach();
	}

	fn current(self: *Lupa) ?i32 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return self.fd;
	}

	fn write(self: *Lupa, allocator: Allocator, message: anytype) !void {
		const line = try std.fmt.allocPrint(allocator, "{f}\n", .{std.json.fmt(message, .{})});
		defer allocator.free(line);
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);
		const fd = self.current() orelse return error.NotConnected;
		sock.writeAll(fd, line) catch |err| {
			_ = linux.shutdown(fd, linux.SHUT.RDWR);
			return err;
		};
	}

	fn read(self: *Lupa, opened: sock.Connection) void {
		var connection = opened;
		while (connection.readLine() catch null) |line| {
			const changed = self.apply(line) catch |err| blk: {
				std.debug.print("lupa: {s}\n", .{@errorName(err)});
				break :blk false;
			};
			if (changed and !self.soon()) {
				self.release();
				self.hub.publish();
				self.earLater();
				self.settleLater();
			}
		}

		{
			self.write_mutex.lockUncancelable(self.io);
			defer self.write_mutex.unlock(self.io);
			self.dropActions();
			self.closed();
			connection.close();
		}
		self.allocator.free(connection.buffer);
		self.release();
		self.hub.publish();
		self.settleLater();
	}

	fn feel(self: *Lupa, mood: Face, ms: i64) void {
		self.mood = mood;
		self.mood_until = fmt.nowMs(self.io) + ms;
	}

	fn settleLater(self: *Lupa) void {
		if (self.hub.ipc == null) return;
		self.mutex.lockUncancelable(self.io);
		const left = self.mood_until - fmt.nowMs(self.io);
		const waits = self.mood != .idle and left > 0 and !self.settling;
		if (waits) self.settling = true;
		self.mutex.unlock(self.io);
		if (!waits) return;
		const thread = std.Thread.spawn(.{}, settle, .{self}) catch {
			self.settling = false;
			return;
		};
		thread.detach();
	}

	fn settle(self: *Lupa) void {
		while (true) {
			self.mutex.lockUncancelable(self.io);
			const left = self.mood_until - fmt.nowMs(self.io);
			if (left <= 0) {
				self.mood = .idle;
				self.settling = false;
			}
			self.mutex.unlock(self.io);
			if (left <= 0) break;
			sleep.ms(@intCast(left));
		}
		self.hub.publishOne("lupa");
	}

	fn guiding(self: *Lupa) bool {
		return if (self.note) |note| note.guide else false;
	}

	fn face(self: *Lupa, listening: bool) Face {
		if (listening) return .listening;
		if (self.confirm != null) return .blocked;
		if (self.active() != null) return switch (self.state) {
			.acting, .looking => if (self.guiding() or if (self.hands) |hands| hands.holding() else false) .controlling else .working,
			else => .thinking,
		};
		return if (fmt.nowMs(self.io) < self.mood_until) self.mood else .idle;
	}

	fn caption(self: *Lupa, shown: Face) []const u8 {
		return switch (shown) {
			.listening => self.heard,
			.blocked => if (self.confirm.?.want == .pick and self.confirm.?.text.len <= pill_len) self.confirm.?.text else "",
			.thinking, .working, .controlling => self.status,
			.idle, .done, .@"error" => "",
		};
	}

	fn release(self: *Lupa) void {
		const hands = self.hands orelse return;
		{
			self.mutex.lockUncancelable(self.io);
			defer self.mutex.unlock(self.io);
			if (self.active() != null) return;
		}
		hands.leave();
	}

	fn soon(self: *Lupa) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const now = fmt.nowMs(self.io);
		if (self.streaming and now - self.shown < reply_ms) return true;
		self.shown = now;
		return false;
	}

	fn closed(self: *Lupa) void {
		if (self.speech) |speech| speech.haltLupa();
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.pc_heard.items) |item| self.allocator.free(item.text);
		self.pc_heard.clearRetainingCapacity();
		const finished = self.state == .closed;
		self.fd = null;
		self.state = .closed;
		self.dropConfirm();
		self.allocator.free(self.draft);
		self.draft = self.unsent;
		self.unsent = &.{};
		var cut = self.draft.len > 0;
		for (self.turns.items) |*turn| {
			if (turn.end != null) continue;
			turn.end = .failed;
			cut = true;
		}
		setStr(self.allocator, &self.failure, if (cut or !finished) "Lupa stopped before it finished" else "") catch {};
		if (cut or !finished) self.feel(.@"error", sorry_ms);
	}

	fn fail(self: *Lupa, text: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		setStr(self.allocator, &self.failure, text) catch {};
		self.feel(.@"error", sorry_ms);
	}

	fn dropConfirm(self: *Lupa) void {
		if (self.confirm) |pending| {
			self.allocator.free(pending.text);
			pending.note.arena.deinit();
		}
		self.confirm = null;
	}

	fn dropSteps(self: *Lupa) void {
		for (self.steps.items) |text| self.allocator.free(text);
		self.steps.clearRetainingCapacity();
		self.dropNote();
	}

	fn dropNote(self: *Lupa) void {
		if (self.note) |note| note.arena.deinit();
		self.note = null;
	}

	fn find(self: *Lupa, id: i64) ?*Turn {
		for (self.turns.items) |*turn| if (turn.id == id) return turn;
		return null;
	}

	fn active(self: *Lupa) ?*Turn {
		for (self.turns.items) |*turn| if (turn.end == null) return turn;
		return null;
	}

	fn addTurn(self: *Lupa, value: json.Value) !*Turn {
		const from = std.meta.stringToEnum(Source, json.textAt(value, "from")) orelse return error.BadSource;
		try self.turns.ensureUnusedCapacity(self.allocator, 1);
		const text = try self.allocator.dupe(u8, json.textAt(value, "text"));
		if (self.turns.items.len == max_turns) {
			var oldest = self.turns.orderedRemove(0);
			oldest.deinit(self.allocator);
		}
		self.turns.appendAssumeCapacity(.{ .id = json.integer(json.field(value, "id")), .from = from, .text = text });
		return &self.turns.items[self.turns.items.len - 1];
	}

	fn setReply(self: *Lupa, turn: *Turn, text: []const u8) !void {
		try turn.reply.ensureTotalCapacity(self.allocator, text.len);
		turn.reply.clearRetainingCapacity();
		turn.reply.appendSliceAssumeCapacity(text);
	}

	fn clearTurns(self: *Lupa) void {
		for (self.turns.items) |*turn| turn.deinit(self.allocator);
		self.turns.clearRetainingCapacity();
	}

	fn apply(self: *Lupa, line: []const u8) !bool {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const value = (try json.parse(arena.allocator(), line)).value;
		const kind = std.meta.stringToEnum(Kind, json.textAt(value, "ev")) orelse return false;

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.streaming = kind == .reply and !json.flag(value, "done");
		switch (kind) {
			.session => {
				try setStr(self.allocator, &self.session, json.textAt(value, "session"));
				try setStr(self.allocator, &self.failure, "");
				try setStr(self.allocator, &self.status, "");
				self.dropConfirm();
				self.clearTurns();
				self.state = .idle;
				for (json.listAt(value, "turns")) |item| {
					const turn = try self.addTurn(item);
					try self.setReply(turn, json.textAt(item, "reply"));
					turn.end = std.meta.stringToEnum(End, json.textAt(item, "end"));
					if (turn.end == null) self.state = .thinking;
				}
			},
			.state => {
				self.state = std.meta.stringToEnum(State, json.textAt(value, "s")) orelse return error.BadState;
				if (self.state == .thinking) try setStr(self.allocator, &self.status, "");
			},
			.status => {
				const text = json.textAt(value, "text");
				try setStr(self.allocator, &self.status, text);
				if (self.active() != null and text.len > 0) {
					try self.steps.ensureUnusedCapacity(self.allocator, 1);
					if (self.steps.items.len == max_steps) self.allocator.free(self.steps.orderedRemove(0));
					self.steps.appendAssumeCapacity(try self.allocator.dupe(u8, text));
				}
			},
			.@"error" => {
				try setStr(self.allocator, &self.failure, json.textAt(value, "text"));
				self.feel(.@"error", sorry_ms);
			},
			.ask => {
				try setStr(self.allocator, &self.failure, "");
				self.feel(.idle, 0);
				if (self.active() == null) self.dropSteps();
				_ = try self.addTurn(value);
				if (std.mem.eql(u8, self.unsent, std.mem.trim(u8, json.textAt(value, "text"), " \t\r\n"))) try setStr(self.allocator, &self.unsent, "");
			},
			.reply => {
				const turn = self.active() orelse return false;
				try turn.reply.appendSlice(self.allocator, json.textAt(value, "text"));
				if (self.note == null or self.note.?.guide or json.field(value, "bubble") != null) {
					const note = try Note.keep(self.allocator, line);
					self.dropNote();
					self.note = note;
				}
			},
			.show => {
				var note = try Note.keep(self.allocator, line);
				note.text = json.textAt(note.value, "text");
				note.guide = true;
				self.dropNote();
				self.note = note;
			},
			.end => {
				const turn = self.find(json.integer(json.field(value, "id"))) orelse return false;
				const end = std.meta.stringToEnum(End, json.textAt(value, "end")) orelse return error.BadEnd;
				const text = json.textAt(value, "text");
				if (end != .cancelled) try self.setReply(turn, text);
				turn.end = end;
				try setStr(self.allocator, &self.status, "");
				switch (end) {
					.completed => self.feel(.done, cheer_ms),
					.failed, .timed_out => self.feel(.@"error", sorry_ms),
					.cancelled, .refused, .partial => self.feel(.idle, 0),
				}
				if (end == .cancelled) self.dropNote();
			},
			.confirm => {
				var note = try Note.keep(self.allocator, line);
				errdefer note.arena.deinit();
				const text = try self.allocator.dupe(u8, json.textAt(value, "q"));
				self.dropConfirm();
				self.dropNote();
				self.confirm = .{
					.id = json.integer(json.field(value, "id")),
					.text = text,
					.note = note,
					.want = if (json.listAt(value, "choices").len > 0) .pick else if (json.flag(value, "fill")) .fill else .yes,
					.spoken = std.mem.eql(u8, json.textAt(value, "from"), "voice"),
					.typed = std.mem.eql(u8, json.textAt(value, "from"), "cli"),
				};
			},
			.answered => {
				const pending = self.confirm orelse return false;
				if (pending.id != json.integer(json.field(value, "id"))) return true;
				if (self.active()) |turn| {
					const said = json.textAt(value, "text");
					const text = if (said.len > 0) try std.fmt.allocPrint(self.allocator, "{s} {s}", .{ pending.text, said }) else try self.allocator.dupe(u8, pending.text);
					errdefer self.allocator.free(text);
					try turn.asked.append(self.allocator, .{ .text = text, .yes = json.flag(value, "yes") });
					self.dropConfirm();
				} else self.dropConfirm();
			},
			.open => {
				const url = json.textAt(value, "url");
				if (std.mem.startsWith(u8, url, sign_in)) exec.detach(self.io, &.{ "xdg-open", url }) catch {};
				return false;
			},
			.models => self.plan = std.meta.stringToEnum(Plan, json.textAt(value, "plan")) orelse .off,
		}
		if (kind == .end or kind == .status) {
			if (self.active() == null) self.dropConfirm();
		}
		return true;
	}

	fn split(arena: Allocator, value: json.Value, placed: bool) ![]const json.Value {
		var out: std.ArrayList(json.Value) = .empty;
		for (json.listAt(value, "choices")) |choice| {
			const box = json.field(choice, "bubble") orelse .null;
			if ((box != .null) == placed) try out.append(arena, choice);
		}
		return out.items;
	}

	fn marks(self: *Lupa, arena: Allocator) ![]const json.Value {
		var out: std.ArrayList(json.Value) = .empty;
		const note = if (self.confirm) |pending| pending.note else self.note orelse return out.items;
		if (note.part("at") != .null) try out.append(arena, note.part("at"));
		for (json.listAt(note.value, "choices")) |choice| if (json.field(choice, "at")) |at| if (at != .null) try out.append(arena, at);
		return out.items;
	}

	pub fn render(self: *Lupa, writer: *Writer) !void {
		var scratch: std.heap.ArenaAllocator = .init(self.allocator);
		defer scratch.deinit();
		const arena = scratch.allocator();
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const ear: speechmod.Status = if (self.speech) |speech| speech.status() else .{};
		const listening = ear.use == .chat;
		try writer.print("{{\"running\":{},\"state\":\"{s}\",\"busy\":{},\"level\":{d:.3},\"paused\":{},\"heard\":", .{ self.fd != null, if (listening) "listening" else @tagName(self.state), self.active() != null or listening, if (listening or ear.use == .confirm) ear.level else 0, listening and ear.phase == .paused });
		try json.encodeText(writer, self.heard);
		try writer.writeAll(",\"session\":");
		try json.encodeText(writer, self.session);
		try writer.writeAll(",\"status\":");
		try json.encodeText(writer, self.status);
		try writer.writeAll(",\"failure\":");
		try json.encodeText(writer, self.failure);
		try writer.writeAll(",\"draft\":");
		try json.encodeText(writer, self.draft);
		try writer.writeAll(",\"last\":");
		try json.encodeText(writer, if (self.turns.items.len > 0) self.turns.items[self.turns.items.len - 1].text else "");
		try writer.writeAll(",\"confirm\":");
		const asked: ?Confirm = if (self.confirm) |pending| if (pending.typed) null else pending else null;
		if (asked) |pending| {
			try writer.print("{f}", .{std.json.fmt(.{
				.id = pending.id,
				.text = pending.text,
				.want = pending.want,
				.box = pending.note.part("bubble"),
				.target = pending.note.part("at"),
				.placed = try split(arena, pending.note.value, true),
				.loose = try split(arena, pending.note.value, false),
			}, .{})});
		} else try writer.writeAll("null");
		try writer.print(",\"plan\":\"{s}\"", .{@tagName(self.plan)});
		try writer.print(",\"steps\":{f},\"control\":{},\"microphone\":{},\"bubble\":", .{ std.json.fmt(if (self.active() != null) self.steps.items[0..self.steps.items.len -| 1] else &.{}, .{}), if (self.hands) |hands| hands.busy.load(.monotonic) else false, ear.use != null });
		if (self.note) |note| {
			const reply = if (self.turns.items.len > 0) self.turns.items[self.turns.items.len - 1].reply.items else "";
			try writer.print("{f}", .{std.json.fmt(.{
				.text = if (note.guide) note.text else reply,
				.guide = note.guide,
				.box = note.part("bubble"),
				.target = note.part("at"),
				.to = note.part("to"),
			}, .{})});
		} else try writer.writeAll("null");
		try writer.print(",\"marks\":{f}", .{std.json.fmt(try self.marks(arena), .{})});
		const shown = self.face(listening);
		try writer.print(",\"face\":\"{s}\",\"bar\":\"{s}\",\"retry\":{},\"hearing\":{},\"line\":", .{ @tagName(shown), if (shown != .idle) @tagName(shown) else if (self.harness) |harness| harness.run(harness.ctx) else "idle", self.broken() != null, ear.hearing });
		const plain = self.caption(shown);
		if (ear.hearing and plain.len > 0) {
			try json.encodeText(writer, try std.fmt.allocPrint(arena, "{s} · listening to the PC", .{plain}));
		} else if (ear.hearing) {
			try json.encodeText(writer, "Listening to the PC");
		} else try json.encodeText(writer, plain);
		try writer.writeAll(",\"look\":");
		try self.look.render(writer);
		try writer.print(",\"place\":{f}", .{std.json.fmt(self.place, .{})});
		try writer.writeAll(",\"turns\":[");
		for (self.turns.items, 0..) |turn, index| {
			if (index > 0) try writer.writeByte(',');
			try writer.print("{{\"id\":{d},\"from\":\"{s}\",\"end\":\"{s}\",\"text\":", .{ turn.id, @tagName(turn.from), if (turn.end) |end| @tagName(end) else "" });
			try json.encodeText(writer, turn.text);
			try writer.print(",\"asked\":{f}", .{std.json.fmt(turn.asked.items, .{})});
			try writer.writeAll(",\"reply\":");
			try json.encodeText(writer, turn.reply.items);
			try writer.writeByte('}');
		}
		try writer.writeAll("]}");
	}

	fn deinit(self: *Lupa) void {
		self.dropConfirm();
		self.clearTurns();
		self.turns.deinit(self.allocator);
		self.dropSteps();
		self.steps.deinit(self.allocator);
		for (self.pc_heard.items) |item| self.allocator.free(item.text);
		self.pc_heard.deinit(self.allocator);
		for ([_][]u8{ self.session, self.status, self.failure, self.draft, self.unsent, self.heard }) |text| self.allocator.free(text);
	}
};

fn testLupa(hub: *Hub, path: []const u8) Lupa {
	return .{ .allocator = std.testing.allocator, .io = std.testing.io, .hub = hub, .path = path };
}

fn expectRender(lupa: *Lupa, expected: []const u8) !void {
	var out: Writer.Allocating = .init(std.testing.allocator);
	defer out.deinit();
	try lupa.render(&out.writer);
	try std.testing.expectEqualStrings(expected, out.written());
}

test "typed and spoken turns land in one transcript" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	for ([_][]const u8{
		"{\"ev\":\"session\",\"session\":\"s1\",\"turns\":[]}",
		"{\"ev\":\"models\",\"now\":\"home\",\"local\":true,\"loaded\":true,\"plan\":\"in\",\"list\":[\"default\",\"home\"]}",
		"{\"ev\":\"ask\",\"id\":1,\"from\":\"shell\",\"text\":\"organize Downloads\"}",
		"{\"ev\":\"reply\",\"text\":\"Sor\",\"done\":false}",
		"{\"ev\":\"reply\",\"text\":\"ted.\",\"done\":false}",
		"{\"ev\":\"end\",\"id\":1,\"end\":\"timed_out\",\"text\":\"Sorted.\"}",
		"{\"ev\":\"ask\",\"id\":2,\"from\":\"voice\",\"text\":\"except ISOs\"}",
		"{\"ev\":\"reply\",\"text\":\"Kept\",\"done\":false}",
	}) |line| try std.testing.expect(try lupa.apply(line));
	try expectRender(&lupa, "{\"running\":false,\"state\":\"idle\",\"busy\":true,\"level\":0.000,\"paused\":false,\"heard\":\"\",\"session\":\"s1\",\"status\":\"\",\"failure\":\"\",\"draft\":\"\",\"last\":\"except ISOs\",\"confirm\":null,\"plan\":\"in\",\"steps\":[],\"control\":false,\"microphone\":false,\"bubble\":{\"text\":\"Kept\",\"guide\":false,\"box\":null,\"target\":null,\"to\":null},\"marks\":[],\"face\":\"thinking\",\"bar\":\"thinking\",\"retry\":false,\"hearing\":false,\"line\":\"\",\"look\":{\"scheme\":\"violet\",\"top\":\"#f2b4ff\",\"low\":\"#9168ff\",\"spot\":\"#6242fa\",\"dark\":\"#1a0349\",\"pill\":\"#f3e6ff\",\"bubble\":\"white\",\"say\":\"#ffffff\",\"ink\":\"#101010\",\"mark\":\"#9168ff\",\"tinted\":false},\"place\":null,\"turns\":[" ++
		"{\"id\":1,\"from\":\"shell\",\"end\":\"timed_out\",\"text\":\"organize Downloads\",\"asked\":[],\"reply\":\"Sorted.\"}," ++
		"{\"id\":2,\"from\":\"voice\",\"end\":\"\",\"text\":\"except ISOs\",\"asked\":[],\"reply\":\"Kept\"}]}");
	try std.testing.expect(!try lupa.apply("{\"ev\":\"window\",\"kind\":\"openwindow\",\"id\":\"0x1\"}"));
}

test "a stale or answered confirmation cannot be answered" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const answer = (try json.parse(a, "{\"id\":7,\"yes\":true}")).value;

	try std.testing.expectError(error.NothingToConfirm, lupa.call("confirm", answer, a));
	_ = try lupa.apply("{\"ev\":\"confirm\",\"id\":8,\"q\":\"Delete 3 files?\",\"from\":\"shell\"}");
	try std.testing.expectError(error.StaleConfirm, lupa.call("confirm", answer, a));
	_ = try lupa.apply("{\"ev\":\"answered\",\"id\":8,\"yes\":false}");
	try std.testing.expect(lupa.confirm == null);
}

test "a question from the terminal is left to the terminal" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	for ([_][]const u8{ "shell", "cli" }, [_]bool{ false, true }) |from, hidden| {
		var line: [96]u8 = undefined;
		_ = try lupa.apply(try std.fmt.bufPrint(&line, "{{\"ev\":\"confirm\",\"id\":8,\"q\":\"Send it?\",\"from\":\"{s}\"}}", .{from}));
		var out: Writer.Allocating = .init(std.testing.allocator);
		defer out.deinit();
		try lupa.render(&out.writer);
		try std.testing.expectEqual(hidden, std.mem.indexOf(u8, out.written(), "\"confirm\":null") != null);
		try faceIs(&lupa, .blocked);
	}
}

test "a question and its answer stay in the chat" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	for ([_][]const u8{
		"{\"ev\":\"ask\",\"id\":1,\"from\":\"shell\",\"text\":\"write to Ana\"}",
		"{\"ev\":\"confirm\",\"id\":8,\"q\":\"Send it to Ana?\",\"from\":\"shell\"}",
	}) |line| _ = try lupa.apply(line);
	try std.testing.expectEqual(@as(?i64, 8), lupa.pendingId());
	_ = try lupa.apply("{\"ev\":\"answered\",\"id\":8,\"yes\":true}");
	try std.testing.expectEqual(@as(?i64, null), lupa.pendingId());
	const asked = lupa.turns.items[0].asked.items[0];
	try std.testing.expect(asked.yes);
	try std.testing.expectEqualStrings("Send it to Ana?", asked.text);
}

fn faceIs(lupa: *Lupa, expected: Face) !void {
	try std.testing.expectEqual(expected, lupa.face(false));
}

test "the face follows the turn and settles by itself" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	_ = try lupa.apply("{\"ev\":\"session\",\"session\":\"s1\",\"turns\":[]}");
	try faceIs(&lupa, .idle);
	try std.testing.expectEqual(Face.listening, lupa.face(true));
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":1,\"from\":\"shell\",\"text\":\"one\"}");
	_ = try lupa.apply("{\"ev\":\"state\",\"s\":\"thinking\"}");
	try faceIs(&lupa, .thinking);
	_ = try lupa.apply("{\"ev\":\"state\",\"s\":\"looking\"}");
	try faceIs(&lupa, .working);
	_ = try lupa.apply("{\"ev\":\"state\",\"s\":\"acting\"}");
	try faceIs(&lupa, .working);
	_ = try lupa.apply("{\"ev\":\"show\",\"text\":\"This one\",\"at\":{\"x\":1,\"y\":2,\"w\":3,\"h\":4}}");
	try faceIs(&lupa, .controlling);
	_ = try lupa.apply("{\"ev\":\"state\",\"s\":\"looking\"}");
	try faceIs(&lupa, .controlling);
	_ = try lupa.apply("{\"ev\":\"confirm\",\"id\":3,\"q\":\"Send it?\",\"from\":\"shell\"}");
	try faceIs(&lupa, .blocked);
	_ = try lupa.apply("{\"ev\":\"answered\",\"id\":3,\"yes\":true}");
	_ = try lupa.apply("{\"ev\":\"end\",\"id\":1,\"end\":\"completed\",\"text\":\"\"}");
	try faceIs(&lupa, .done);
	lupa.mood_until = 0;
	try faceIs(&lupa, .idle);
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":2,\"from\":\"shell\",\"text\":\"two\"}");
	_ = try lupa.apply("{\"ev\":\"end\",\"id\":2,\"end\":\"failed\",\"text\":\"No connection\"}");
	try faceIs(&lupa, .@"error");
	try std.testing.expectEqualStrings("two", lupa.broken().?.text);
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":3,\"from\":\"shell\",\"text\":\"three\"}");
	try std.testing.expect(lupa.broken() == null and lupa.face(false) != .@"error");
	_ = try lupa.apply("{\"ev\":\"end\",\"id\":3,\"end\":\"cancelled\",\"text\":\"\"}");
	try faceIs(&lupa, .idle);
}

test "a pick takes one label by name and a fill takes the words" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	_ = try lupa.apply("{\"ev\":\"confirm\",\"id\":1,\"q\":\"Which report?\",\"from\":\"shell\",\"choices\":[{\"label\":\"Final, today\",\"at\":{\"x\":1,\"y\":2,\"w\":3,\"h\":4}},{\"label\":\"Draft, Monday\"}]}");
	const pick = lupa.confirm.?;
	try std.testing.expectEqualStrings("Which report?", lupa.caption(.blocked));
	try std.testing.expectEqualStrings("Final, today", pick.read("Final.", true).?.yes);
	try std.testing.expectEqualStrings("Draft, Monday", pick.read("draft", false).?.yes);
	try std.testing.expect(pick.read("cancel", true).? == .no and pick.read("maybe later", false) == null and pick.read("yes", true) == null);
	try std.testing.expect(pick.read("a", true) == null);
	_ = try lupa.apply("{\"ev\":\"confirm\",\"id\":2,\"q\":\"What subject?\",\"from\":\"shell\",\"fill\":true}");
	const fill = lupa.confirm.?;
	try std.testing.expectEqualStrings("Q4 report", fill.read(" Q4 report ", false).?.yes);
	try std.testing.expect(fill.read("cancel", true).? == .no);
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	try std.testing.expectError(error.NoAnswer, lupa.call("confirm", (try json.parse(a, "{\"id\":2,\"yes\":true}")).value, a));
}

test "a lost agent fails the open turn and hands the unsent text back" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	_ = try lupa.apply("{\"ev\":\"session\",\"session\":\"s1\",\"turns\":[]}");
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":1,\"from\":\"shell\",\"text\":\"one\"}");
	try setStr(std.testing.allocator, &lupa.unsent, "two");
	lupa.closed();
	try std.testing.expectEqual(End.failed, lupa.turns.items[0].end.?);
	try std.testing.expectEqualStrings("two", lupa.draft);
	try std.testing.expect(lupa.failure.len > 0);
}

test "an agent error shows until the next message" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	try std.testing.expect(try lupa.apply("{\"ev\":\"error\",\"text\":\"No microphone found\"}"));
	try std.testing.expectEqualStrings("No microphone found", lupa.failure);
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":1,\"from\":\"shell\",\"text\":\"one\"}");
	try std.testing.expectEqualStrings("", lupa.failure);
}

const Dropped = struct {
	text: [32]u8 = undefined,
	len: usize = 0,

	fn run(ctx: *anyopaque, task: []const u8) void {
		const self: *Dropped = @ptrCast(@alignCast(ctx));
		@memcpy(self.text[0..task.len], task);
		self.len = task.len;
	}
};

test "stop drops the queued actions of the open turn even when the agent is gone" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	var dropped: Dropped = .{};
	lupa.cancel = .{ .ctx = &dropped, .run = Dropped.run };
	_ = try lupa.apply("{\"ev\":\"session\",\"session\":\"s1\",\"turns\":[{\"id\":3,\"from\":\"shell\",\"text\":\"a\",\"reply\":\"\",\"end\":\"completed\"}]}");
	std.testing.allocator.free(try lupa.call("stop", .null, std.testing.allocator));
	try std.testing.expectEqual(@as(usize, 0), dropped.len);
	_ = try lupa.apply("{\"ev\":\"ask\",\"id\":4,\"from\":\"shell\",\"text\":\"b\"}");
	std.testing.allocator.free(try lupa.call("stop", .null, std.testing.allocator));
	try std.testing.expectEqualStrings("s1/4", dropped.text[0..dropped.len]);
}

test "an idle close is not a failure" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	_ = try lupa.apply("{\"ev\":\"session\",\"session\":\"s1\",\"turns\":[]}");
	_ = try lupa.apply("{\"ev\":\"state\",\"s\":\"closed\"}");
	lupa.closed();
	try std.testing.expectEqualStrings("", lupa.failure);
}

fn waitClosed(lupa: *Lupa) !void {
	var tries: usize = 0;
	while (lupa.current() != null) : (tries += 1) {
		if (tries == 500) return error.StillOpen;
		try std.testing.io.sleep(.fromMilliseconds(10), .awake);
	}
	lupa.write_mutex.lockUncancelable(std.testing.io);
	lupa.write_mutex.unlock(std.testing.io);
	try std.testing.io.sleep(.fromMilliseconds(50), .awake);
}

test "the bridge reports a missing agent, then talks to one over its socket" {
	const allocator = std.testing.allocator;
	var hub: Hub = .{ .allocator = allocator, .io = std.testing.io };
	defer hub.deinit();
	const path = try std.fmt.allocPrint(allocator, "/tmp/lupa-{d}.sock", .{linux.getpid()});
	defer allocator.free(path);
	defer std.Io.Dir.cwd().deleteFile(std.testing.io, path) catch {};
	var lupa = testLupa(&hub, path);
	defer lupa.deinit();
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	try std.testing.expectError(error.ConnectFailed, lupa.call("send", .{ .string = "hi" }, a));
	try std.testing.expectEqualStrings("Lupa is not running", lupa.failure);
	_ = try lupa.call("stop", .null, a);

	const server = try sock.Server.init(path);
	defer server.close();
	_ = try lupa.call("send", .{ .string = " hi " }, a);
	const fd = try server.accept();
	var buffer: [1024]u8 = undefined;
	var peer: sock.Connection = .{ .fd = fd, .buffer = &buffer };
	try std.testing.expectEqualStrings("{\"sub\":true}", (try peer.readLine()).?);
	try std.testing.expectEqualStrings("{\"ask\":{\"text\":\"hi\",\"from\":\"shell\",\"local\":false}}", (try peer.readLine()).?);
	_ = try lupa.call("send", (try json.parse(a, "{\"text\":\"and this\",\"source\":\"voice\"}")).value, a);
	try std.testing.expectEqualStrings("{\"ask\":{\"text\":\"and this\",\"from\":\"voice\",\"local\":false}}", (try peer.readLine()).?);
	try std.testing.expectError(error.NoSpeech, lupa.call("listen", .{ .string = "toggle" }, a));
	_ = try lupa.call("stop", .null, a);
	try std.testing.expectEqualStrings("{\"stop\":true}", (try peer.readLine()).?);
	_ = try lupa.call("plan", .{ .string = "in" }, a);
	try std.testing.expectEqualStrings("{\"plan\":true}", (try peer.readLine()).?);
	peer.close();
	try waitClosed(&lupa);
	try std.testing.expectEqualStrings("and this", lupa.draft);

	Lupa.rejoin(&lupa);
	var again: sock.Connection = .{ .fd = try server.accept(), .buffer = &buffer };
	try std.testing.expectEqualStrings("{\"sub\":true}", (try again.readLine()).?);
	again.close();
	try waitClosed(&lupa);
}

test "what the computer played is kept with its times until taken" {
	var hub: Hub = .{ .allocator = std.testing.allocator, .io = std.testing.io };
	var lupa = testLupa(&hub, "");
	defer lupa.deinit();
	lupa.addHeard(" open the wallet ", 1_700_000_000_000);
	const lines = try lupa.call("heard", .null, std.testing.allocator);
	defer std.testing.allocator.free(lines);
	var parsed = try json.parse(std.testing.allocator, lines);
	defer parsed.deinit();
	const first = json.listAt(parsed.value, "lines")[0];
	try std.testing.expectEqualStrings("open the wallet", json.textAt(first, "text"));
	try std.testing.expectEqual(@as(i64, 1_700_000_000_000), json.integer(json.field(first, "at")));
	try std.testing.expect(json.textAt(first, "time").len == 8);
	const empty = try lupa.call("heard", .null, std.testing.allocator);
	defer std.testing.allocator.free(empty);
	try std.testing.expectEqualStrings("{\"lines\":[]}", empty);
}

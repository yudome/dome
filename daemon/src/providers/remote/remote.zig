const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const exec = @import("../../lib/sys/exec.zig");
const inhibit = @import("../../lib/sys/inhibit.zig");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");
const hook = @import("../../lib/sys/hook.zig");
const fmt = @import("../../lib/text/fmt.zig");
const json = @import("../../lib/text/json.zig");
const str = @import("../../lib/text/str.zig");
const looper = @import("../../services/loop.zig");
const settings_service = @import("../../services/settings.zig");
const Settings = settings_service.Settings;
const Save = settings_service.Save;

const alertsmod = @import("alerts.zig");
const covermod = @import("cover.zig");
const greeter = @import("greeter.zig");
const stage = @import("../../services/stage.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const first_wait_ms = 1_000;
const longest_wait_ms = 60_000;
const rest_ms = 3_600_000;
const steady_ms = 60_000;

pub const Notes = struct {
	ctx: *anyopaque,
	show: *const fn (ctx: *anyopaque, summary: []const u8, body: []const u8, label: []const u8, action: hook.Hook) void,
};

pub const Probe = struct {
	ctx: *anyopaque,
	read: *const fn (ctx: *anyopaque, a: Allocator) anyerror!alertsmod.Reading,
};

const alerts_ms = 25_000;

/// An unlock is told only after its fade, so one that began from afar may come after the line is gone.
const unlock_ms = 2_000;

const State = enum { off, starting, on, offline, failed };

pub const Remote = struct {
	allocator: Allocator,
	io: Io,
	hub: *hubmod.Hub,
	spawn: *const fn (io: Io, a: Allocator, relay: []const u8) anyerror!std.process.Child = helper,
	ask: *const fn (io: Io, a: Allocator, words: []const []const u8) anyerror![]u8 = once,
	save: ?Save = null,
	notes: ?Notes = null,
	probe: ?Probe = null,
	guard: ?covermod.Guard = null,
	cover: covermod.Cover,
	hands: bool = false,
	hands_left: i64 = std.math.minInt(i32),
	stands: bool = false,
	standing: std.atomic.Value(bool) = .init(false),
	lock_after: bool = false,
	alerts: alertsmod.Alerts,
	alerts_mutex: Io.Mutex = .init,
	alerts_at: i64 = 0,
	mutex: Io.Mutex = .init,
	loop: looper.Loop = .{ .interval_ms = first_wait_ms, .max_ms = longest_wait_ms },
	on: std.atomic.Value(bool) = .init(false),
	relay: []u8 = &.{},
	state: State = .off,
	trouble: []u8 = &.{},
	input: ?Io.File = null,
	devices: []u8 = &.{},
	sessions: []u8 = &.{},
	link: []u8 = &.{},
	link_until: i64 = 0,
	awake_fd: c_int = -1,

	pub const commands = [_]catalog.Command(Remote){
		.{ .spec = .{ .name = "disconnect", .summary = "Disconnect every other computer until someone unlocks this one in person", .args = &.{catalog.b("disconnect")}, .safety = .confirm, .hidden = true }, .run = cmdDisconnect },
	};

	pub const calls = [_]catalog.Call(Remote){
		.{ .spec = .{ .name = "set", .summary = "Let paired computers reach this one, or not", .args = &.{ catalog.opt(catalog.b("on")), catalog.opt(catalog.s("relay")) }, .safety = .confirm, .hidden = true }, .run = callSet },
		.{ .spec = .{ .name = "link", .summary = "Make a link that pairs one computer", .args = &.{}, .safety = .confirm, .hidden = true }, .run = callLink },
		.{ .spec = .{ .name = "devices", .summary = "List paired computers", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callDevices },
		.{ .spec = .{ .name = "log", .summary = "What paired computers did here", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callLog },
		.{ .spec = .{ .name = "rights", .summary = "Change what a paired computer may do", .args = &.{ catalog.s("id"), catalog.a("rights") }, .safety = .confirm, .hidden = true }, .run = callRights },
		.{ .spec = .{ .name = "remove", .summary = "Cut off a paired computer", .args = &.{catalog.s("id")}, .safety = .confirm, .hidden = true }, .run = callRemove },
		.{ .spec = .{ .name = "alerts", .summary = "Problems on this computer right now", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callAlerts },
		.{ .spec = .{ .name = "hide", .summary = "Hide this computer's screen while another one uses it", .args = &.{ catalog.b("on"), catalog.i("by"), catalog.opt(catalog.i("width")), catalog.opt(catalog.i("height")) }, .safety = .confirm, .hidden = true }, .run = callHide },
		.{ .spec = .{ .name = "beat", .summary = "Whoever hid the screen is still there", .args = &.{catalog.i("by")}, .safety = .safe, .hidden = true }, .run = callBeat },
		.{ .spec = .{ .name = "status", .summary = "Whether this computer can be reached, and who is connected", .args = &.{}, .safety = .safe, .hidden = true, .reads = true }, .run = callStatus },
	};

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub) !*Remote {
		const self = try allocator.create(Remote);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .alerts = .{ .allocator = allocator }, .cover = .{ .io = io, .allocator = allocator } };
		self.cover.ctx = self;
		self.cover.changed = coverChanged;
		return self;
	}

	pub fn provider(self: *Remote) hubmod.Provider {
		return hubmod.Provider.of(Remote, "remote", self);
	}

	pub fn start(self: *Remote) !void {
		self.follow();
		const thread = try std.Thread.spawn(.{}, tend, .{self});
		thread.detach();
	}

	pub fn wanted(self: *Remote) bool {
		return self.on.load(.monotonic);
	}

	pub fn changed(ctx: *anyopaque) void {
		const self: *Remote = @ptrCast(@alignCast(ctx));
		self.follow();
	}

	fn follow(self: *Remote) void {
		const cfg = Settings.load(self.io, self.allocator) orelse return;
		defer cfg.deinit();
		const on = cfg.flag("remoteOn", false);
		const relay = cfg.text("remoteRelay", self.allocator);
		defer if (relay) |text| self.allocator.free(text);
		self.lock();
		const moved = !std.mem.eql(u8, self.relay, relay orelse "");
		if (moved) self.set(&self.relay, relay orelse "");
		const flipped = self.on.swap(on, .monotonic) != on;
		if (flipped or moved) self.hangUp();
		if (flipped) self.state = if (on) .starting else .off;
		if (flipped) self.set(&self.trouble, "");
		if (on and self.awake_fd < 0) self.awake_fd = inhibit.take("idle", "other computers may connect", "block");
		if (!on) {
			inhibit.release(self.awake_fd);
			self.awake_fd = -1;
		}
		self.unlock();
		if (!flipped and !moved) return;
		self.loop.wake();
		self.hub.publishOne("remote");
	}

	fn hangUp(self: *Remote) void {
		if (self.input) |file| file.close(self.io);
		self.input = null;
	}

	fn tend(self: *Remote) void {
		self.cover.mend();
		self.reread(self.allocator);
		self.loop.run(Remote, self, serve);
	}

	fn serve(self: *Remote) looper.Next {
		if (!self.wanted()) return .{ .after = rest_ms };
		const began = fmt.nowMs(self.io);
		self.attend() catch |err| self.fail(switch (err) {
			error.FileNotFound => "dome-remote is not installed: run nix run .#install -- lupa",
			else => "dome-remote stopped",
		});
		if (!self.wanted()) return .{ .after = rest_ms };
		return if (fmt.nowMs(self.io) - began > steady_ms) .{ .after = first_wait_ms } else .fail;
	}

	fn attend(self: *Remote) !void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		self.lock();
		const relay = arena.allocator().dupe(u8, self.relay) catch "";
		self.unlock();
		var child = try self.spawn(self.io, arena.allocator(), relay);
		defer _ = child.wait(self.io) catch {};
		self.lock();
		if (self.wanted()) self.input = child.stdin else child.stdin.?.close(self.io);
		self.unlock();
		child.stdin = null;

		const buffer = try self.allocator.alloc(u8, 256 * 1024);
		defer self.allocator.free(buffer);
		var lines: sock.Connection = .{ .fd = child.stdout.?.handle, .buffer = buffer };
		while (lines.readLine() catch null) |line| self.apply(line);

		self.lock();
		const asked = self.input == null;
		self.hangUp();
		self.set(&self.sessions, "");
		const relock = self.handsOn(false);
		self.unlock();
		self.cover.end(.lost);
		if (relock) self.lockAgain();
		self.hub.publishOne("remote");
		if (!asked) return error.Stopped;
	}

	/// True once, when the last computer that had the controls is gone and it was unlocked meanwhile.
	fn handsOn(self: *Remote, on: bool) bool {
		if (self.hands and !on) self.hands_left = fmt.nowMs(self.io);
		self.hands = on;
		if (on or !self.lock_after) return false;
		self.lock_after = false;
		return true;
	}

	fn lockAgain(self: *Remote) void {
		if (self.guard) |guard| guard.lock(guard.ctx);
	}

	/// An unlock while another computer has the controls may be theirs, so it lets nobody back in.
	pub fn unlocked(ctx: *anyopaque) void {
		const self: *Remote = @ptrCast(@alignCast(ctx));
		self.lock();
		const late = !self.hands and fmt.nowMs(self.io) - self.hands_left < unlock_ms;
		const theirs = self.hands or late;
		if (self.hands) self.lock_after = true;
		const known = self.devices.len > "[]".len;
		self.unlock();
		if (late) self.lockAgain();
		if (theirs or !known) return;
		const thread = std.Thread.spawn(.{}, tellAlone, .{ self, "let-in" }) catch return;
		thread.detach();
	}

	fn tellAlone(self: *Remote, word: []const u8) void {
		const said = self.told(self.allocator, &.{word}) catch |err| return std.debug.print("dome-remote {s}: {s}\n", .{ word, @errorName(err) });
		self.allocator.free(said);
	}

	fn cmdDisconnect(self: *Remote, value: json.Value) void {
		if (json.flag(value, "disconnect")) self.tellAlone("stop");
	}

	/// The login screen has no snapshot, so the seat is told who is connected.
	fn stand(self: *Remote) void {
		while (true) {
			if (self.signNow()) |words| {
				defer self.allocator.free(words);
				greeter.stand(self.io, self.allocator, words, self, stillSaid) catch |err| if (err == error.Disconnected) self.tellAlone("stop");
				self.io.sleep(.fromMilliseconds(500), .awake) catch {};
				continue;
			}
			self.standing.store(false, .release);
			const again = self.signNow() orelse return;
			self.allocator.free(again);
			if (self.standing.swap(true, .acq_rel)) return;
		}
	}

	fn signNow(self: *Remote) ?[]u8 {
		self.lock();
		defer self.unlock();
		var out: Io.Writer.Allocating = .init(self.allocator);
		defer out.deinit();
		self.writeSign(&out.writer) catch return null;
		const said = json.parse(self.allocator, out.written()) catch return null;
		defer said.deinit();
		return if (said.value != .string or said.value.string.len == 0) null else self.allocator.dupe(u8, said.value.string) catch null;
	}

	fn stillSaid(ctx: *anyopaque, words: []const u8) bool {
		const self: *Remote = @ptrCast(@alignCast(ctx));
		const now = self.signNow() orelse return false;
		defer self.allocator.free(now);
		return std.mem.eql(u8, now, words);
	}

	fn writeSign(self: *Remote, writer: *Io.Writer) !void {
		const parsed = json.parse(self.allocator, if (self.sessions.len > 0) self.sessions else "[]") catch return writer.writeAll("\"\"");
		defer parsed.deinit();
		var text: Io.Writer.Allocating = .init(self.allocator);
		defer text.deinit();
		const all = json.list(parsed.value);
		var shown: usize = 0;
		for (all, 0..) |one, i| {
			const name = json.textAt(one, "name");
			const twice = for (all[0..i]) |before| {
				if (std.mem.eql(u8, json.textAt(before, "name"), name)) break true;
			} else false;
			if (twice) continue;
			if (shown > 0) try text.writer.writeAll(" and ");
			try text.writer.print("\"{s}\"", .{name});
			shown += 1;
		}
		if (shown > 0) try text.writer.print(" {s} connected to this PC remotely", .{if (shown == 1) "is" else "are"});
		try writer.print("{f}", .{std.json.fmt(text.written(), .{})});
	}

	fn fail(self: *Remote, why: []const u8) void {
		self.lock();
		if (self.wanted()) {
			self.state = .failed;
			self.set(&self.trouble, why);
		}
		self.unlock();
		self.hub.publishOne("remote");
	}

	fn apply(self: *Remote, line: []const u8) void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const value = (json.parse(a, line) catch return).value;
		self.lock();
		if (json.field(value, "online") != null and self.wanted()) {
			self.state = if (json.flag(value, "online")) .on else .offline;
			self.set(&self.trouble, "");
		}
		var relock = false;
		var left = false;
		if (json.field(value, "sessions")) |sessions| {
			self.keep(a, &self.sessions, sessions);
			relock = self.handsOn(for (json.list(sessions)) |one| {
				if (json.flag(one, "hands")) break true;
			} else false);
			left = for (json.list(sessions)) |one| {
				if (json.integer(json.field(one, "n")) == self.cover.by.load(.acquire)) break false;
			} else true;
		}
		const old = if (self.devices.len > 0) a.dupe(u8, self.devices) catch "" else "";
		if (json.field(value, "devices")) |devices| self.keep(a, &self.devices, devices);
		self.unlock();
		if (self.stands and json.field(value, "sessions") != null and !self.standing.swap(true, .acq_rel)) {
			if (std.Thread.spawn(.{}, stand, .{self})) |thread| thread.detach() else |_| self.standing.store(false, .release);
		}
		if (left) self.cover.end(.lost);
		if (relock) self.lockAgain();
		if (json.field(value, "devices")) |devices| if (old.len > 0) self.welcome(a, old, json.list(devices));
		self.hub.publishOne("remote");
	}

	fn keep(self: *Remote, a: Allocator, slot: *[]u8, value: json.Value) void {
		self.set(slot, std.fmt.allocPrint(a, "{f}", .{std.json.fmt(value, .{})}) catch return);
	}

	fn welcome(self: *Remote, a: Allocator, old: []const u8, now: []const json.Value) void {
		const before = json.list((json.parse(a, old) catch return).value);
		for (now) |device| {
			const id = json.textAt(device, "id");
			const known = for (before) |one| {
				if (std.mem.eql(u8, json.textAt(one, "id"), id) and json.integer(json.field(one, "added")) == json.integer(json.field(device, "added"))) break true;
			} else false;
			if (known) continue;
			self.lock();
			self.set(&self.link, "");
			self.unlock();
			if (std.fmt.allocPrint(a, "{s} was paired with this computer.", .{json.textAt(device, "name")})) |text| {
				self.alerts_mutex.lockUncancelable(self.io);
				defer self.alerts_mutex.unlock(self.io);
				self.alerts.tell(fmt.nowMs(self.io), std.fmt.allocPrint(a, "paired {s}", .{id}) catch "paired", text) catch {};
			} else |_| {}
			const notes = self.notes orelse continue;
			const guest = self.allocator.create(Guest) catch continue;
			guest.* = .{ .remote = self, .id = self.allocator.dupe(u8, id) catch continue };
			const body = std.fmt.allocPrint(a, "{s} can see this PC now.", .{json.textAt(device, "name")}) catch continue;
			notes.show(notes.ctx, "A new computer was paired", body, "Remove", .{ .ctx = guest, .run = Guest.remove });
		}
	}

	pub fn render(self: *Remote, writer: *Io.Writer) !void {
		self.lock();
		defer self.unlock();
		const now = fmt.nowMs(self.io);
		try writer.print("{{\"on\":{},\"state\":\"{t}\",\"trouble\":{f},\"relay\":{f},\"devices\":{s},\"sessions\":{s},\"sign\":", .{
			self.wanted(), self.state, std.json.fmt(self.trouble, .{}), std.json.fmt(self.relay, .{}), if (self.devices.len > 0) self.devices else "[]", if (self.sessions.len > 0) self.sessions else "[]",
		});
		try self.writeSign(writer);
		try writer.print(",\"cover\":\"{s}\",\"link\":", .{if (self.cover.covered()) stage.name else ""});
		if (self.link.len > 0 and now < self.link_until) try writer.writeAll(self.link) else try writer.writeAll("null");
		try writer.writeByte('}');
	}

	fn callSet(self: *Remote, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const save = self.save orelse return error.NoSettings;
		const on = json.field(args, "on");
		const relay = json.field(args, "relay");
		if (on == null and relay == null) return error.NoValue;
		if (relay) |text| {
			if (text != .string or text.string.len > 200) return error.WrongType;
			if (text.string.len > 0 and !std.mem.startsWith(u8, text.string, "https://") and !std.mem.startsWith(u8, text.string, "http://")) return error.NotAnAddress;
		}
		if (on) |value| {
			if (value != .bool) return error.WrongType;
			try save.run(save.ctx, allocator, "remoteOn", value);
		}
		if (relay) |text| try save.run(save.ctx, allocator, "remoteRelay", text);
		self.follow();
		return allocator.dupe(u8, "{}");
	}

	fn callLink(self: *Remote, _: json.Value, allocator: Allocator) anyerror![]u8 {
		if (!self.wanted()) return error.RemoteIsOff;
		const made = try self.told(allocator, &.{"link"});
		const parsed = try json.parse(allocator, made);
		defer parsed.deinit();
		self.lock();
		self.set(&self.link, made);
		self.link_until = fmt.nowMs(self.io) + json.integer(json.field(parsed.value, "seconds")) * 1000;
		self.unlock();
		self.hub.publishOne("remote");
		return made;
	}

	fn callHide(self: *Remote, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const by = json.integer(json.field(args, "by"));
		if (!json.flag(args, "on")) {
			if (self.cover.by.load(.acquire) == by) self.cover.end(.clean);
			return allocator.dupe(u8, "{}");
		}
		self.cover.guard = self.guard;
		try self.cover.hide(by, .of(json.integer(json.field(args, "width")), json.integer(json.field(args, "height"))));
		return allocator.dupe(u8, "{\"output\":\"" ++ stage.name ++ "\"}");
	}

	fn callBeat(self: *Remote, args: json.Value, allocator: Allocator) anyerror![]u8 {
		if (self.cover.by.load(.acquire) == json.integer(json.field(args, "by"))) self.cover.beat();
		return std.fmt.allocPrint(allocator, "{{\"hidden\":{}}}", .{self.cover.covered()});
	}

	fn coverChanged(ctx: *anyopaque, how: ?covermod.End) void {
		const self: *Remote = @ptrCast(@alignCast(ctx));
		self.hub.publishOne("remote");
		if (how == .escape) self.tellAlone("stop");
	}

	fn callDevices(self: *Remote, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.told(allocator, &.{"devices"});
	}

	fn callLog(self: *Remote, _: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.told(allocator, &.{"log"});
	}

	fn callAlerts(self: *Remote, _: json.Value, allocator: Allocator) anyerror![]u8 {
		self.alerts_mutex.lockUncancelable(self.io);
		defer self.alerts_mutex.unlock(self.io);
		const now = fmt.nowMs(self.io);
		if (self.probe) |probe| if (now - self.alerts_at >= alerts_ms) {
			var arena: std.heap.ArenaAllocator = .init(self.allocator);
			defer arena.deinit();
			try self.alerts.judge(now, try probe.read(probe.ctx, arena.allocator()), self.limits());
			self.alerts_at = now;
		};
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try self.alerts.write(&out.writer);
		return out.toOwnedSlice();
	}

	fn limits(self: *Remote) alertsmod.Limits {
		const cfg = Settings.load(self.io, self.allocator) orelse return .{};
		defer cfg.deinit();
		return .{ .disk = @floatFromInt(cfg.int("alertDiskPercent", 95)), .heat = @floatFromInt(cfg.int("alertHeatCelsius", 90)), .memory = @floatFromInt(cfg.int("alertMemoryPercent", 95)) };
	}

	fn callRights(self: *Remote, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const id = json.textAt(args, "id");
		if (!plainId(id)) return error.NoSuchComputer;
		var words: std.ArrayList([]const u8) = .empty;
		defer words.deinit(allocator);
		try words.appendSlice(allocator, &.{ "rights", id });
		for (json.listAt(args, "rights")) |right| try words.append(allocator, json.text(right));
		if (words.items.len == 2) return error.NoRights;
		const said = try self.told(allocator, words.items);
		self.reread(allocator);
		return said;
	}

	fn callRemove(self: *Remote, args: json.Value, allocator: Allocator) anyerror![]u8 {
		return self.remove(allocator, json.textAt(args, "id"));
	}

	fn remove(self: *Remote, allocator: Allocator, id: []const u8) ![]u8 {
		if (!plainId(id)) return error.NoSuchComputer;
		const said = try self.told(allocator, &.{ "remove", id });
		self.reread(allocator);
		return said;
	}

	fn reread(self: *Remote, allocator: Allocator) void {
		const now = self.told(allocator, &.{"devices"}) catch return;
		defer allocator.free(now);
		self.lock();
		self.set(&self.devices, now);
		self.unlock();
		self.hub.publishOne("remote");
	}

	fn told(self: *Remote, allocator: Allocator, words: []const []const u8) ![]u8 {
		const said = try self.ask(self.io, allocator, words);
		defer allocator.free(said);
		return allocator.dupe(u8, std.mem.trimEnd(u8, said, "\n"));
	}

	fn callStatus(self: *Remote, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		try self.render(&out.writer);
		return out.toOwnedSlice();
	}

	fn set(self: *Remote, slot: *[]u8, text: []const u8) void {
		str.setStr(self.allocator, slot, text) catch {};
	}

	fn lock(self: *Remote) void {
		self.mutex.lockUncancelable(self.io);
	}

	fn unlock(self: *Remote) void {
		self.mutex.unlock(self.io);
	}
};

const Guest = struct {
	remote: *Remote,
	id: []u8,

	fn remove(ctx: *anyopaque) void {
		const self: *Guest = @ptrCast(@alignCast(ctx));
		const said = self.remote.remove(self.remote.allocator, self.id) catch return;
		self.remote.allocator.free(said);
	}
};

fn plainId(id: []const u8) bool {
	if (id.len == 0 or id.len > 32) return false;
	for (id) |byte| if (!std.ascii.isHex(byte)) return false;
	return true;
}

fn helper(io: Io, a: Allocator, relay: []const u8) !std.process.Child {
	return exec.spawn(io, .{ .argv = &.{ try proc.beside(io, a, "dome-remote"), "run", relay }, .stdin = .pipe, .stdout = .pipe, .stderr = .inherit });
}

fn once(io: Io, a: Allocator, words: []const []const u8) ![]u8 {
	var argv: std.ArrayList([]const u8) = .empty;
	defer argv.deinit(a);
	const program = try proc.beside(io, a, "dome-remote");
	defer a.free(program);
	try argv.append(a, program);
	try argv.appendSlice(a, words);
	const done = try exec.run(io, a, argv.items);
	defer a.free(done.err);
	if (done.code == 0) return done.out;
	defer a.free(done.out);
	std.debug.print("dome-remote: {s}", .{done.err});
	return error.RemoteRefused;
}

const configmod = @import("../../lib/config/config.zig");

var test_on: bool = false;
var test_spawns: std.atomic.Value(u32) = .init(0);

fn testConfig(_: Io, a: Allocator) anyerror!configmod.Config {
	return configmod.Config.parse(a, if (test_on) "remoteOn = true\nremoteRelay = \"\"\n" else "remoteOn = false\nremoteRelay = \"\"\n");
}

fn testHelper(io: Io, _: Allocator, _: []const u8) !std.process.Child {
	const n = test_spawns.fetchAdd(1, .monotonic);
	const script = if (n == 0)
		"echo '{\"online\":false,\"sessions\":[]}'; exit 1"
	else
		"echo '{\"online\":true}'; echo '{\"devices\":[]}'; echo '{\"devices\":[{\"id\":\"ab\",\"name\":\"laptop\",\"added\":5}]}'; echo '{\"sessions\":[{\"id\":\"ab\"}]}'; cat >/dev/null";
	return exec.spawn(io, .{ .argv = &.{ "sh", "-c", script }, .stdin = .pipe, .stdout = .pipe, .stderr = .ignore });
}

fn testAsk(_: Io, a: Allocator, words: []const []const u8) ![]u8 {
	if (std.mem.eql(u8, words[0], "devices")) return a.dupe(u8, "[]\n");
	if (std.mem.eql(u8, words[0], "link")) return a.dupe(u8, "{\"link\":\"dome://x/y\",\"seconds\":300}\n");
	return a.dupe(u8, "{\"name\":\"laptop\"}\n");
}

const Seen = struct {
	count: u32 = 0,
	action: ?hook.Hook = null,

	fn show(ctx: *anyopaque, _: []const u8, body: []const u8, label: []const u8, action: hook.Hook) void {
		const self: *Seen = @ptrCast(@alignCast(ctx));
		if (std.mem.eql(u8, body, "laptop can see this PC now.") and std.mem.eql(u8, label, "Remove")) self.count += 1;
		self.action = action;
	}
};

fn waitFor(self: *Remote, text: []const u8) !void {
	for (0..500) |_| {
		const now = try self.callStatus(.null, std.testing.allocator);
		defer std.testing.allocator.free(now);
		if (std.mem.find(u8, now, text) != null) return;
		try std.testing.io.sleep(.fromMilliseconds(10), .awake);
	}
	const now = try self.callStatus(.null, std.testing.allocator);
	defer std.testing.allocator.free(now);
	std.debug.print("waited for {s}, have {s}\n", .{ text, now });
	return error.Timeout;
}

test "the switch starts the helper, a dead one comes back, and off ends it at once" {
	const a = std.heap.smp_allocator;
	settings_service.use(testConfig);
	defer settings_service.use(configmod.Config.load);
	test_on = false;
	var hub: hubmod.Hub = .{ .allocator = a, .io = std.testing.io };
	var seen: Seen = .{};
	const self = try Remote.create(a, std.testing.io, &hub);
	self.spawn = testHelper;
	self.ask = testAsk;
	self.notes = .{ .ctx = &seen, .show = Seen.show };
	self.loop.interval_ms = 50;
	try self.start();
	try waitFor(self, "\"on\":false,\"state\":\"off\"");
	try std.testing.expectEqual(@as(u32, 0), test_spawns.load(.monotonic));
	try std.testing.expectError(error.RemoteIsOff, self.callLink(.null, a));

	test_on = true;
	Remote.changed(self);
	try waitFor(self, "\"state\":\"on\"");
	try waitFor(self, "\"sessions\":[{\"id\":\"ab\"}]");
	try std.testing.expectEqual(@as(u32, 2), test_spawns.load(.monotonic));
	try std.testing.expectEqual(@as(u32, 1), seen.count);

	for ([_][]u8{ try self.callLink(.null, a), try self.callDevices(.null, a) }) |answer| {
		try std.testing.expect(std.mem.findScalar(u8, answer, '\n') == null);
		a.free(answer);
	}
	try waitFor(self, "\"link\":{\"link\":\"dome://x/y\"");
	self.lock();
	self.link_until = 0;
	self.unlock();
	try waitFor(self, "\"link\":null");

	const press = seen.action.?;
	press.run(press.ctx);
	try waitFor(self, "\"devices\":[]");

	test_on = false;
	Remote.changed(self);
	try waitFor(self, "\"on\":false,\"state\":\"off\",\"trouble\":\"\",\"relay\":\"\",\"devices\":[],\"sessions\":[],\"sign\":\"\"");
	try std.testing.io.sleep(.fromMilliseconds(200), .awake);
	try std.testing.expectEqual(@as(u32, 2), test_spawns.load(.monotonic));
	self.loop.stop();
	try std.testing.io.sleep(.fromMilliseconds(100), .awake);
}

const Guarded = struct {
	locks: u32 = 0,

	fn lock(ctx: *anyopaque) void {
		const self: *Guarded = @ptrCast(@alignCast(ctx));
		self.locks += 1;
	}

	fn brace(_: *anyopaque, _: bool) void {}
	fn leave(_: *anyopaque) void {}
};

test "an unlock from afar locks again when that session ends, one in person does not" {
	const a = std.heap.smp_allocator;
	var hub: hubmod.Hub = .{ .allocator = a, .io = std.testing.io };
	var guarded: Guarded = .{};
	const self = try Remote.create(a, std.testing.io, &hub);
	self.ask = testAsk;
	self.guard = .{ .ctx = &guarded, .lock = Guarded.lock, .brace = Guarded.brace, .leave = Guarded.leave };

	self.apply("{\"sessions\":[{\"name\":\"laptop\",\"hands\":false}]}");
	Remote.unlocked(self);
	self.apply("{\"sessions\":[]}");
	try std.testing.expectEqual(@as(u32, 0), guarded.locks);

	self.apply("{\"sessions\":[{\"name\":\"laptop\",\"hands\":true},{\"name\":\"desk\",\"hands\":false}]}");
	Remote.unlocked(self);
	self.apply("{\"sessions\":[{\"name\":\"desk\",\"hands\":false}]}");
	try std.testing.expectEqual(@as(u32, 1), guarded.locks);
	self.apply("{\"sessions\":[]}");
	try std.testing.expectEqual(@as(u32, 1), guarded.locks);
	Remote.unlocked(self);
	try std.testing.expectEqual(@as(u32, 2), guarded.locks);
	self.hands_left -= unlock_ms;
	Remote.unlocked(self);
	try std.testing.expectEqual(@as(u32, 2), guarded.locks);
}

test "the sign names every computer once" {
	const a = std.heap.smp_allocator;
	var hub: hubmod.Hub = .{ .allocator = a, .io = std.testing.io };
	const self = try Remote.create(a, std.testing.io, &hub);
	const cases = [_][2][]const u8{
		.{ "{\"sessions\":[]}", "\"\"" },
		.{ "{\"sessions\":[{\"name\":\"laptop\"},{\"name\":\"laptop\"}]}", "\"\\\"laptop\\\" is connected to this PC remotely\"" },
		.{ "{\"sessions\":[{\"name\":\"laptop\"},{\"name\":\"desk\"}]}", "\"\\\"laptop\\\" and \\\"desk\\\" are connected to this PC remotely\"" },
	};
	for (cases) |case| {
		self.apply(case[0]);
		var out: Io.Writer.Allocating = .init(a);
		defer out.deinit();
		try self.writeSign(&out.writer);
		try std.testing.expectEqualStrings(case[1], out.written());
	}
}

test "only an id reaches the helper" {
	try std.testing.expect(plainId("470e9e46"));
	for ([_][]const u8{ "", "--help", "../x", "a b", "0123456789abcdef0123456789abcdef0" }) |bad| try std.testing.expect(!plainId(bad));
}

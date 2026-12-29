const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const http = @import("../../lib/net/http.zig");
const fetch = @import("../../services/fetch.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const watch = @import("../../lib/sys/watch.zig");
const limitmod = @import("../../lib/sys/limits.zig");
const fmt = @import("../../lib/text/fmt.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const looper = @import("../../services/loop.zig");
const exec = @import("../../lib/sys/exec.zig");
const Settings = @import("../../services/settings.zig").Settings;
const setStr = @import("../../lib/text/str.zig").setStr;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const Session = struct {
	id: []u8,
	title: []u8 = &.{},
	provider: []u8 = &.{},
	source: []u8 = &.{},
	parent: []u8 = &.{},
	directory: []u8 = &.{},
	status: []u8 = &.{},
	blocked: []u8 = &.{},
	failure: []u8 = &.{},
	updated: i64 = 0,
	local: bool = false,
};

const Done = struct {
	id: []u8,
	title: []u8,
	source: []u8,
	at: i64,
};

const SessionOut = struct {
	id: []const u8,
	title: []const u8,
	provider: []const u8,
	source: []const u8,
	parent: []const u8,
	directory: []const u8,
	status: []const u8,
	blocked: []const u8,
	failure: []const u8,
	updated: i64,
};

const DoneOut = struct {
	id: []const u8,
	title: []const u8,
	source: []const u8,
	icon: []const u8,
	at: i64,
};

const WorkOut = struct {
	id: []const u8,
	title: []const u8,
	icon: []const u8,
	working: bool,
	question: bool,
	failed: bool,
	detail: []const u8,
	updated: i64,
};

const PlanOut = struct {
	title: []const u8,
	limits: []const limitmod.Limit,
};

const Out = struct {
	connected: bool,
	state: []const u8,
	detail: []const u8,
	failure: []const u8,
	usageError: []const u8,
	sessions: []SessionOut,
	running: [][]const u8,
	asking: [][]const u8,
	done: []DoneOut,
	working: []WorkOut,
	plan: ?PlanOut,
};

pub const Opencode = struct {
	ticks: usize = 0,
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	http: *http.Client,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	notifications: ?hubmod.Notify = null,
	finished_toast: ?bool = null,
	sessions: std.StringHashMapUnmanaged(*Session) = .empty,
	running: std.ArrayListUnmanaged([]u8) = .empty,
	asking: std.ArrayListUnmanaged([]u8) = .empty,
	asked: std.StringHashMapUnmanaged(void) = .empty,
	done: std.ArrayListUnmanaged(Done) = .empty,
	limits: std.ArrayListUnmanaged(limitmod.Limit) = .empty,
	url: []u8 = &.{},
	password: []u8 = &.{},
	access_token: []u8 = &.{},
	connect_error: []u8 = &.{},
	usage_error: []u8 = &.{},
	plan_title: []u8 = &.{},
	resync: std.atomic.Value(bool) = .init(false),

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, client: *http.Client) !*Opencode {
		const self = try allocator.create(Opencode);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.http = client,
			.scratch = std.heap.ArenaAllocator.init(allocator),
			.plan_title = try allocator.dupe(u8, "OpenCode"),
		};

		return self;
	}

	pub fn provider(self: *Opencode) hubmod.Provider {
		return hubmod.Provider.of(Opencode, "opencode", self);
	}

	pub fn attach(self: *Opencode, notifications: hubmod.Notify) void {
		self.notifications = notifications;
	}


	pub fn start(self: *Opencode) !void {
		if (storedCredential(self.io, self.allocator)) |token| {
			defer self.allocator.free(token);
			self.mutex.lockUncancelable(self.io);
			setStr(self.allocator, &self.access_token, token) catch {};
			self.mutex.unlock(self.io);
		}

		const watcher = try std.Thread.spawn(.{}, watchLoop, .{self});
		watcher.detach();

		const stream = try std.Thread.spawn(.{}, streamLoop, .{self});
		stream.detach();
	}

	pub fn refreshAll(self: *Opencode) void {
		self.refreshSessions();
		self.refreshRunning();
		self.refreshQuestions();
		self.refreshUsage();
	}

	pub fn dismiss(self: *Opencode, id: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		self.dropDoneLocked(id);

		if (self.sessions.get(id)) |session|
			setStr(self.allocator, &session.failure, "") catch {};

		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	pub const commands = [_]catalog.Command(Opencode){
		.{ .spec = .{ .name = "dismissFailure", .summary = "Clear a service failure from matching sessions", .args = &.{catalog.s("dismissFailure")}, .safety = .safe }, .run = cmdDismissFailure },
	};

	fn cmdDismissFailure(self: *Opencode, value: json.Value) void {
		const text = json.textAt(value, "dismissFailure");
		if (text.len == 0) return;

		self.mutex.lockUncancelable(self.io);
		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;
			if (!std.mem.eql(u8, session.failure, text)) continue;
			self.dropDoneLocked(session.id);
			setStr(self.allocator, &session.failure, "") catch {};
		}
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn watchService(self: *Opencode) ?watch.Watcher {
		const path = self.servicePath();
		defer self.allocator.free(path);
		const dir_path = std.fs.path.dirname(path) orelse return null;
		var z_buf: [std.fs.max_path_bytes + 1]u8 = undefined;
		const z = std.fmt.bufPrintSentinel(&z_buf, "{s}", .{dir_path}, 0) catch return null;
		var watcher = watch.Watcher.init() catch return null;
		watcher.add(z) catch {
			watcher.close();
			return null;
		};
		return watcher;
	}

	fn watchLoop(self: *Opencode) void {
		self.reloadService();
		var watcher = self.watchService();
		defer if (watcher) |*w| w.close();
		var next_poll = fmt.nowMs(self.io) + 1000;
		while (true) {
			const timeout = @max(0, next_poll - fmt.nowMs(self.io));
			var fired = false;
			if (watcher) |*w| {
				if (w.wait(@intCast(@min(timeout, std.math.maxInt(i32))))) {
					while (w.pending()) {
						const name = w.next() catch break;
						if (name.len == 0 or std.mem.eql(u8, name, "service.json")) fired = true;
					}
				}
			} else sleep.ms(@intCast(@min(timeout, 60_000)));
			if (fired) {
				sleep.ms(120);
				self.reloadService();
			}
			if (fmt.nowMs(self.io) >= next_poll) {
				self.poll();
				next_poll = fmt.nowMs(self.io) + 1000;
			}
		}
	}

	fn servicePath(self: *Opencode) []const u8 {
		return std.fmt.allocPrint(self.allocator, "{s}/opencode/service.json", .{proc.stateHome(self.io, self.allocator)}) catch "/nonexistent";
	}

	fn reloadService(self: *Opencode) void {
		const path = self.servicePath();
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch "";
		defer if (body.len > 0) self.allocator.free(body);

		if (body.len == 0) return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), body) catch return;
		const url = json.textAt(parsed.value, "url");
		const password = json.textAt(parsed.value, "password");

		if (url.len == 0 or password.len == 0) return;

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.url, url) catch {};
		setStr(self.allocator, &self.password, password) catch {};
		self.mutex.unlock(self.io);

		self.refreshSessions();
		self.hub.publish();
	}

	fn authHeader(self: *Opencode) ?[]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.url.len == 0 or self.password.len == 0) return null;

		const user = "opencode";
		const pair = std.fmt.allocPrint(self.allocator, "{s}:{s}", .{ user, self.password }) catch return null;
		defer self.allocator.free(pair);

		const encoder = std.base64.standard.Encoder;
		const out = self.allocator.alloc(u8, 6 + encoder.calcSize(pair.len)) catch return null;
		@memcpy(out[0..6], "Basic ");
		_ = encoder.encode(out[6..], pair);

		return out;
	}

	fn baseUrl(self: *Opencode, allocator: Allocator) ?[]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		if (self.url.len == 0) return null;
		return allocator.dupe(u8, self.url) catch null;
	}

	fn streamLoop(self: *Opencode) void {
		var runner = looper.Loop{ .interval_ms = 500 };
		runner.run(Opencode, self, streamStep);
	}

	fn streamStep(self: *Opencode) looper.Next {
		const url = self.baseUrl(self.allocator) orelse return .{ .after = 1000 };
		defer self.allocator.free(url);

		const auth = self.authHeader() orelse return .{ .after = 1000 };
		defer self.allocator.free(auth);

		const target = std.fmt.allocPrint(self.allocator, "{s}/api/event", .{url}) catch return .{ .after = 0 };
		defer self.allocator.free(target);

		self.http.stream(target, auth, self, eventThunk) catch return .{ .after = 2000 };

		return .ok;
	}

	fn eventThunk(ctx: *anyopaque, line: []const u8) void {
		const self: *Opencode = @ptrCast(@alignCast(ctx));

		const trimmed = std.mem.trim(u8, line, " \r");
		if (!std.mem.startsWith(u8, trimmed, "data: ")) return;

		self.handleEvent(trimmed[6..]);
	}

	pub fn handleEvent(self: *Opencode, body: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), body) catch return;
		const root = parsed.value;
		const kind = json.textAt(root, "type");

		if (std.mem.eql(u8, kind, "server.connected")) {
			self.resync.store(true, .release);
			return;
		}

		const data = json.field(root, "data") orelse json.field(root, "properties") orelse return;

		var id = json.textAt(data, "sessionID");
		if (id.len == 0) id = json.textAt(data, "sessionId");

		if (std.mem.eql(u8, kind, "session.created") or std.mem.eql(u8, kind, "session.renamed")) {
			if (id.len == 0) return;

			self.mutex.lockUncancelable(self.io);
			const session = self.sessionFor(id) catch {
				self.mutex.unlock(self.io);
				return;
			};
			const title = json.textAt(data, "title");
			if (title.len > 0) setStr(self.allocator, &session.title, title) catch {};
			const provider_id = json.textDeep(data, &.{ "model", "providerID" });
			if (provider_id.len > 0) setStr(self.allocator, &session.provider, provider_id) catch {};
			const parent = json.textAt(data, "parentID");
			if (parent.len > 0) setStr(self.allocator, &session.parent, parent) catch {};
			const directory = json.textAt(data, "directory");
			if (directory.len == 0) {
				const nested = json.textDeep(data, &.{ "location", "directory" });
				if (nested.len > 0) setStr(self.allocator, &session.directory, nested) catch {};
			} else {
				setStr(self.allocator, &session.directory, directory) catch {};
			}
			session.updated = fmt.nowMs(self.io);
			self.mutex.unlock(self.io);

			self.hub.publish();
			return;
		}

		if (id.len == 0) return;

		if (std.mem.eql(u8, kind, "permission.asked")) {
			self.patch(id, .{ .blocked = permissionText(data) });
			return;
		}

		if (std.mem.eql(u8, kind, "form.created")) {
			var title = json.textAt(data, "title");
			if (title.len == 0) title = "question";
			self.patch(id, .{ .blocked = title });
			return;
		}

		if (std.mem.eql(u8, kind, "permission.replied") or std.mem.eql(u8, kind, "form.replied") or std.mem.eql(u8, kind, "form.cancelled")) {
			self.patch(id, .{ .blocked = "" });
			return;
		}

		if (std.mem.eql(u8, kind, "session.status")) {
			const status = json.textDeep(data, &.{ "status", "type" });
			self.patch(id, .{ .status = if (status.len == 0) "idle" else status });
			return;
		}

		if (std.mem.eql(u8, kind, "session.execution.started")) {
			self.patch(id, .{ .status = "busy", .failure = "" });
			return;
		}

		if (std.mem.eql(u8, kind, "session.execution.failed")) {
			var message = json.textDeep(data, &.{ "error", "message" });
			if (message.len == 0) message = "failed";
			self.patch(id, .{ .status = "idle", .failure = message });
			return;
		}

		if (std.mem.eql(u8, kind, "session.execution.succeeded")) {
			self.patch(id, .{ .status = "idle" });
			self.finish(id);
			return;
		}

		if (std.mem.eql(u8, kind, "session.execution.interrupted") or std.mem.eql(u8, kind, "session.idle")) {
			self.patch(id, .{ .status = "idle" });
			return;
		}
	}

	fn finish(self: *Opencode, id: []const u8) void {
		self.mutex.lockUncancelable(self.io);

		const title = self.titleLocked(id);
		const source = if (self.sessions.get(id)) |session| session.source else "";
		const app = appName(source);
		const copy_id = self.allocator.dupe(u8, id) catch {
			self.mutex.unlock(self.io);
			return;
		};
		const copy_title = self.allocator.dupe(u8, if (title.len == 0) "agent" else title) catch {
			self.allocator.free(copy_id);
			self.mutex.unlock(self.io);
			return;
		};
		const copy_source = self.allocator.dupe(u8, source) catch {
			self.allocator.free(copy_id);
			self.allocator.free(copy_title);
			self.mutex.unlock(self.io);
			return;
		};
		const note_title = self.allocator.dupe(u8, copy_title) catch null;

		self.dropDoneLocked(id);

		self.done.insert(self.allocator, 0, .{ .id = copy_id, .title = copy_title, .source = copy_source, .at = fmt.nowMs(self.io) }) catch {
			self.allocator.free(copy_id);
			self.allocator.free(copy_title);
			self.allocator.free(copy_source);
			if (note_title) |text| self.allocator.free(text);
			self.mutex.unlock(self.io);
			return;
		};

		while (self.done.items.len > 20) {
			const entry = self.done.pop().?;
			self.allocator.free(entry.id);
			self.allocator.free(entry.title);
			self.allocator.free(entry.source);
		}

		self.mutex.unlock(self.io);

		if (self.notifications) |notifications| {
			if (note_title) |text| {
				if (self.finished_toast orelse finishedToastWanted(self.io, self.allocator)) notifications.run(notifications.ctx, app, text, "Task finished", 5000);
				self.allocator.free(text);
			}
		}

		self.hub.publish();
	}

	fn finishedToastWanted(io: Io, allocator: Allocator) bool {
		const cfg = Settings.load(io, allocator) orelse return true;
		defer cfg.deinit();

		return cfg.flag("agentFinishedToast", true);
	}

	fn dropDoneLocked(self: *Opencode, id: []const u8) void {
		var index: usize = 0;
		while (index < self.done.items.len) {
			if (std.mem.eql(u8, self.done.items[index].id, id)) {
				const entry = self.done.orderedRemove(index);
				self.allocator.free(entry.id);
				self.allocator.free(entry.title);
				self.allocator.free(entry.source);
				continue;
			}

			index += 1;
		}
	}

	fn appName(source: []const u8) []const u8 {
		if (std.mem.eql(u8, source, "claude")) return "Claude";
		if (std.mem.eql(u8, source, "codex")) return "Codex";
		return "OpenCode";
	}

	const Patch = struct {
		status: ?[]const u8 = null,
		blocked: ?[]const u8 = null,
		failure: ?[]const u8 = null,
	};

	fn patch(self: *Opencode, id: []const u8, changes: Patch) void {
		self.mutex.lockUncancelable(self.io);
		const session = self.sessionFor(id) catch {
			self.mutex.unlock(self.io);
			return;
		};

		if (changes.status) |status| setStr(self.allocator, &session.status, status) catch {};
		if (changes.blocked) |blocked| setStr(self.allocator, &session.blocked, blocked) catch {};
		if (changes.failure) |err| setStr(self.allocator, &session.failure, err) catch {};
		session.updated = fmt.nowMs(self.io);
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn sessionFor(self: *Opencode, id: []const u8) !*Session {
		if (self.sessions.get(id)) |session| return session;

		const session = try self.allocator.create(Session);
		session.* = .{ .id = try self.allocator.dupe(u8, id) };
		try self.sessions.put(self.allocator, session.id, session);

		return session;
	}

	pub fn sessionTitle(self: *Opencode, allocator: Allocator, id: []const u8) ![]u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return allocator.dupe(u8, self.titleLocked(id));
	}

	fn titleLocked(self: *Opencode, id: []const u8) []const u8 {
		if (self.sessions.get(id)) |session| {
			if (session.title.len > 0) return session.title;
		}

		return "";
	}

	fn poll(self: *Opencode) void {
		self.ticks += 1;
		const tick = self.ticks;

		if (self.resync.swap(false, .acquire)) {
			self.refreshSessions();
			self.refreshRunning();
			self.refreshQuestions();
		} else if (tick % 10 == 0) {
			self.refreshRunning();
			self.refreshQuestions();
		}

		if (tick % 30 == 0) self.refreshSessions();
		if (tick % 300 == 0) self.refreshUsage();
	}

	fn refreshSessions(self: *Opencode) void {
		const url = self.baseUrl(self.allocator) orelse return;
		defer self.allocator.free(url);

		const auth = self.authHeader() orelse return;
		defer self.allocator.free(auth);

		const target = std.fmt.allocPrint(self.allocator, "{s}/api/session?order=desc&limit=50", .{url}) catch return;
		defer self.allocator.free(target);

		const parsed = self.http.getJson(self.allocator, target, auth, &.{}) catch return;
		defer parsed.deinit();

		self.mutex.lockUncancelable(self.io);
		for (json.listAt(parsed.value, "data")) |entry| {
			const id = json.textAt(entry, "id");
			if (id.len == 0) continue;

			const session = self.sessionFor(id) catch continue;
			const title = json.textAt(entry, "title");
			if (title.len > 0) setStr(self.allocator, &session.title, title) catch {};
			const provider_id = json.textDeep(entry, &.{ "model", "providerID" });
			if (provider_id.len > 0) setStr(self.allocator, &session.provider, provider_id) catch {};
			const parent = json.textAt(entry, "parentID");
			if (parent.len > 0) setStr(self.allocator, &session.parent, parent) catch {};
			const directory = json.textDeep(entry, &.{ "location", "directory" });
			if (directory.len > 0) setStr(self.allocator, &session.directory, directory) catch {};
		}
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn refreshRunning(self: *Opencode) void {
		const url = self.baseUrl(self.allocator) orelse return;
		defer self.allocator.free(url);

		const auth = self.authHeader() orelse return;
		defer self.allocator.free(auth);

		const target = std.fmt.allocPrint(self.allocator, "{s}/api/session/active", .{url}) catch return;
		defer self.allocator.free(target);

		const parsed = self.http.getJson(self.allocator, target, auth, &.{}) catch return;
		defer parsed.deinit();

		const data = json.field(parsed.value, "data") orelse return;
		const entries = switch (data) {
			.object => |map| map,
			else => return,
		};

		var next: std.ArrayListUnmanaged([]u8) = .empty;

		self.mutex.lockUncancelable(self.io);

		var it = entries.iterator();
		while (it.next()) |entry| {
			const id = entry.key_ptr.*;

			const copy = self.allocator.dupe(u8, id) catch continue;
			next.append(self.allocator, copy) catch {
				self.allocator.free(copy);
				continue;
			};
		}

		var changed = self.running.items.len != next.items.len;

		if (!changed) {
			for (next.items) |id| {
				if (inList(self.running.items, id)) continue;
				changed = true;
				break;
			}
		}

		if (self.clearStaleBusyLocked(next.items)) changed = true;

		for (self.running.items) |old| self.allocator.free(old);
		self.running.deinit(self.allocator);
		self.running = next;
		self.mutex.unlock(self.io);

		if (changed) {
			self.refreshSessions();
			self.hub.publish();
		}
	}

	fn clearStaleBusyLocked(self: *Opencode, running: []const []u8) bool {
		var changed = false;

		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;
			if (session.local or !isBusy(session.status)) continue;
			if (inList(running, session.id)) continue;

			setStr(self.allocator, &session.status, "idle") catch {};
			changed = true;
		}

		return changed;
	}

	fn refreshQuestions(self: *Opencode) void {
		const url = self.baseUrl(self.allocator) orelse return;
		defer self.allocator.free(url);

		const auth = self.authHeader() orelse return;
		defer self.allocator.free(auth);

		const dirs = self.questionDirs();
		defer {
			for (dirs) |dir| self.allocator.free(dir);
			self.allocator.free(dirs);
		}

		if (dirs.len == 0) return;

		var next: std.ArrayListUnmanaged([]u8) = .empty;
		var seen: std.StringHashMapUnmanaged(void) = .empty;
		defer seen.deinit(self.allocator);

		for (dirs) |dir| {
			const encoded = http.encodeQuery(self.allocator, dir) catch continue;
			defer self.allocator.free(encoded);

			const endpoints = [_][]const u8{ "form", "permission/request" };
			for (endpoints) |endpoint| {
				const target = std.fmt.allocPrint(self.allocator, "{s}/api/{s}?location[directory]={s}", .{ url, endpoint, encoded }) catch continue;
				defer self.allocator.free(target);

				const parsed = self.http.getJson(self.allocator, target, auth, &.{}) catch continue;
				defer parsed.deinit();

				for (json.listAt(parsed.value, "data")) |entry| {
					const id = json.textAt(entry, "sessionID");
					if (id.len == 0) continue;
					if (seen.contains(id)) continue;

					seen.put(self.allocator, id, {}) catch continue;
					const copy = self.allocator.dupe(u8, id) catch continue;
					next.append(self.allocator, copy) catch continue;
				}
			}
		}

		self.mutex.lockUncancelable(self.io);
		for (self.asking.items) |old| self.allocator.free(old);
		self.asking.deinit(self.allocator);
		self.asking = next;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn questionDirs(self: *Opencode) [][]u8 {
		var out: std.ArrayListUnmanaged([]u8) = .empty;
		errdefer out.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;
			if (session.directory.len == 0) continue;

			var present = false;
			for (out.items) |dir| {
				if (std.mem.eql(u8, dir, session.directory)) {
					present = true;
					break;
				}
			}

			if (present) continue;

			out.append(self.allocator, self.allocator.dupe(u8, session.directory) catch continue) catch continue;
		}

		return out.toOwnedSlice(self.allocator) catch &.{};
	}

	pub fn refreshPlan(self: *Opencode) void {
		self.refreshUsage();
	}

	pub fn planOut(self: *Opencode, arena: Allocator) limitmod.Plan {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return limitmod.copy(arena, self.plan_title, self.usage_error, self.limits.items) catch .{};
	}

	fn refreshUsage(self: *Opencode) void {
		const token = self.serverCredential() orelse self.cachedCredential();
		if (token.len == 0) {
			self.allocator.free(token);
			self.setUsageError("not signed in");
			return;
		}
		defer self.allocator.free(token);

		const reply = fetch.getBearer(self.http, self.allocator, "https://opencode.ai/zen/go/v1/usage", token, &.{}) catch {
			self.setUsageError("plan unreachable");
			return;
		};
		defer reply.deinit(self.allocator);

		if (reply.status == .unauthorized or reply.status == .forbidden) {
			self.setUsageError("expired");
			return;
		}

		const parsed_usage = json.parse(self.allocator, reply.body) catch {
			self.setUsageError("plan unavailable");
			return;
		};
		defer parsed_usage.deinit();

		const windows = [_]struct { key: []const u8, title: []const u8 }{
			.{ .key = "rolling", .title = "Rolling" },
			.{ .key = "weekly", .title = "Weekly" },
			.{ .key = "monthly", .title = "Monthly" },
		};

		var next: std.ArrayListUnmanaged(limitmod.Limit) = .empty;
		const usage = json.field(parsed_usage.value, "usage") orelse json.Value{ .null = {} };

		for (windows) |window| {
			const entry = json.field(usage, window.key) orelse continue;

			next.append(self.allocator, .{
				.title = self.allocator.dupe(u8, window.title) catch continue,
				.percent = json.numberAt(entry, "percent"),
				.resetsAt = self.allocator.dupe(u8, json.textAt(entry, "resetsAt")) catch continue,
			}) catch continue;
		}

		self.mutex.lockUncancelable(self.io);
		for (self.limits.items) |old| {
			self.allocator.free(old.title);
			self.allocator.free(old.resetsAt);
		}
		self.limits.deinit(self.allocator);
		self.limits = next;
		setStr(self.allocator, &self.usage_error, if (next.items.len == 0) "no plan" else "") catch {};
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn serverCredential(self: *Opencode) ?[]u8 {
		const url = self.baseUrl(self.allocator) orelse return null;
		defer self.allocator.free(url);
		const auth = self.authHeader() orelse return null;
		defer self.allocator.free(auth);
		const target = std.fmt.allocPrint(self.allocator, "{s}/api/credential", .{url}) catch return null;
		defer self.allocator.free(target);
		const parsed = self.http.getJson(self.allocator, target, auth, &.{}) catch return null;
		defer parsed.deinit();

		var token: []const u8 = "";
		for (json.listAt(parsed.value, "data")) |entry| {
			if (!json.flag(entry, "active")) continue;
			const value = json.deep(entry, &.{ "value", "access" }) orelse continue;
			token = json.text(value);
		}
		if (token.len == 0) return null;

		const copy = self.allocator.dupe(u8, token) catch return null;
		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.access_token, token) catch {};
		self.mutex.unlock(self.io);
		return copy;
	}

	fn cachedCredential(self: *Opencode) []u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return self.allocator.dupe(u8, self.access_token) catch &.{};
	}

	fn setUsageError(self: *Opencode, message: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.usage_error, message) catch {};
		self.mutex.unlock(self.io);
	}

	fn aggregateLocked(self: *Opencode) []const u8 {
		if (self.asking.items.len > 0) return "blocked";

		var working = false;
		var failure = false;

		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;

			if (session.blocked.len > 0) return "blocked";
			if (session.failure.len > 0) failure = true;
			if (isBusy(session.status)) working = true;
		}

		if (failure) return "error";

		if (self.running.items.len > 0) working = true;

		return if (working) "working" else "idle";
	}

	fn detailLocked(self: *Opencode) []const u8 {
		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;
			if (session.blocked.len > 0) return session.blocked;
			if (session.failure.len > 0) return session.failure;
		}

		return "";
	}

	pub fn track(self: *Opencode, id: []const u8, title: []const u8, provider_name: []const u8, source: []const u8, working: bool, blocked: bool, at: i64) void {
		self.mutex.lockUncancelable(self.io);
		const session = self.sessionFor(id) catch {
			self.mutex.unlock(self.io);
			return;
		};

		const was = isBusy(session.status);
		setStr(self.allocator, &session.title, title) catch {};
		setStr(self.allocator, &session.provider, provider_name) catch {};
		setStr(self.allocator, &session.source, source) catch {};
		setStr(self.allocator, &session.status, if (working) "busy" else "idle") catch {};
		session.updated = at;
		session.local = true;
		setStr(self.allocator, &session.blocked, if (blocked) "permission" else "") catch {};
		self.mutex.unlock(self.io);

		if (was and !working) self.finish(id);
		self.hub.publish();
	}

	pub fn faceState(self: *Opencode) []const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return self.aggregateLocked();
	}

	pub fn detail(self: *Opencode) []const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return self.detailLocked();
	}

	pub fn render(self: *Opencode, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		var sessions: std.ArrayListUnmanaged(SessionOut) = .empty;
		var it = self.sessions.iterator();
		while (it.next()) |entry| {
			const session = entry.value_ptr.*;
			try sessions.append(arena, .{
				.id = session.id,
				.title = session.title,
				.provider = session.provider,
				.source = if (session.source.len == 0) "opencode" else session.source,
				.parent = session.parent,
				.directory = session.directory,
				.status = session.status,
				.blocked = session.blocked,
				.failure = session.failure,
				.updated = session.updated,
			});
		}

		var done: std.ArrayListUnmanaged(DoneOut) = .empty;
		for (self.done.items) |entry| {
			try done.append(arena, .{ .id = entry.id, .title = entry.title, .source = if (entry.source.len == 0) "opencode" else entry.source, .icon = iconOf(entry.source), .at = entry.at });
		}

		const out = Out{
			.connected = self.url.len > 0,
			.state = self.aggregateLocked(),
			.detail = self.detailLocked(),
			.failure = "",
			.usageError = self.usage_error,
			.sessions = sessions.items,
			.running = @ptrCast(self.running.items),
			.asking = @ptrCast(self.asking.items),
			.done = done.items,
			.working = try workingRows(arena, sessions.items, @ptrCast(self.running.items), @ptrCast(self.asking.items)),
			.plan = if (self.limits.items.len == 0) null else PlanOut{ .title = self.plan_title, .limits = self.limits.items },
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

fn iconOf(source: []const u8) []const u8 {
	if (std.mem.eql(u8, source, "claude")) return "claude";
	if (std.mem.eql(u8, source, "codex")) return "openai";
	return "opencode";
}

fn workRank(row: WorkOut) u8 {
	return if (row.working) 0 else if (row.question) 1 else 2;
}

fn workFirst(_: void, a: WorkOut, b: WorkOut) bool {
	if (workRank(a) != workRank(b)) return workRank(a) < workRank(b);
	return a.updated > b.updated;
}

/// One row per top-level session with work in it (working, asking or failed), at most three failed.
fn workingRows(arena: Allocator, sessions: []const SessionOut, running: []const []const u8, asking: []const []const u8) ![]WorkOut {
	var rows: std.ArrayListUnmanaged(WorkOut) = .empty;
	const Push = struct {
		fn add(list: *std.ArrayListUnmanaged(WorkOut), a: Allocator, all: []const SessionOut, ask: []const []const u8, id: []const u8, busy: bool, question: bool, failed: bool) !void {
			for (list.items) |row| if (std.mem.eql(u8, row.id, id)) return;
			const session: ?SessionOut = for (all) |entry| {
				if (std.mem.eql(u8, entry.id, id)) break entry;
			} else null;
			var asked = question;
			for (ask) |item| asked = asked or std.mem.eql(u8, item, id);
			try list.append(a, .{
				.id = id,
				.title = if (session) |value| (if (value.title.len > 0) value.title else "session") else "session",
				.icon = iconOf(if (session) |value| value.source else ""),
				.working = busy,
				.question = asked,
				.failed = failed,
				.detail = if (session) |value| (if (value.blocked.len > 0) value.blocked else value.failure) else "",
				.updated = if (session) |value| value.updated else 0,
			});
		}
	};

	for (sessions) |session| {
		if (session.parent.len > 0) continue;
		const busy = isBusy(session.status);
		if (!busy and session.blocked.len == 0 and session.failure.len == 0) continue;
		try Push.add(&rows, arena, sessions, asking, session.id, busy, session.blocked.len > 0, session.failure.len > 0);
	}
	for (running) |id| {
		const child = for (sessions) |entry| {
			if (std.mem.eql(u8, entry.id, id)) break entry.parent.len > 0;
		} else false;
		if (!child) try Push.add(&rows, arena, sessions, asking, id, true, false, false);
	}

	sortmod.stable(WorkOut, rows.items, {}, workFirst);
	var kept: std.ArrayListUnmanaged(WorkOut) = .empty;
	var failures: usize = 0;
	for (rows.items) |row| {
		if (row.failed) {
			failures += 1;
			if (failures > 3) continue;
		}
		try kept.append(arena, row);
	}
	return kept.items;
}

test "working rows rank working, asking, then failed, and keep three failures" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const base: SessionOut = .{ .id = "", .title = "", .provider = "", .source = "", .parent = "", .directory = "", .status = "idle", .blocked = "", .failure = "", .updated = 0 };
	var sessions: [7]SessionOut = @splat(base);
	const ids = [_][]const u8{ "f1", "f2", "f3", "f4", "ask", "sub", "busy" };
	for (&sessions, ids) |*session, id| session.id = id;
	for (sessions[0..4], 0..) |*session, i| {
		session.failure = "boom";
		session.updated = @intCast(i);
	}
	sessions[4].blocked = "permission";
	sessions[5].parent = "busy";
	sessions[5].status = "busy";
	sessions[6].status = "busy";
	sessions[6].source = "claude";

	const rows = try workingRows(arena.allocator(), &sessions, &.{ "sub", "ghost" }, &.{});
	try std.testing.expectEqual(@as(usize, 6), rows.len);
	try std.testing.expectEqualStrings("busy", rows[0].id);
	try std.testing.expectEqualStrings("claude", rows[0].icon);
	try std.testing.expectEqualStrings("ghost", rows[1].id);
	try std.testing.expectEqualStrings("ask", rows[2].id);
	try std.testing.expectEqualStrings("f4", rows[3].id);
}

fn isBusy(status: []const u8) bool {
	return std.mem.eql(u8, status, "busy") or std.mem.eql(u8, status, "retry");
}

fn inList(items: []const []u8, id: []const u8) bool {
	for (items) |item| {
		if (std.mem.eql(u8, item, id)) return true;
	}

	return false;
}

fn permissionText(data: json.Value) []const u8 {
	const message = json.textAt(data, "message");
	if (message.len > 0) return message;

	const action = json.textAt(data, "action");
	if (action.len > 0) return action;

	return "permission needed";
}



test "a running session wins over a stale status" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const self = try Opencode.create(allocator, io, &hub, &client);

	try self.running.append(allocator, try allocator.dupe(u8, "ses_a"));
	const session = try self.sessionFor("ses_a");
	try setStr(allocator, &session.status, "idle");

	try std.testing.expectEqualStrings("working", self.faceState());
}

test "the active list clears a stale busy status" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const self = try Opencode.create(allocator, io, &hub, &client);

	const stale = try self.sessionFor("ses_stale");
	try setStr(allocator, &stale.status, "busy");
	const live = try self.sessionFor("ses_live");
	try setStr(allocator, &live.status, "busy");

	const running = [_][]u8{@constCast("ses_live")};
	try std.testing.expect(self.clearStaleBusyLocked(&running));
	try std.testing.expectEqualStrings("idle", stale.status);
	try std.testing.expectEqualStrings("busy", live.status);
	try std.testing.expectEqualStrings("working", self.faceState());
}

const Posted = struct {
	allocator: Allocator,
	count: usize = 0,
	app: []const u8 = "",
	summary: []const u8 = "",
	body: []const u8 = "",

	fn run(ctx: *anyopaque, app: []const u8, summary: []const u8, body: []const u8, _: i32) void {
		const self: *Posted = @ptrCast(@alignCast(ctx));
		self.count += 1;
		self.app = self.allocator.dupe(u8, app) catch return;
		self.summary = self.allocator.dupe(u8, summary) catch return;
		self.body = self.allocator.dupe(u8, body) catch return;
	}
};

test "the event stream drives the face state machine" {
	const io = std.testing.io;
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const allocator = arena.allocator();
	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const provider = try Opencode.create(allocator, io, &hub, &client);

	try std.testing.expectEqualStrings("idle", provider.faceState());

	provider.handleEvent("{\"type\":\"session.execution.started\",\"data\":{\"sessionID\":\"a\"}}");
	try std.testing.expectEqualStrings("working", provider.faceState());

	provider.handleEvent("{\"type\":\"session.execution.failed\",\"data\":{\"sessionID\":\"a\",\"error\":{\"message\":\"boom\"}}}");
	try std.testing.expectEqualStrings("error", provider.faceState());
	try std.testing.expectEqualStrings("boom", provider.detail());

	provider.handleEvent("{\"type\":\"permission.asked\",\"data\":{\"sessionID\":\"a\",\"message\":\"allow?\"}}");
	try std.testing.expectEqualStrings("blocked", provider.faceState());
	try std.testing.expectEqualStrings("allow?", provider.detail());

	provider.handleEvent("{\"type\":\"permission.replied\",\"data\":{\"sessionID\":\"a\"}}");
	try std.testing.expectEqualStrings("error", provider.faceState());

	provider.handleEvent("{\"type\":\"session.execution.started\",\"data\":{\"sessionID\":\"a\"}}");
	try std.testing.expectEqualStrings("working", provider.faceState());

	provider.handleEvent("{\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"a\"}}");
	try std.testing.expectEqualStrings("idle", provider.faceState());

	provider.handleEvent("{\"type\":\"form.created\",\"data\":{\"sessionID\":\"b\",\"title\":\"pick\"}}");
	try std.testing.expectEqualStrings("blocked", provider.faceState());
	try std.testing.expectEqualStrings("pick", provider.detail());

	provider.handleEvent("{\"type\":\"form.cancelled\",\"data\":{\"sessionID\":\"b\"}}");
	try std.testing.expectEqualStrings("idle", provider.faceState());

	provider.handleEvent("{\"type\":\"session.status\",\"data\":{\"sessionID\":\"c\",\"status\":{\"type\":\"busy\"}}}");
	try std.testing.expectEqualStrings("working", provider.faceState());

	provider.handleEvent("{\"type\":\"session.idle\",\"data\":{\"sessionID\":\"c\"}}");
	try std.testing.expectEqualStrings("idle", provider.faceState());

	provider.handleEvent("not json at all");
	try std.testing.expectEqualStrings("idle", provider.faceState());
}

test "a finished session posts a notification" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const self = try Opencode.create(allocator, io, &hub, &client);
	var posted: Posted = .{ .allocator = allocator };
	self.attach(.{ .ctx = &posted, .run = Posted.run });
	self.finished_toast = true;

	self.handleEvent("{\"type\":\"session.created\",\"data\":{\"sessionID\":\"ses_done\",\"title\":\"Greeting\"}}");
	self.handleEvent("{\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"ses_done\"}}");

	try std.testing.expectEqual(@as(usize, 1), posted.count);
	try std.testing.expectEqualStrings("OpenCode", posted.app);
	try std.testing.expectEqualStrings("Greeting", posted.summary);
	try std.testing.expectEqualStrings("Task finished", posted.body);
}

test "a session that finishes twice is listed once and dismissed once" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const self = try Opencode.create(allocator, io, &hub, &client);

	self.handleEvent("{\"type\":\"session.created\",\"data\":{\"sessionID\":\"ses_a\",\"title\":\"A\"}}");
	self.handleEvent("{\"type\":\"session.created\",\"data\":{\"sessionID\":\"ses_b\",\"title\":\"B\"}}");
	self.handleEvent("{\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"ses_a\"}}");
	self.handleEvent("{\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"ses_b\"}}");
	self.handleEvent("{\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"ses_a\"}}");

	try std.testing.expectEqual(@as(usize, 2), self.done.items.len);
	try std.testing.expectEqualStrings("ses_a", self.done.items[0].id);

	self.dismiss("ses_a");

	try std.testing.expectEqual(@as(usize, 1), self.done.items.len);
	try std.testing.expectEqualStrings("ses_b", self.done.items[0].id);
}

test "dismissing a failed session clears its error" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var client = http.Client.init(allocator, io);
	const self = try Opencode.create(allocator, io, &hub, &client);

	self.handleEvent("{\"type\":\"session.created\",\"data\":{\"sessionID\":\"ses_err\",\"title\":\"Broken\"}}");
	self.handleEvent("{\"type\":\"session.execution.failed\",\"data\":{\"sessionID\":\"ses_err\",\"error\":{\"message\":\"boom\"}}}");

	try std.testing.expectEqualStrings("error", self.faceState());

	self.dismiss("ses_err");

	try std.testing.expectEqualStrings("idle", self.faceState());
	try std.testing.expectEqualStrings("", self.detail());
}

const credential_query = "SELECT COALESCE(json_extract(value, '$.key'), json_extract(value, '$.access')) AS token FROM credential WHERE active = 1 AND integration_id IN ('opencode-go', 'opencode') AND json_valid(value) AND COALESCE(json_extract(value, '$.key'), json_extract(value, '$.access')) IS NOT NULL ORDER BY CASE integration_id WHEN 'opencode-go' THEN 0 ELSE 1 END, time_updated DESC LIMIT 1;";

fn storedCredential(io: Io, allocator: Allocator) ?[]u8 {
	if (proc.env(io, allocator, "OPENCODE_API_KEY")) |token| if (token.len > 0) return allocator.dupe(u8, token) catch null;

	const xdg = proc.env(io, allocator, "XDG_DATA_HOME") orelse "";
	const data = if (xdg.len > 0) allocator.dupe(u8, xdg) catch return null else std.fmt.allocPrint(allocator, "{s}/.local/share", .{proc.home(io, allocator)}) catch return null;
	defer allocator.free(data);
	const directory = std.fmt.allocPrint(allocator, "{s}/opencode", .{data}) catch return null;
	defer allocator.free(directory);

	const override = proc.env(io, allocator, "OPENCODE_DB");
	if (override) |path| if (path.len == 0 or std.mem.eql(u8, path, ":memory:")) return legacyCredential(io, allocator, directory);
	const database = if (override) |path|
		if (std.fs.path.isAbsolute(path)) allocator.dupe(u8, path) catch return null else std.fmt.allocPrint(allocator, "{s}/{s}", .{ directory, path }) catch return null
	else
		std.fmt.allocPrint(allocator, "{s}/opencode.db", .{directory}) catch return null;
	defer allocator.free(database);

	const result = exec.run(io, allocator, &.{ "sqlite3", "-readonly", "-json", database, credential_query }) catch return legacyCredential(io, allocator, directory);
	defer result.deinit(allocator);
	return if (result.code == 0) parseCredential(allocator, result.out, true) orelse legacyCredential(io, allocator, directory) else legacyCredential(io, allocator, directory);
}

fn legacyCredential(io: Io, allocator: Allocator, directory: []const u8) ?[]u8 {
	const auth_path = std.fmt.allocPrint(allocator, "{s}/auth.json", .{directory}) catch return null;
	defer allocator.free(auth_path);
	const body = proc.readFile(io, allocator, auth_path) catch return null;
	defer allocator.free(body);
	return parseCredential(allocator, body, false);
}

fn parseCredential(allocator: Allocator, body: []const u8, database: bool) ?[]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const parsed = json.parse(arena.allocator(), body) catch return null;
	const token: []const u8 = if (database) blk: {
		const rows = json.list(parsed.value);
		break :blk if (rows.len > 0) json.textAt(rows[0], "token") else "";
	} else blk: {
		for ([_][]const u8{ "opencode-go", "opencode" }) |provider| for ([_][]const u8{ "key", "access" }) |field| {
			const value = json.textDeep(parsed.value, &.{ provider, field });
			if (value.len > 0) break :blk value;
		};
		break :blk "";
	};
	if (token.len == 0) return null;
	return allocator.dupe(u8, token) catch null;
}

test "database credential output reads a token" {
	const token = parseCredential(std.testing.allocator, "[{\"token\":\"secret-value\"}]", true) orelse return error.MissingToken;
	defer std.testing.allocator.free(token);
	try std.testing.expectEqualStrings("secret-value", token);
}

test "database credential output ignores missing credentials" {
	try std.testing.expect(parseCredential(std.testing.allocator, "[]", true) == null);
}

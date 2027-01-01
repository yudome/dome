const std = @import("std");
const Settings = @import("../../services/settings.zig").Settings;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const iconsmod = @import("../../lib/desktop/icons.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;
const Bus = opaque {};

const ProfileView = extern struct {
	index: i32 = 0,
	unavailable: i32 = 0,
	description: ?[*:0]const u8 = null,
};

const NodeView = extern struct {
	id: u32 = 0,
	state: ?[*:0]const u8 = null,
	name: ?[*:0]const u8 = null,
	app: ?[*:0]const u8 = null,
	media_class: ?[*:0]const u8 = null,
	description: ?[*:0]const u8 = null,
	binary: ?[*:0]const u8 = null,
	pid_app: ?[*:0]const u8 = null,
	pid_sec: ?[*:0]const u8 = null,
	icon_name: ?[*:0]const u8 = null,
	device_id: ?[*:0]const u8 = null,
	client_id: u32 = 0,
	volume: f32 = 0,
	mute: i32 = 0,
};

const ClientView = extern struct {
	id: u32 = 0,
	app: ?[*:0]const u8 = null,
	binary: ?[*:0]const u8 = null,
	pid_app: ?[*:0]const u8 = null,
	pid_sec: ?[*:0]const u8 = null,
	icon_name: ?[*:0]const u8 = null,
};

const DeviceView = extern struct {
	id: u32 = 0,
	media_class: ?[*:0]const u8 = null,
	description: ?[*:0]const u8 = null,
	device_id: ?[*:0]const u8 = null,
	profiles: ?[*]const ProfileView = null,
	profile_count: u32 = 0,
	active_profile: i32 = -1,
	has_routes: i32 = 0,
	free_input: i32 = 0,
};

const SnapshotView = extern struct {
	nodes: ?[*]const NodeView = null,
	node_count: u32 = 0,
	clients: ?[*]const ClientView = null,
	client_count: u32 = 0,
	devices: ?[*]const DeviceView = null,
	device_count: u32 = 0,
	default_sink: ?[*:0]const u8 = null,
	default_source: ?[*:0]const u8 = null,
};

extern fn audio_bus_open() ?*Bus;
extern fn audio_bus_close(bus: *Bus) void;
extern fn audio_bus_alive(bus: *Bus) c_int;
extern fn audio_bus_wait(bus: *Bus, timeout_ms: c_int) c_int;
extern fn audio_bus_snapshot(bus: *Bus, cb: *const fn (?*anyopaque, *const SnapshotView) callconv(.c) void, ctx: ?*anyopaque) void;
extern fn audio_bus_set_volume(bus: *Bus, id: u32, level: f64) c_int;
extern fn audio_bus_set_mute(bus: *Bus, id: u32, mute: c_int) c_int;
extern fn audio_bus_set_default(bus: *Bus, id: u32) c_int;
extern fn audio_bus_set_profile(bus: *Bus, id: u32, profile: i32) c_int;

const pending_ms = 600;

const Node = struct {
	id: i64 = 0,
	name: []u8 = &.{},
	app: []u8 = &.{},
	class: []u8 = &.{},
	description: []u8 = &.{},
	binary: []u8 = &.{},
	pid: []u8 = &.{},
	icon_name: []u8 = &.{},
	icon: []u8 = &.{},
	volume: f64 = 0,
	mute: bool = false,
	is_stream: bool = false,
	is_sink: bool = false,
	state: []u8 = &.{},
	pending: f64 = -1,
	pending_until: i64 = 0,
	shown_until: i64 = 0,
};

const PropsOut = struct {
	@"node.name": []const u8,
	@"application.name": []const u8,
	@"application.process.binary": []const u8,
	@"application.process.id": []const u8,
	@"media.class": []const u8,
};

const NodeOut = struct {
	id: i64,
	name: []const u8,
	app: []const u8,
	appId: []const u8,
	appIds: []const []const u8,
	class: []const u8,
	description: []const u8,
	volume: f64,
	volumeText: []const u8,
	icon: []const u8,
	mute: bool,
	muted: bool,
	isStream: bool,
	isSink: bool,
	isDefault: bool,
	shown: bool,
	playing: bool,
	ready: bool,
	running: bool,
	props: PropsOut,
};

const DeviceOut = struct {
	id: i64,
	name: []const u8,
	sink: bool,
	default: bool,
};

const Out = struct {
	nodes: []NodeOut,
	sinks: []DeviceOut,
	sources: []DeviceOut,
	streams: []i64,
	order: []i64,
	sink: i64,
	source: i64,
	hasInput: bool,
	recording: bool,
	watch: bool,
	tick: u64,
};

const Profile = struct { profile: i64, name: []const u8, active: bool };
const Card = struct { id: i64, name: []const u8, profiles: []Profile };

pub const Audio = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	resolver: ?*iconsmod.Icons = null,
	mutex: std.Io.Mutex = .init,
	sample_mutex: std.Io.Mutex = .init,
	bus_mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	cards_arena: std.heap.ArenaAllocator,
	cards: []Card = &.{},
	nodes: std.ArrayListUnmanaged(Node) = .empty,
	sink: i64 = 0,
	source: i64 = 0,
	has_input: bool = false,
	watch: std.atomic.Value(bool) = .init(false),
	tick: std.atomic.Value(u64) = .init(0),
	beats: usize = 0,
	publish_wanted: std.atomic.Value(bool) = .init(false),
	publisher: looper.Loop = .{ .interval_ms = 0 },
	audio_wake: std.atomic.Value(bool) = .init(false),
	retry_ms: i64 = 0,
	bus: ?*Bus = null,
	hold_ms: i64 = 1500,
	only_playing: bool = true,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, resolver: *iconsmod.Icons) !*Audio {
		const self = try allocator.create(Audio);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.resolver = resolver,
			.scratch = std.heap.ArenaAllocator.init(allocator),
			.cards_arena = std.heap.ArenaAllocator.init(allocator),
		};

		self.loadConfig();

		return self;
	}

	const volume_spec = catalog.Spec{
		.name = "volume",
		.summary = "Set the volume of the default output or a node",
		.args = &.{ catalog.opt(catalog.i("id")), catalog.nr("level", 0, 1) },
		.safety = .safe,
	};

	pub const commands = [_]catalog.Command(Audio){
		.{ .spec = volume_spec, .run = cmdVolume },
		.{ .spec = .{ .name = "mute", .summary = "Mute or unmute a node", .args = &.{ catalog.i("id"), catalog.b("muted") }, .safety = .safe }, .run = cmdMute },
		.{ .spec = .{ .name = "default", .summary = "Set the default output node", .args = &.{catalog.i("id")}, .safety = .safe }, .run = cmdDefault },
		.{ .spec = .{ .name = "watch", .summary = "Toggle live volume sampling", .args = &.{catalog.b("on")}, .safety = .safe }, .run = cmdWatch },
		.{ .spec = .{ .name = "step", .summary = "Nudge the default output volume", .args = &.{catalog.any("step")}, .safety = .safe }, .run = cmdStep },
	};

	pub const calls = [_]catalog.Call(Audio){
		.{ .spec = volume_spec, .run = callVolume },
		.{ .spec = .{ .name = "list", .summary = "Outputs, inputs, apps playing or recording, and sound cards with their profiles", .args = &.{}, .safety = .safe, .reads = true }, .run = callList },
		.{ .spec = .{ .name = "profile", .summary = "Switch a sound card to one of its profiles", .args = &.{ catalog.i("id"), catalog.i("profile") }, .safety = .safe }, .run = callProfile },
	};

	pub fn provider(self: *Audio) hubmod.Provider {
		return hubmod.Provider.of(Audio, "audio", self);
	}

	fn cmdVolume(self: *Audio, value: json.Value) void {
		const target = json.field(value, "volume") orelse return;
		self.setVolume(json.integer(json.field(target, "id")), json.numberAt(target, "level")) catch {};
	}

	fn callVolume(self: *Audio, args: json.Value, allocator: Allocator) anyerror![]u8 {
		if (args != .object or json.field(args, "level") == null) return error.Invalid;
		try self.setVolume(json.integer(json.field(args, "id")), json.numberAt(args, "level"));
		return allocator.dupe(u8, "{}");
	}

	fn callList(self: *Audio, _: json.Value, allocator: Allocator) anyerror![]u8 {
		if (!self.sampleSerial()) return error.NoSound;
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{
			.outputs = try soundList(a, self.nodes.items, .output, self.sink),
			.inputs = try soundList(a, self.nodes.items, .input, self.source),
			.apps = try soundList(a, self.nodes.items, .app, 0),
			.cards = self.cards,
		}, .{})});
	}

	fn callProfile(self: *Audio, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const id = json.integer(json.field(args, "id"));
		const profile = json.integer(json.field(args, "profile"));
		if (!self.sampleSerial()) return error.NoSound;
		self.mutex.lockUncancelable(self.io);
		const card = for (self.cards) |entry| {
			if (entry.id == id) break entry;
		} else {
			self.mutex.unlock(self.io);
			return error.UnknownCard;
		};
		for (card.profiles) |known| {
			if (known.profile == profile) break;
		} else {
			self.mutex.unlock(self.io);
			return error.UnknownProfile;
		}
		self.mutex.unlock(self.io);

		if (id <= 0 or id > std.math.maxInt(u32) or profile < 0 or profile > std.math.maxInt(i32)) return error.ProfileFailed;
		self.bus_mutex.lockUncancelable(self.io);
		const result = if (self.bus) |bus| audio_bus_set_profile(bus, @intCast(id), @intCast(profile)) else -1;
		self.bus_mutex.unlock(self.io);
		if (result != 0) return error.ProfileFailed;
		return allocator.dupe(u8, "{\"done\":true}");
	}

	fn cmdMute(self: *Audio, value: json.Value) void {
		const target = json.field(value, "mute") orelse return;
		const id = json.integer(json.field(target, "id"));
		if (id >= 0) self.setMute(id, json.flag(target, "muted"));
	}

	fn cmdDefault(self: *Audio, value: json.Value) void {
		const target = json.field(value, "default") orelse return;
		const id = json.integer(json.field(target, "id"));
		if (id > 0) self.setDefault(id);
	}

	fn cmdWatch(self: *Audio, value: json.Value) void {
		const target = json.field(value, "watch") orelse return;
		self.setWatch(json.flag(target, "on"));
	}

	fn cmdStep(self: *Audio, value: json.Value) void {
		const target = json.field(value, "step") orelse return;
		const delta = switch (target) {
			.integer, .float, .number_string => json.number(target),
			else => json.numberAt(target, "delta"),
		};
		self.step(delta);
	}

	pub fn start(self: *Audio) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();

		const publisher = try std.Thread.spawn(.{}, publishLoop, .{self});
		publisher.detach();
	}

	fn publishLoop(self: *Audio) void {
		self.publisher.runQueue(Audio, self, publishBeat);
	}

	fn publishBeat(self: *Audio) void {
		sleep.ms(20);
		if (self.publish_wanted.swap(false, .monotonic)) self.hub.publish();
	}

	fn wakePublish(self: *Audio) void {
		self.publish_wanted.store(true, .monotonic);
		self.publisher.wake();
	}

	fn waitBus(ctx: *anyopaque, ms: u64) void {
		const self: *Audio = @ptrCast(@alignCast(ctx));
		self.bus_mutex.lockUncancelable(self.io);
		const bus = self.bus;
		self.bus_mutex.unlock(self.io);
		if (bus) |handle| {
			if (audio_bus_wait(handle, @intCast(@min(ms, 5000))) > 0) self.audio_wake.store(true, .release);
			return;
		}
		sleep.ms(@intCast(@min(ms, 1000)));
	}

	fn loop(self: *Audio) void {
		var runner = looper.Loop{
			.interval_ms = 1000,
			.waiter = .{ .ctx = self, .wait = waitBus },
		};
		runner.run(Audio, self, beat);
	}

	fn beat(self: *Audio) looper.Next {
		if (self.audio_wake.swap(false, .acq_rel)) _ = self.sampleSerial();
		self.maintainBus();
		if (self.expireHolds()) self.hub.publish();

		self.beats +%= 1;
		return .ok;
	}

	fn maintainBus(self: *Audio) void {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();
		self.bus_mutex.lockUncancelable(self.io);
		if (self.bus) |bus| {
			if (audio_bus_alive(bus) == 0) {
				audio_bus_close(bus);
				self.bus = null;
				self.retry_ms = now + 5000;
			}
			self.bus_mutex.unlock(self.io);
			return;
		}
		if (now < self.retry_ms) {
			self.bus_mutex.unlock(self.io);
			return;
		}
		const opened = audio_bus_open();
		if (opened) |bus| {
			self.bus = bus;
			self.retry_ms = 0;
		} else {
			self.retry_ms = now + 5000;
		}
		self.bus_mutex.unlock(self.io);
	}

	fn loadConfig(self: *Audio) void {
		const cfg = Settings.load(self.io, self.allocator) orelse return;
		defer cfg.deinit();

		self.hold_ms = cfg.int("mixerHoldMs", self.hold_ms);
		self.only_playing = cfg.flag("mixerOnlyPlaying", self.only_playing);
	}

	fn playing(node: Node) bool {
		return std.mem.eql(u8, node.state, "running");
	}

	fn live(self: *Audio, node: Node) bool {
		const input = std.mem.indexOf(u8, node.class, "Input") != null;

		if (node.state.len == 0 or !node.is_stream or input) return false;

		return !self.only_playing or playing(node);
	}

	fn shown(self: *Audio, node: Node, now: i64) bool {
		return self.live(node) or (node.shown_until != 0 and now < node.shown_until);
	}

	fn expireHolds(self: *Audio) bool {
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);

		var changed = false;

		for (self.nodes.items) |*node| {
			if (node.shown_until == 0 or now < node.shown_until) continue;

			node.shown_until = 0;
			changed = true;
		}

		self.mutex.unlock(self.io);

		return changed;
	}

	pub fn setWatch(self: *Audio, watched: bool) void {
		const was = self.watch.swap(watched, .monotonic);

		if (watched and !was) _ = self.sampleSerial();
	}

	fn sampleSerial(self: *Audio) bool {
		self.sample_mutex.lockUncancelable(self.io);
		defer self.sample_mutex.unlock(self.io);

		return self.sample();
	}

	const SnapshotOut = struct { audio: *Audio, changed: bool = false };

	fn snapshotCallback(ctx: ?*anyopaque, view: *const SnapshotView) callconv(.c) void {
		const out: *SnapshotOut = @ptrCast(@alignCast(ctx.?));
		out.changed = out.audio.applyView(view);
	}

	fn sample(self: *Audio) bool {
		self.bus_mutex.lockUncancelable(self.io);
		const bus = self.bus orelse {
			self.bus_mutex.unlock(self.io);
			return false;
		};
		var out: SnapshotOut = .{ .audio = self };
		audio_bus_snapshot(bus, snapshotCallback, &out);
		self.bus_mutex.unlock(self.io);
		if (out.changed) self.hub.publish();
		return true;
	}

	fn freeNode(self: *Audio, node: Node) void {
		inline for (.{ "name", "app", "class", "description", "binary", "pid", "icon_name", "icon", "state" }) |field| self.allocator.free(@field(node, field));
	}

	fn applyView(self: *Audio, view: *const SnapshotView) bool {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		const nodes = viewSlice(NodeView, view.nodes, view.node_count);
		const clients = viewSlice(ClientView, view.clients, view.client_count);
		const devices = viewSlice(DeviceView, view.devices, view.device_count);

		var sink_name: []const u8 = "";
		var source_name: []const u8 = "";
		if (parseName(a, viewText(view.default_sink))) |name| sink_name = name;
		if (parseName(a, viewText(view.default_source))) |name| source_name = name;

		var next: std.ArrayListUnmanaged(Node) = .empty;
		var sink: i64 = 0;
		var source: i64 = 0;
		var has_input = true;
		var sources_seen = false;

		for (nodes) |*n| {
			const media_class = viewText(n.media_class);
			if (media_class.len == 0) continue;

			const name_text = viewText(n.name);
			const client = clientOf(clients, n.client_id);
			const client_app = if (client) |c| viewText(c.app) else "";
			const client_binary = if (client) |c| viewText(c.binary) else "";
			const client_pid_app = if (client) |c| viewText(c.pid_app) else "";
			const client_pid_sec = if (client) |c| viewText(c.pid_sec) else "";
			const client_icon = if (client) |c| viewText(c.icon_name) else "";

			var app = first(viewText(n.app), client_app);
			if (app.len == 0) app = viewText(n.description);
			if (app.len == 0) app = name_text;

			var description = viewText(n.description);
			if (description.len == 0) description = app;

			const binary = first(viewText(n.binary), client_binary);
			const pid_text = first(first(viewText(n.pid_app), client_pid_app), first(viewText(n.pid_sec), client_pid_sec));
			const icon_name = first(viewText(n.icon_name), client_icon);
			const id: i64 = @intCast(n.id);

			if (std.mem.eql(u8, name_text, sink_name)) sink = id;
			if (std.mem.eql(u8, name_text, source_name)) source = id;

			if (std.mem.indexOf(u8, media_class, "Audio/Source") != null) {
				sources_seen = true;
				const device_id = viewText(n.device_id);
				var free = true;
				for (devices) |*dev| {
					if (dev.has_routes == 0) continue;
					if (deviceMatches(dev.*, device_id)) free = dev.free_input != 0;
				}
				has_input = has_input and free;
			}

			next.append(self.allocator, .{
				.id = id,
				.name = self.allocator.dupe(u8, name_text) catch continue,
				.app = self.allocator.dupe(u8, app) catch continue,
				.class = self.allocator.dupe(u8, media_class) catch continue,
				.description = self.allocator.dupe(u8, description) catch continue,
				.binary = self.allocator.dupe(u8, binary) catch continue,
				.pid = self.allocator.dupe(u8, pid_text) catch continue,
				.icon_name = self.allocator.dupe(u8, icon_name) catch continue,
				.volume = @round(@as(f64, n.volume) * 1000.0) / 1000.0,
				.mute = n.mute != 0,
				.is_stream = std.mem.startsWith(u8, media_class, "Stream/"),
				.is_sink = std.mem.eql(u8, media_class, "Audio/Sink"),
				.state = self.allocator.dupe(u8, viewText(n.state)) catch continue,
			}) catch continue;
		}

		if (sink == 0) {
			for (next.items) |node| if (node.is_sink) {
				sink = node.id;
				break;
			};
		}
		if (source == 0) {
			for (next.items) |node| if (std.mem.indexOf(u8, node.class, "Audio/Source") != null) {
				source = node.id;
				break;
			};
		}

		self.mutex.lockUncancelable(self.io);
		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		for (next.items) |*node| {
			var icon: ?[]u8 = null;
			for (self.nodes.items) |old| {
				if (old.id != node.id) continue;
				node.pending = old.pending;
				node.pending_until = old.pending_until;
				if (old.pending >= 0 and now < old.pending_until) node.volume = old.pending;
				if (self.live(node.*)) {
					node.shown_until = 0;
				} else if (self.live(old)) {
					node.shown_until = now + self.hold_ms;
				} else {
					node.shown_until = old.shown_until;
				}
				if (sameMetadata(old, node.*)) icon = old.icon;
			}
			const resolved: []u8 = if (icon) |kept|
				self.allocator.dupe(u8, kept) catch &.{}
			else
				self.resolveIcon(node.*);
			self.allocator.free(node.icon);
			node.icon = resolved;
		}

		const changed = !sameNodes(self.nodes.items, next.items, self.sink, sink) or
			self.source != source or
			self.has_input != (sources_seen and has_input);

		for (self.nodes.items) |node| self.freeNode(node);
		self.nodes.deinit(self.allocator);
		self.nodes = next;
		self.sink = sink;
		self.source = source;
		self.has_input = sources_seen and has_input;

		_ = self.cards_arena.reset(.retain_capacity);
		self.cards = cardsFrom(self.cards_arena.allocator(), devices) catch &.{};
		self.mutex.unlock(self.io);

		return changed;
	}

	fn resolveIcon(self: *Audio, node: Node) []u8 {
		const resolver = self.resolver orelse return self.allocator.dupe(u8, "") catch &.{};
		if (!node.is_stream) return self.allocator.dupe(u8, "") catch &.{};

		var found = resolver.lookup(node.icon_name);

		if (found.path.len == 0 and node.pid.len > 0) {
			const pid = std.fmt.parseInt(i64, node.pid, 10) catch 0;
			if (pid > 0) found = resolver.lookupPid(pid);
		}

		if (found.path.len == 0) {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();

			const ids = appIds(arena.allocator(), node) catch &.{};

			for (ids) |id| {
				found = resolver.lookup(id);
				if (found.path.len > 0) break;
			}
		}

		if (found.path.len == 0) return self.allocator.dupe(u8, "") catch &.{};

		return std.fmt.allocPrint(self.allocator, "file://{s}", .{found.path}) catch &.{};
	}

	fn sendVolume(self: *Audio, id: i64, level: f64) void {
		if (id <= 0 or id > std.math.maxInt(u32)) return;
		self.bus_mutex.lockUncancelable(self.io);
		if (self.bus) |b| _ = audio_bus_set_volume(b, @intCast(id), level);
		self.bus_mutex.unlock(self.io);
	}

	fn sendMute(self: *Audio, id: i64, mute: bool) void {
		if (id <= 0 or id > std.math.maxInt(u32)) return;
		self.bus_mutex.lockUncancelable(self.io);
		if (self.bus) |b| _ = audio_bus_set_mute(b, @intCast(id), @intFromBool(mute));
		self.bus_mutex.unlock(self.io);
	}

	pub fn step(self: *Audio, delta: f64) void {
		_ = self.tick.fetchAdd(1, .monotonic);

		const until = std.Io.Clock.real.now(self.io).toMilliseconds() + pending_ms;

		var id: i64 = 0;
		var level: f64 = 0;
		var muted = false;

		self.mutex.lockUncancelable(self.io);
		for (self.nodes.items) |*node| {
			if (node.id != self.sink) continue;

			muted = node.mute;
			node.mute = false;
			node.volume = std.math.clamp(node.volume + delta, 0, 1);
			node.pending = node.volume;
			node.pending_until = until;
			id = node.id;
			level = node.volume;
		}
		self.mutex.unlock(self.io);

		if (id <= 0) return;

		self.wakePublish();
		if (muted) self.sendMute(id, false);
		self.sendVolume(id, level);
	}

	pub fn setVolume(self: *Audio, id: i64, fraction: f64) !void {
		const level = std.math.clamp(fraction, 0, 1);
		const until = std.Io.Clock.real.now(self.io).toMilliseconds() + pending_ms;

		self.mutex.lockUncancelable(self.io);
		if (id < 0) {
			self.mutex.unlock(self.io);
			return error.InvalidNode;
		}
		const target = if (id == 0) self.sink else id;
		if (target <= 0) {
			self.mutex.unlock(self.io);
			return error.NoDefaultSink;
		}
		var matched = false;
		for (self.nodes.items) |*node| {
			if (node.id != target) continue;
			matched = true;
			node.volume = level;
			node.pending = level;
			node.pending_until = until;
		}
		if (id > 0 and !matched) {
			self.mutex.unlock(self.io);
			return error.UnknownNode;
		}
		self.mutex.unlock(self.io);
		if (id > 0 and !matched) return error.UnknownNode;

		self.wakePublish();
		self.sendVolume(target, level);
	}

	pub fn setMute(self: *Audio, id: i64, mute: bool) void {
		const until = std.Io.Clock.real.now(self.io).toMilliseconds() + pending_ms;

		self.mutex.lockUncancelable(self.io);
		const target = if (id == 0) self.sink else id;
		if (target <= 0) {
			self.mutex.unlock(self.io);
			return;
		}
		for (self.nodes.items) |*node| {
			if (node.id != target) continue;

			node.mute = mute;
			node.pending = -1;
			node.pending_until = until;
		}
		self.mutex.unlock(self.io);

		self.hub.publish();
		self.sendMute(target, mute);
	}

	pub fn setDefault(self: *Audio, id: i64) void {
		if (id <= 0 or id > std.math.maxInt(u32)) return;
		self.bus_mutex.lockUncancelable(self.io);
		if (self.bus) |b| _ = audio_bus_set_default(b, @intCast(id));
		self.bus_mutex.unlock(self.io);
	}

	pub fn microphones(self: *Audio, allocator: Allocator) ![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(try deviceList(arena.allocator(), self.nodes.items, false, self.source), .{})});
	}

	pub fn render(self: *Audio, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		var nodes: std.ArrayListUnmanaged(NodeOut) = .empty;
		var streams: std.ArrayListUnmanaged(i64) = .empty;
		var order: std.ArrayListUnmanaged(i64) = .empty;
		var recording = false;

		if (self.sink != 0) try order.append(arena, self.sink);
		if (self.has_input and self.source != 0) try order.append(arena, self.source);

		for (self.nodes.items) |node| {
			const running = std.mem.eql(u8, node.state, "running");
			const ready = node.state.len > 0;
			const input = std.mem.indexOf(u8, node.class, "Input") != null;
			const visible = self.shown(node, now);

			if (node.is_stream and running and input) recording = true;

			if (visible and !std.mem.startsWith(u8, node.name, "yudae-")) {
				try streams.append(arena, node.id);
				try order.append(arena, node.id);
			}

			try nodes.append(arena, .{
				.id = node.id,
				.name = node.name,
				.app = node.app,
				.appId = if (node.name.len > 0) node.name else node.app,
				.appIds = try appIds(arena, node),
				.class = node.class,
				.description = node.description,
				.volume = node.volume,
				.volumeText = try percentText(arena, node.volume),
				.icon = node.icon,
				.mute = node.mute,
				.muted = node.mute,
				.isStream = node.is_stream,
				.isSink = node.is_sink,
				.isDefault = node.id == self.sink or node.id == self.source,
				.shown = visible,
				.playing = running,
				.ready = ready,
				.running = running,
				.props = .{
					.@"node.name" = node.name,
					.@"application.name" = node.app,
					.@"application.process.binary" = node.binary,
					.@"application.process.id" = node.pid,
					.@"media.class" = node.class,
				},
			});
		}

		try writer.print("{f}", .{std.json.fmt(Out{
			.nodes = nodes.items,
			.sinks = try deviceList(arena, self.nodes.items, true, self.sink),
			.sources = try deviceList(arena, self.nodes.items, false, self.source),
			.streams = streams.items,
			.order = order.items,
			.sink = self.sink,
			.source = self.source,
			.hasInput = self.has_input,
			.recording = recording,
			.watch = self.watch.load(.monotonic),
			.tick = self.tick.load(.monotonic),
		}, .{})});
	}
};

fn viewText(ptr: ?[*:0]const u8) []const u8 {
	return if (ptr) |p| std.mem.span(p) else "";
}

fn viewSlice(comptime T: type, ptr: ?[*]const T, count: u32) []const T {
	const p = ptr orelse return &.{};
	return p[0..@intCast(count)];
}

fn first(a: []const u8, b: []const u8) []const u8 {
	return if (a.len > 0) a else b;
}

fn parseName(arena: Allocator, raw: []const u8) ?[]const u8 {
	if (raw.len == 0) return null;
	const parsed = json.parse(arena, raw) catch return null;
	const name = json.textAt(parsed.value, "name");
	return if (name.len > 0) name else null;
}

fn clientOf(clients: []const ClientView, id: u32) ?*const ClientView {
	if (id == 0) return null;
	for (clients) |*client| if (client.id == id) return client;
	return null;
}

fn deviceMatches(dev: DeviceView, device_id: []const u8) bool {
	const own = viewText(dev.device_id);
	if (own.len > 0) return std.mem.eql(u8, own, device_id);
	return device_id.len == 0;
}

fn cardsFrom(arena: Allocator, devices: []const DeviceView) ![]Card {
	var list: std.ArrayListUnmanaged(Card) = .empty;
	for (devices) |*dev| {
		if (!std.mem.eql(u8, viewText(dev.media_class), "Audio/Device")) continue;
		const active: i64 = dev.active_profile;
		var profiles: std.ArrayListUnmanaged(Profile) = .empty;
		for (viewSlice(ProfileView, dev.profiles, dev.profile_count)) |*entry| {
			const index: i64 = entry.index;
			if (index != active and entry.unavailable != 0) continue;
			try profiles.append(arena, .{
				.profile = index,
				.name = try arena.dupe(u8, viewText(entry.description)),
				.active = index == active,
			});
		}
		try list.append(arena, .{
			.id = @intCast(dev.id),
			.name = try arena.dupe(u8, viewText(dev.description)),
			.profiles = profiles.items,
		});
	}
	return list.items;
}

fn deviceList(arena: Allocator, nodes: []const Node, sink: bool, active: i64) ![]DeviceOut {
	var list: std.ArrayListUnmanaged(DeviceOut) = .empty;

	for (nodes) |node| {
		if (node.is_stream or node.is_sink != sink) continue;
		if (std.mem.startsWith(u8, node.class, "Midi/")) continue;
		if (std.mem.startsWith(u8, node.name, "yudae-")) continue;

		try list.append(arena, .{
			.id = node.id,
			.name = node.description,
			.sink = node.is_sink,
			.default = node.id == active,
		});
	}

	return list.items;
}

const Sound = struct { id: i64, name: []const u8, volume: f64, muted: bool, playing: bool, default: bool };

fn soundList(arena: Allocator, nodes: []const Node, kind: enum { output, input, app }, active: i64) ![]Sound {
	var list: std.ArrayListUnmanaged(Sound) = .empty;
	for (nodes) |node| {
		if (std.mem.startsWith(u8, node.class, "Midi/") or std.mem.startsWith(u8, node.name, "yudae-")) continue;
		if (node.is_stream != (kind == .app) or (kind != .app and node.is_sink != (kind == .output))) continue;
		try list.append(arena, .{
			.id = node.id,
			.name = if (kind == .app and node.app.len > 0) node.app else if (node.description.len > 0) node.description else node.name,
			.volume = @round(node.volume * 100) / 100,
			.muted = node.mute,
			.playing = std.mem.eql(u8, node.state, "running"),
			.default = node.id == active,
		});
	}
	return list.items;
}

fn percentText(arena: Allocator, volume: f64) ![]const u8 {
	return std.fmt.allocPrint(arena, "{d}%", .{@as(i64, @intFromFloat(@round(volume * 100)))});
}

fn appIds(arena: Allocator, node: Node) ![]const []const u8 {
	var list: std.ArrayListUnmanaged([]const u8) = .empty;

	if (node.name.len > 0) try list.append(arena, node.name);
	if (node.app.len > 0) try list.append(arena, node.app);

	if (digitRun(node.name) orelse digitRun(node.app)) |digits| {
		try list.append(arena, try std.fmt.allocPrint(arena, "steam_app_{s}", .{digits}));
	}

	const binary = if (std.mem.lastIndexOfScalar(u8, node.binary, '/')) |at| node.binary[at + 1 ..] else node.binary;
	if (binary.len > 0) try list.append(arena, binary);

	return list.items;
}

fn digitRun(text: []const u8) ?[]const u8 {
	var index: usize = 0;

	while (index < text.len) : (index += 1) {
		if (!std.ascii.isDigit(text[index])) continue;

		const start = index;
		while (index < text.len and std.ascii.isDigit(text[index])) index += 1;

		const end = index;
		if (end - start < 3) continue;
		if (end < text.len and (std.ascii.isAlphanumeric(text[end]) or text[end] == '_')) continue;

		return text[start..end];
	}

	return null;
}

fn sameMetadata(a: Node, b: Node) bool {
	inline for (.{ "name", "app", "description", "binary", "pid", "icon_name" }) |field| {
		if (!std.mem.eql(u8, @field(a, field), @field(b, field))) return false;
	}
	return a.is_stream == b.is_stream;
}

fn sameNodes(a: []const Node, b: []const Node, sink_a: i64, sink_b: i64) bool {
	if (a.len != b.len or sink_a != sink_b) return false;

	for (a, b) |old, new| {
		if (old.id != new.id) return false;
		if (old.mute != new.mute) return false;
		if (old.is_sink != new.is_sink) return false;
		if (@abs(old.volume - new.volume) > 0.0005) return false;
		if (!std.mem.eql(u8, old.state, new.state)) return false;
		if (!sameMetadata(old, new)) return false;
	}

	return true;
}

const dump_nodes = [_]NodeView{
	.{ .id = 52, .state = "suspended", .name = "speakers", .description = "Speakers", .media_class = "Audio/Sink", .volume = 0.5 },
	.{ .id = 54, .state = "suspended", .name = "mic", .description = "Mic", .media_class = "Audio/Source", .device_id = "7", .volume = 1, .mute = 1 },
	.{ .id = 60, .state = "running", .name = "browser", .app = "Browser", .media_class = "Stream/Output/Audio", .volume = 0.4 },
	.{ .id = 68, .state = "running", .name = "player", .app = "Player", .media_class = "Stream/Output/Audio", .pid_app = "1234", .volume = 0.25 },
	.{ .id = 70, .state = "running", .name = "silent", .app = "Silent", .media_class = "Stream/Output/Audio", .volume = 0 },
};

const dump_devices = [_]DeviceView{
	.{ .id = 44, .device_id = "7", .has_routes = 1, .free_input = 0 },
};

const dump_view = SnapshotView{
	.nodes = dump_nodes[0..].ptr,
	.node_count = dump_nodes.len,
	.devices = dump_devices[0..].ptr,
	.device_count = dump_devices.len,
	.default_sink = "{\"name\":\"speakers\"}",
	.default_source = "{\"name\":\"mic\"}",
};

fn testAudio(a: Allocator) Audio {
	return .{
		.allocator = a,
		.io = std.testing.io,
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(a),
		.cards_arena = std.heap.ArenaAllocator.init(a),
	};
}

test "audio snapshots map to the mixer shape" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	var audio = testAudio(arena.allocator());

	try std.testing.expect(audio.applyView(&dump_view));

	try std.testing.expectEqual(@as(usize, 5), audio.nodes.items.len);
	try std.testing.expectEqual(@as(i64, 52), audio.sink);
	try std.testing.expectEqual(@as(i64, 54), audio.source);
	try std.testing.expectEqual(false, audio.has_input);

	const browser = audio.nodes.items[2];
	try std.testing.expectEqual(@as(f64, 0.4), browser.volume);

	const player = audio.nodes.items[3];
	try std.testing.expect(player.is_stream);
	try std.testing.expect(!player.is_sink);
	try std.testing.expectEqualStrings("Player", player.app);
	try std.testing.expectEqualStrings("1234", player.pid);
	try std.testing.expectEqual(@as(f64, 0.25), player.volume);
	try std.testing.expectEqualStrings("running", player.state);

	const mic = audio.nodes.items[1];
	try std.testing.expect(mic.mute);
	try std.testing.expectEqual(@as(f64, 1), mic.volume);

	const silent = audio.nodes.items[4];
	try std.testing.expectEqual(@as(f64, 0), silent.volume);
}

test "sound cards list the profiles that can be used" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const profiles = [_]ProfileView{
		.{ .index = 0, .description = "Off" },
		.{ .index = 1, .description = "HDMI", .unavailable = 1 },
		.{ .index = 2, .description = "Stereo" },
	};
	const devices = [_]DeviceView{
		.{ .id = 7, .media_class = "Video/Device" },
		.{ .id = 51, .media_class = "Audio/Device", .description = "Card", .profiles = profiles[0..].ptr, .profile_count = profiles.len, .active_profile = 2 },
	};
	const view = SnapshotView{ .devices = devices[0..].ptr, .device_count = devices.len };
	var audio = testAudio(a);
	_ = audio.applyView(&view);

	try std.testing.expectEqual(@as(usize, 1), audio.cards.len);
	try std.testing.expectEqual(@as(usize, 2), audio.cards[0].profiles.len);
	try std.testing.expectEqualStrings("Stereo", audio.cards[0].profiles[1].name);
	try std.testing.expect(audio.cards[0].profiles[1].active and !audio.cards[0].profiles[0].active);
}

test "the sound list keeps devices and apps apart" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var audio = testAudio(arena.allocator());
	try std.testing.expect(audio.applyView(&dump_view));
	const a = arena.allocator();
	const outputs = try soundList(a, audio.nodes.items, .output, audio.sink);
	try std.testing.expectEqual(@as(usize, 1), outputs.len);
	try std.testing.expect(outputs[0].default);
	try std.testing.expectEqualStrings("Mic", (try soundList(a, audio.nodes.items, .input, audio.source))[0].name);
	try std.testing.expectEqual(@as(usize, 3), (try soundList(a, audio.nodes.items, .app, 0)).len);
}

const client_nodes = [_]NodeView{
	.{ .id = 91, .state = "running", .name = "stream", .media_class = "Stream/Output/Audio", .description = "stream", .client_id = 90, .volume = 1 },
};

const client_views = [_]ClientView{
	.{ .id = 90, .app = "Clip App", .binary = "clip-bin", .pid_sec = "4321", .icon_name = "clip-icon" },
};

test "a stream fills its app fields from its client" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const view = SnapshotView{
		.nodes = client_nodes[0..].ptr,
		.node_count = client_nodes.len,
		.clients = client_views[0..].ptr,
		.client_count = client_views.len,
	};
	var audio = testAudio(arena.allocator());

	try std.testing.expect(audio.applyView(&view));
	try std.testing.expectEqual(@as(usize, 1), audio.nodes.items.len);

	const node = audio.nodes.items[0];
	try std.testing.expectEqualStrings("Clip App", node.app);
	try std.testing.expectEqualStrings("clip-bin", node.binary);
	try std.testing.expectEqualStrings("4321", node.pid);
	try std.testing.expectEqualStrings("clip-icon", node.icon_name);
}

test "volume text is the percent the mixer draws" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	try std.testing.expectEqualStrings("72%", try percentText(allocator, 0.72));
	try std.testing.expectEqualStrings("100%", try percentText(allocator, 1));
	try std.testing.expectEqualStrings("0%", try percentText(allocator, 0.004));
	try std.testing.expectEqualStrings("150%", try percentText(allocator, 1.5));
}

test "the steam id is the first digit run of three" {
	try std.testing.expectEqualStrings("12345", digitRun("Civilization (12345)").?);
	try std.testing.expectEqualStrings("732", digitRun("game-732").?);
	try std.testing.expect(digitRun("mp3") == null);
	try std.testing.expect(digitRun("x99") == null);
	try std.testing.expect(digitRun("123abc") == null);
	try std.testing.expectEqualStrings("123", digitRun("123 abc").?);
	try std.testing.expectEqualStrings("777", digitRun("a 1 b 777").?);
}

test "render emits the node fields the mixer binds" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var audio = testAudio(allocator);

	audio.sink = 52;
	audio.source = 54;

	try audio.nodes.append(allocator, .{
		.id = 52,
		.name = @constCast("speakers"),
		.app = @constCast("Speakers"),
		.class = @constCast("Audio/Sink"),
		.description = @constCast("Speakers"),
		.volume = 0.72,
		.is_sink = true,
		.state = @constCast("running"),
	});

	try audio.nodes.append(allocator, .{
		.id = 60,
		.name = @constCast("browser"),
		.app = @constCast("Browser 12345"),
		.class = @constCast("Stream/Output/Audio"),
		.description = @constCast("Browser"),
		.binary = @constCast("/usr/lib/browser"),
		.pid = @constCast("1234"),
		.volume = 0.064,
		.mute = true,
		.is_stream = true,
		.state = @constCast("running"),
	});

	try audio.nodes.append(allocator, .{
		.id = 62,
		.name = @constCast("recorder"),
		.app = @constCast("Recorder"),
		.class = @constCast("Stream/Input/Audio"),
		.description = @constCast("Recorder"),
		.volume = 1,
		.is_stream = true,
		.state = @constCast("running"),
	});

	var out: std.Io.Writer.Allocating = .init(allocator);
	defer out.deinit();

	try audio.render(&out.writer);

	const parsed = try json.parse(allocator, out.written());
	const nodes = json.listAt(parsed.value, "nodes");

	try std.testing.expectEqual(@as(usize, 3), nodes.len);
	try std.testing.expect(json.flag(parsed.value, "recording"));

	const sink = nodes[0];
	try std.testing.expectEqualStrings("72%", json.textAt(sink, "volumeText"));
	try std.testing.expect(json.flag(sink, "isDefault"));
	try std.testing.expect(!json.flag(sink, "isStream"));
	try std.testing.expect(!json.flag(sink, "shown"));

	const stream = nodes[1];
	try std.testing.expectEqualStrings("6%", json.textAt(stream, "volumeText"));
	try std.testing.expect(json.flag(stream, "shown"));
	try std.testing.expect(json.flag(stream, "playing"));
	try std.testing.expect(json.flag(stream, "muted"));
	try std.testing.expect(!json.flag(stream, "isDefault"));
	try std.testing.expectEqualStrings("browser", json.textAt(stream, "appId"));

	const ids = json.listAt(stream, "appIds");
	try std.testing.expectEqualStrings("browser", json.text(ids[0]));
	try std.testing.expectEqualStrings("Browser 12345", json.text(ids[1]));
	try std.testing.expectEqualStrings("steam_app_12345", json.text(ids[2]));
	try std.testing.expectEqualStrings("browser", json.text(ids[3]));

	const input = nodes[2];
	try std.testing.expect(!json.flag(input, "shown"));
	try std.testing.expect(json.flag(input, "playing"));

	const sinks = json.listAt(parsed.value, "sinks");
	try std.testing.expectEqual(@as(usize, 1), sinks.len);
	try std.testing.expectEqualStrings("Speakers", json.textAt(sinks[0], "name"));
	try std.testing.expect(json.flag(sinks[0], "default"));
	try std.testing.expect(json.flag(sinks[0], "sink"));

	const streams = json.listAt(parsed.value, "streams");
	try std.testing.expectEqual(@as(usize, 1), streams.len);
	try std.testing.expectEqual(@as(i64, 60), json.integer(streams[0]));

	const order = json.listAt(parsed.value, "order");
	try std.testing.expectEqual(@as(usize, 2), order.len);
	try std.testing.expectEqual(@as(i64, 52), json.integer(order[0]));
	try std.testing.expectEqual(@as(i64, 60), json.integer(order[1]));
}

test "devices come back with the active one first" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var nodes: std.ArrayListUnmanaged(Node) = .empty;

	for ([_]struct { id: i64, sink: bool, stream: bool }{
		.{ .id = 1, .sink = true, .stream = false },
		.{ .id = 2, .sink = true, .stream = false },
		.{ .id = 3, .sink = true, .stream = false },
		.{ .id = 4, .sink = false, .stream = false },
		.{ .id = 5, .sink = true, .stream = true },
	}) |spec| {
		try nodes.append(allocator, .{
			.id = spec.id,
			.description = try std.fmt.allocPrint(allocator, "device {d}", .{spec.id}),
			.is_stream = spec.stream,
			.is_sink = spec.sink,
		});
	}

	const sinks = try deviceList(allocator, nodes.items, true, 3);

	try std.testing.expectEqual(@as(usize, 3), sinks.len);
	try std.testing.expectEqual(@as(i64, 1), sinks[0].id);
	try std.testing.expect(!sinks[0].default);
	try std.testing.expectEqual(@as(i64, 2), sinks[1].id);
	try std.testing.expectEqual(@as(i64, 3), sinks[2].id);
	try std.testing.expect(sinks[2].default);

	const sources = try deviceList(allocator, nodes.items, false, 4);

	try std.testing.expectEqual(@as(usize, 1), sources.len);
	try std.testing.expectEqual(@as(i64, 4), sources[0].id);
	try std.testing.expect(sources[0].default);
}

test "a stream that stops keeps showing until the hold runs out" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var audio = testAudio(allocator);
	audio.hold_ms = 2000;

	var node = Node{
		.id = 7,
		.class = @constCast("Stream/Output/Audio"),
		.volume = 1,
		.is_stream = true,
		.state = @constCast("running"),
	};

	try std.testing.expect(audio.shown(node, 5000));

	node.state = @constCast("suspended");
	node.shown_until = 7000;

	try std.testing.expect(!audio.live(node));
	try std.testing.expect(audio.shown(node, 6999));
	try std.testing.expect(!audio.shown(node, 7000));

	audio.only_playing = false;
	try std.testing.expect(audio.live(node));

	audio.only_playing = true;
	try audio.nodes.append(allocator, node);

	try std.testing.expect(audio.expireHolds());
	try std.testing.expectEqual(@as(i64, 0), audio.nodes.items[0].shown_until);
	try std.testing.expect(!audio.expireHolds());
}

test "volume with id zero targets the default sink and unknown ids fail" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var audio = testAudio(allocator);
	audio.sink = 33;

	try audio.nodes.append(allocator, .{
		.id = 33,
		.class = @constCast("Audio/Sink"),
		.volume = 1,
		.is_sink = true,
		.state = @constCast("running"),
	});

	try std.testing.expectError(error.UnknownNode, audio.setVolume(1, 0.3));
	try std.testing.expectEqual(@as(f64, 1), audio.nodes.items[0].volume);

	try audio.setVolume(0, 0.3);
	try std.testing.expectEqual(@as(f64, 0.3), audio.nodes.items[0].volume);
}

test "stepping a muted sink unmutes it" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var audio = testAudio(allocator);
	audio.sink = 9;

	try audio.nodes.append(allocator, .{
		.id = 9,
		.class = @constCast("Audio/Sink"),
		.volume = 0.25,
		.mute = true,
		.is_sink = true,
		.state = @constCast("running"),
	});

	audio.step(0.5);

	try std.testing.expectEqual(false, audio.nodes.items[0].mute);
	try std.testing.expectEqual(@as(f64, 0.75), audio.nodes.items[0].volume);
}

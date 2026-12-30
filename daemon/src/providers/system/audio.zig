const std = @import("std");
const Settings = @import("../../services/settings.zig").Settings;
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const iconsmod = @import("../../lib/desktop/icons.zig");
const exec = @import("../../lib/sys/exec.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const pending_ms = 600;

const Write = struct {
	id: i64,
	level: f64 = 0,
	mute: bool = false,
	kind: enum { volume, mute },
};

const Node = struct {
	id: i64,
	name: []u8,
	app: []u8,
	class: []u8,
	description: []u8,
	binary: []u8,
	pid: []u8,
	icon_name: []u8 = &.{},
	icon: []u8 = &.{},
	volume: f64,
	mute: bool,
	is_stream: bool,
	is_sink: bool,
	state: []u8,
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

const safety_beats = 60;

pub const Audio = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	resolver: ?*iconsmod.Icons = null,
	mutex: std.Io.Mutex = .init,
	sample_mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	nodes: std.ArrayListUnmanaged(Node) = .empty,
	sink: i64 = 0,
	source: i64 = 0,
	has_input: bool = false,
	watch: std.atomic.Value(bool) = .init(false),
	tick: std.atomic.Value(u64) = .init(0),
	beats: usize = 0,
	dirty: std.atomic.Value(bool) = .init(true),
	publish_wanted: std.atomic.Value(bool) = .init(false),
	write_mutex: std.Io.Mutex = .init,
	writer: looper.Loop = .{ .interval_ms = 0 },
	publisher: looper.Loop = .{ .interval_ms = 0 },
	writes: [16]Write = undefined,
	write_count: usize = 0,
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
		if (json.field(value, "volume")) |target| {
			const id = if (json.field(target, "id") != null) json.integer(json.field(target, "id")) else 0;
			const level = json.numberAt(target, "level");

			self.setVolume(id, level) catch {};
		}
	}

	fn callVolume(self: *Audio, args: json.Value, allocator: Allocator) anyerror![]u8 {
		if (args != .object or json.field(args, "level") == null) return error.Invalid;
		const id = if (json.field(args, "id") != null) json.integer(json.field(args, "id")) else 0;
		const level = json.numberAt(args, "level");
		try self.setVolume(id, level);
		return allocator.dupe(u8, "{}");
	}

	fn callList(self: *Audio, _: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const dump = try self.dumped(a);
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{
			.outputs = try soundList(a, self.nodes.items, .output, self.sink),
			.inputs = try soundList(a, self.nodes.items, .input, self.source),
			.apps = try soundList(a, self.nodes.items, .app, 0),
			.cards = try cardList(a, dump),
		}, .{})});
	}

	fn callProfile(self: *Audio, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const id = json.integer(json.field(args, "id"));
		const profile = json.integer(json.field(args, "profile"));
		const card = for (try cardList(a, try self.dumped(a))) |card| {
			if (card.id == id) break card;
		} else return error.UnknownCard;
		for (card.profiles) |known| {
			if (known.profile == profile) break;
		} else return error.UnknownProfile;
		const result = try exec.run(self.io, a, &.{ "wpctl", "set-profile", try std.fmt.allocPrint(a, "{d}", .{id}), try std.fmt.allocPrint(a, "{d}", .{profile}) });
		if (result.code != 0) return error.ProfileFailed;
		self.dirty.store(true, .monotonic);
		return allocator.dupe(u8, "{\"done\":true}");
	}

	fn dumped(self: *Audio, arena: Allocator) ![]const json.Value {
		const result = try exec.run(self.io, arena, &.{"pw-dump"});
		if (result.code != 0) return error.NoSound;
		if (self.apply(result.out)) self.hub.publish();
		return json.list((try json.parse(arena, result.out)).value);
	}

	fn cmdMute(self: *Audio, value: json.Value) void {
		if (json.field(value, "mute")) |target| {
			const id = json.integer(json.field(target, "id"));
			const muted = json.flag(target, "muted");

			if (id >= 0) self.setMute(id, muted);
		}
	}

	fn cmdDefault(self: *Audio, value: json.Value) void {
		if (json.field(value, "default")) |target| {
			const id = json.integer(json.field(target, "id"));

			if (id > 0) self.setDefault(id);
		}
	}

	fn cmdWatch(self: *Audio, value: json.Value) void {
		if (json.field(value, "watch")) |target| {
			self.setWatch(json.flag(target, "on"));
		}
	}

	fn cmdStep(self: *Audio, value: json.Value) void {
		if (json.field(value, "step")) |target| {
			const delta = switch (target) {
				.integer, .float, .number_string => json.number(target),
				else => json.numberAt(target, "delta"),
			};

			self.step(delta);
		}
	}


	pub fn start(self: *Audio) !void {
		self.sampleSerial();

		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();

		const events = try std.Thread.spawn(.{}, subscribe, .{self});
		events.detach();

		const writer = try std.Thread.spawn(.{}, writeLoop, .{self});
		writer.detach();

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

	fn writeLoop(self: *Audio) void {
		self.writer.runQueue(Audio, self, drainWrites);
	}

	fn drainWrites(self: *Audio) void {
		while (self.takeWrite()) |item| self.runWrite(item);
	}

	fn runWrite(self: *Audio, item: Write) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const id_text = std.fmt.allocPrint(allocator, "{d}", .{item.id}) catch return;

		var argv: std.ArrayList([]const u8) = .empty;

		switch (item.kind) {
			.volume => {
				const text = std.fmt.allocPrint(allocator, "{d}%", .{@as(i64, @intFromFloat(@round(item.level * 100)))}) catch return;

				for ([_][]const u8{ "wpctl", "set-volume", id_text, text }) |arg| argv.append(allocator, arg) catch return;
			},
			.mute => {
				const flag = if (item.mute) "1" else "0";

				for ([_][]const u8{ "wpctl", "set-mute", id_text, flag }) |arg| argv.append(allocator, arg) catch return;
			},
		}

		if (exec.run(self.io, self.allocator, argv.items)) |result| {
			result.deinit(self.allocator);
		} else |_| {}
	}

	fn takeWrite(self: *Audio) ?Write {
		self.write_mutex.lockUncancelable(self.io);
		defer self.write_mutex.unlock(self.io);

		if (self.write_count == 0) return null;

		const item = self.writes[0];

		var index: usize = 1;
		while (index < self.write_count) : (index += 1) {
			self.writes[index - 1] = self.writes[index];
		}

		self.write_count -= 1;

		return item;
	}

	fn queueWrite(self: *Audio, item: Write) void {
		self.write_mutex.lockUncancelable(self.io);

		var index: usize = 0;
		var replaced = false;

		while (index < self.write_count) : (index += 1) {
			if (self.writes[index].id == item.id and self.writes[index].kind == item.kind) {
				self.writes[index] = item;
				replaced = true;
			}
		}

		if (!replaced and self.write_count < self.writes.len) {
			self.writes[self.write_count] = item;
			self.write_count += 1;
		}

		self.write_mutex.unlock(self.io);

		self.writer.wake();
	}

	fn subscribe(self: *Audio) void {
		var runner = looper.Loop{ .interval_ms = 5000 };
		runner.run(Audio, self, followBeat);
	}

	fn followBeat(self: *Audio) looper.Next {
		self.follow();
		return .ok;
	}

	fn follow(self: *Audio) void {
		var child = exec.spawn(self.io, .{
			.argv = &.{ "setpriv", "--pdeathsig", "TERM", "stdbuf", "-oL", "pactl", "subscribe" },
			.stdin = .ignore,
			.stdout = .pipe,
			.stderr = .ignore,
		}) catch return;

		defer child.kill(self.io);

		self.dirty.store(true, .monotonic);

		const fd = child.stdout.?.handle;

		var chunk: [1024]u8 = undefined;
		var line: [256]u8 = undefined;
		var used: usize = 0;

		while (true) {
			var fds = [_]std.posix.pollfd{.{ .fd = fd, .events = std.posix.POLL.IN, .revents = 0 }};

			const ready = std.posix.poll(&fds, 1000) catch break;
			if (ready == 0) continue;

			const count = std.posix.read(fd, &chunk) catch break;
			if (count == 0) break;

			var changed = false;
			for (chunk[0..count]) |byte| {
				if (byte == '\n') {
					changed = changed or streamObject(line[0..used]);
					used = 0;
					continue;
				}

				if (used < line.len) {
					line[used] = byte;
					used += 1;
				}
			}
			if (changed) self.sampleSerial();
		}
	}

	fn loop(self: *Audio) void {
		var runner = looper.Loop{ .interval_ms = 1000 };
		runner.run(Audio, self, beat);
	}

	fn beat(self: *Audio) looper.Next {
		if (self.dirty.swap(false, .monotonic)) self.sampleSerial();
		if (self.beats % safety_beats == 0) self.sampleSerial();
		if (self.expireHolds()) self.hub.publish();

		self.beats +%= 1;
		return .ok;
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

		if (watched and !was) self.sampleSerial();
	}

	fn sampleSerial(self: *Audio) void {
		self.sample_mutex.lockUncancelable(self.io);
		defer self.sample_mutex.unlock(self.io);

		self.sample();
	}

	fn freeNode(self: *Audio, node: Node) void {
		self.allocator.free(node.name);
		self.allocator.free(node.app);
		self.allocator.free(node.class);
		self.allocator.free(node.description);
		self.allocator.free(node.binary);
		self.allocator.free(node.pid);
		self.allocator.free(node.icon_name);
		self.allocator.free(node.icon);
		self.allocator.free(node.state);
	}

	fn pidOf(self: *Audio, props: json.Value, client: ?json.Value) []u8 {
		const sources = [_]?json.Value{ props, client };

		for ([_][]const u8{ "application.process.id", "pipewire.sec.pid" }) |key| {
			for (sources) |maybe| {
				const source = maybe orelse continue;
				const value = json.field(source, key) orelse continue;

				if (value == .string) {
					if (value.string.len > 0) return self.allocator.dupe(u8, value.string) catch &.{};
					continue;
				}

				const pid = json.integer(value);
				if (pid > 0) return std.fmt.allocPrint(self.allocator, "{d}", .{pid}) catch &.{};
			}
		}

		return self.allocator.dupe(u8, "") catch &.{};
	}

	fn sample(self: *Audio) void {
		const result = exec.run(self.io, self.allocator, &.{ "pw-dump" }) catch return;
		defer result.deinit(self.allocator);

		if (self.apply(result.out)) self.hub.publish();
	}

	fn apply(self: *Audio, body: []const u8) bool {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const parsed = json.parse(arena.allocator(), body) catch return false;
		const dump = json.list(parsed.value);

		var sink_name: []const u8 = "";
		var source_name: []const u8 = "";

		for (dump) |entry| {
			if (!std.mem.eql(u8, json.textAt(entry, "type"), "PipeWire:Interface:Metadata")) continue;

			for (json.listAt(entry, "metadata")) |item| {
				const key = json.textAt(item, "key");
				const value = json.field(item, "value") orelse continue;

				if (std.mem.eql(u8, key, "default.audio.sink")) sink_name = json.textAt(value, "name");
				if (std.mem.eql(u8, key, "default.audio.source")) source_name = json.textAt(value, "name");
			}
		}

		var routes: [16]struct { device: []const u8, free: bool } = undefined;
		var route_count: usize = 0;

		for (dump) |entry| {
			if (!std.mem.eql(u8, json.textAt(entry, "type"), "PipeWire:Interface:Device")) continue;
			if (route_count == routes.len) break;

			const info = json.field(entry, "info") orelse continue;
			const params = json.field(info, "params") orelse continue;
			const list = json.field(params, "EnumRoute") orelse continue;

			var free = false;
			for (json.list(list)) |route| {
				if (json.field(route, "available")) |_| {
					if (!std.mem.eql(u8, json.textAt(route, "available"), "no") and
						std.mem.eql(u8, json.textAt(route, "direction"), "Input")) free = true;
				} else free = true;
			}

			const props = json.field(info, "props") orelse continue;

			routes[route_count] = .{ .device = json.textAt(props, "device.id"), .free = free };
			route_count += 1;
		}

		var clients: std.AutoHashMapUnmanaged(i64, json.Value) = .empty;

		for (dump) |entry| {
			if (!std.mem.eql(u8, json.textAt(entry, "type"), "PipeWire:Interface:Client")) continue;

			const info = json.field(entry, "info") orelse continue;
			const props = json.field(info, "props") orelse continue;
			const id = json.integer(json.field(entry, "id"));
			if (id > 0) clients.put(arena.allocator(), id, props) catch {};
		}

		var next: std.ArrayListUnmanaged(Node) = .empty;
		var sink: i64 = 0;
		var source: i64 = 0;
		var has_input = true;
		var sources_seen = false;

		for (dump) |entry| {
			if (!std.mem.eql(u8, json.textAt(entry, "type"), "PipeWire:Interface:Node")) continue;

			const info = json.field(entry, "info") orelse continue;
			const props = json.field(info, "props") orelse continue;

			const class = json.textAt(props, "media.class");
			if (class.len == 0) continue;

			const name = json.textAt(props, "node.name");
			const state = json.textAt(info, "state");

			var volume: f64 = 0;
			var have_volume = false;
			var mute = false;

			if (json.field(info, "params")) |params| {
				if (json.field(params, "Props")) |props_list| {
					if (json.list(props_list).len > 0) {
						const first = json.list(props_list)[0];

						if (json.field(first, "channelVolumes")) |channels| {
							for (json.list(channels)) |channel| volume = @max(volume, json.number(channel));
							volume = std.math.cbrt(volume);
							have_volume = true;
						}

						if (!have_volume) {
							if (json.field(first, "volume")) |value| {
								switch (value) {
									.integer, .float, .number_string => volume = json.number(value),
									.array => {
										for (json.list(value)) |channel| volume = @max(volume, json.number(channel));
									},
									else => {},
								}
							}
						}

						mute = json.flag(first, "mute");
					}
				}
			}

			const client_id = json.integer(json.field(props, "client.id"));
			const client: ?json.Value = if (client_id > 0) clients.get(client_id) else null;

			var app = propText(props, client, "application.name");
			if (app.len == 0) app = json.textAt(props, "node.description");
			if (app.len == 0) app = name;

			var description = json.textAt(props, "node.description");
			if (description.len == 0) description = app;

			const binary = propText(props, client, "application.process.binary");
			const icon_name = propText(props, client, "application.icon_name");

			if (std.mem.eql(u8, name, sink_name)) sink = json.integer(json.field(entry, "id"));
			if (std.mem.eql(u8, name, source_name)) source = json.integer(json.field(entry, "id"));

			if (std.mem.indexOf(u8, class, "Audio/Source") != null) {
				sources_seen = true;

				const device = json.textAt(props, "device.id");
				var free = true;

				for (routes[0..route_count]) |route| {
					if (std.mem.eql(u8, route.device, device)) free = route.free;
				}

				has_input = has_input and free;
			}

			next.append(self.allocator, .{
				.id = json.integer(json.field(entry, "id")),
				.name = self.allocator.dupe(u8, name) catch continue,
				.app = self.allocator.dupe(u8, app) catch continue,
				.class = self.allocator.dupe(u8, class) catch continue,
				.description = self.allocator.dupe(u8, description) catch continue,
				.binary = self.allocator.dupe(u8, binary) catch continue,
				.pid = self.pidOf(props, client),
				.icon_name = self.allocator.dupe(u8, icon_name) catch continue,
				.icon = self.allocator.dupe(u8, "") catch continue,
				.volume = @round(volume * 1000) / 1000,
				.mute = mute,
				.is_stream = std.mem.startsWith(u8, class, "Stream/"),
				.is_sink = std.mem.eql(u8, class, "Audio/Sink"),
				.state = self.allocator.dupe(u8, state) catch continue,
			}) catch continue;
		}

		if (sink == 0) {
			for (next.items) |node| {
				if (node.is_sink) {
					sink = node.id;
					break;
				}
			}
		}

		if (source == 0) {
			for (next.items) |node| {
				if (std.mem.indexOf(u8, node.class, "Audio/Source") != null) {
					source = node.id;
					break;
				}
			}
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
		if (muted) self.queueWrite(.{ .id = id, .mute = false, .kind = .mute });
		self.queueWrite(.{ .id = id, .level = level, .kind = .volume });
	}

	pub fn setVolume(self: *Audio, id: i64, fraction: f64) !void {
		const level = std.math.clamp(fraction, 0, 1);
		const until = std.Io.Clock.real.now(self.io).toMilliseconds() + pending_ms;

		self.mutex.lockUncancelable(self.io);
		var target = id;
		if (id == 0) {
			if (self.sink <= 0) {
				self.mutex.unlock(self.io);
				return error.NoDefaultSink;
			}
			target = self.sink;
		} else if (id < 0) {
			self.mutex.unlock(self.io);
			return error.InvalidNode;
		} else {
			var matched = false;
			for (self.nodes.items) |*node| {
				if (node.id != id) continue;
				matched = true;
			}
			if (!matched) {
				self.mutex.unlock(self.io);
				return error.UnknownNode;
			}
		}
		for (self.nodes.items) |*node| {
			if (node.id != target) continue;
			node.volume = level;
			node.pending = level;
			node.pending_until = until;
		}
		self.mutex.unlock(self.io);

		self.wakePublish();
		self.queueWrite(.{ .id = target, .level = level, .kind = .volume });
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
		self.queueWrite(.{ .id = target, .mute = mute, .kind = .mute });
	}

	pub fn setDefault(self: *Audio, id: i64) void {
		const id_text = std.fmt.allocPrint(self.allocator, "{d}", .{id}) catch return;
		defer self.allocator.free(id_text);

		const result = exec.run(self.io, self.allocator, &.{ "wpctl", "set-default", id_text }) catch return;
		result.deinit(self.allocator);

		self.dirty.store(true, .monotonic);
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

fn propText(props: json.Value, client: ?json.Value, key: []const u8) []const u8 {
	const own = json.textAt(props, key);
	if (own.len > 0) return own;

	const other = client orelse return "";

	return json.textAt(other, key);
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

const Profile = struct { profile: i64, name: []const u8, active: bool };
const Card = struct { id: i64, name: []const u8, profiles: []Profile };

fn cardList(arena: Allocator, dump: []const json.Value) ![]Card {
	var list: std.ArrayListUnmanaged(Card) = .empty;
	for (dump) |entry| {
		if (!std.mem.eql(u8, json.textAt(entry, "type"), "PipeWire:Interface:Device")) continue;
		const info = json.field(entry, "info") orelse continue;
		const props = json.field(info, "props") orelse continue;
		if (!std.mem.eql(u8, json.textAt(props, "media.class"), "Audio/Device")) continue;
		const params = json.field(info, "params") orelse continue;
		const now = json.listAt(params, "Profile");
		const active = if (now.len > 0) json.integer(json.field(now[0], "index")) else -1;
		var profiles: std.ArrayListUnmanaged(Profile) = .empty;
		for (json.listAt(params, "EnumProfile")) |entry_profile| {
			const index = json.integer(json.field(entry_profile, "index"));
			if (index != active and std.mem.eql(u8, json.textAt(entry_profile, "available"), "no")) continue;
			try profiles.append(arena, .{ .profile = index, .name = json.textAt(entry_profile, "description"), .active = index == active });
		}
		try list.append(arena, .{ .id = json.integer(json.field(entry, "id")), .name = json.textAt(props, "device.description"), .profiles = profiles.items });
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
	return std.mem.eql(u8, a.name, b.name) and
		std.mem.eql(u8, a.app, b.app) and
		std.mem.eql(u8, a.description, b.description) and
		std.mem.eql(u8, a.binary, b.binary) and
		std.mem.eql(u8, a.pid, b.pid) and
		std.mem.eql(u8, a.icon_name, b.icon_name) and
		a.is_stream == b.is_stream;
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

fn streamObject(line: []const u8) bool {
	const kinds = [_][]const u8{ "on sink #", "on sink-input #", "on source #", "on source-output #", "on server", "on card #" };

	for (kinds) |kind| {
		if (std.mem.indexOf(u8, line, kind) != null) return true;
	}

	return false;
}

const dump_fixture =
	\\[
	\\ {"id":39,"type":"PipeWire:Interface:Metadata","metadata":[
	\\   {"key":"default.audio.sink","value":{"name":"speakers"}},
	\\   {"key":"default.audio.source","value":{"name":"mic"}}]},
	\\ {"id":44,"type":"PipeWire:Interface:Device","info":{"props":{"device.id":7},"params":{"EnumRoute":[
	\\   {"direction":"Input","available":"no"}]}}},
	\\ {"id":52,"type":"PipeWire:Interface:Node","info":{"state":"suspended","props":{
	\\   "media.class":"Audio/Sink","node.name":"speakers","node.description":"Speakers"},
	\\   "params":{"Props":[{"volume":0.5,"mute":false}]}}},
	\\ {"id":54,"type":"PipeWire:Interface:Node","info":{"state":"suspended","props":{
	\\   "media.class":"Audio/Source","node.name":"mic","node.description":"Mic","device.id":7},
	\\   "params":{"Props":[{"volume":1.0,"mute":true}]}}},
	\\ {"id":60,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{
	\\   "media.class":"Stream/Output/Audio","node.name":"browser","application.name":"Browser"},
	\\   "params":{"Props":[{"volume":1.0,"channelVolumes":[0.064,0.064],"mute":false}]}}},
	\\ {"id":68,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{
	\\   "media.class":"Stream/Output/Audio","node.name":"player","application.name":"Player",
	\\   "application.process.id":1234},"params":{"Props":[{"volume":0.25,"mute":false}]}}},
	\\ {"id":70,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{
	\\   "media.class":"Stream/Output/Audio","node.name":"silent","application.name":"Silent"},
	\\   "params":{"Props":[{"volume":1.0,"channelVolumes":[0.0,0.0],"mute":false}]}}}
	\\]
;

test "pw-dump maps to the mixer shape" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	var audio: Audio = .{
		.allocator = arena.allocator(),
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(std.testing.allocator),
	};

	try std.testing.expect(audio.apply(dump_fixture));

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
	const parsed = try json.parse(a,
		\\[{"id":7,"type":"PipeWire:Interface:Device","info":{"props":{"media.class":"Video/Device"},"params":{}}},
		\\ {"id":51,"type":"PipeWire:Interface:Device","info":{"props":{"media.class":"Audio/Device","device.description":"Card"},"params":{
		\\  "EnumProfile":[{"index":0,"description":"Off","available":"yes"},{"index":1,"description":"HDMI","available":"no"},{"index":2,"description":"Stereo","available":"unknown"}],
		\\  "Profile":[{"index":2}]}}}]
	);
	const cards = try cardList(a, json.list(parsed.value));
	try std.testing.expectEqual(@as(usize, 1), cards.len);
	try std.testing.expectEqual(@as(usize, 2), cards[0].profiles.len);
	try std.testing.expectEqualStrings("Stereo", cards[0].profiles[1].name);
	try std.testing.expect(cards[0].profiles[1].active and !cards[0].profiles[0].active);
}

test "the sound list keeps devices and apps apart" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	var audio: Audio = .{ .allocator = arena.allocator(), .io = std.Io.Threaded.global_single_threaded.io(), .hub = undefined, .scratch = .init(std.testing.allocator) };
	try std.testing.expect(audio.apply(dump_fixture));
	const a = arena.allocator();
	const outputs = try soundList(a, audio.nodes.items, .output, audio.sink);
	try std.testing.expectEqual(@as(usize, 1), outputs.len);
	try std.testing.expect(outputs[0].default);
	try std.testing.expectEqualStrings("Mic", (try soundList(a, audio.nodes.items, .input, audio.source))[0].name);
	try std.testing.expectEqual(@as(usize, 3), (try soundList(a, audio.nodes.items, .app, 0)).len);
}

const client_fixture =
	\\[
	\\ {"id":90,"type":"PipeWire:Interface:Client","info":{"props":{
	\\   "application.name":"Clip App","application.process.binary":"clip-bin",
	\\   "application.icon_name":"clip-icon","pipewire.sec.pid":4321}}},
	\\ {"id":91,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{
	\\   "media.class":"Stream/Output/Audio","node.name":"stream","node.description":"stream",
	\\   "client.id":90},"params":{"Props":[{"volume":1.0,"mute":false}]}}}
	\\]
;

test "a stream fills its app fields from its client" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	var audio: Audio = .{
		.allocator = arena.allocator(),
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(std.testing.allocator),
	};

	try std.testing.expect(audio.apply(client_fixture));
	try std.testing.expectEqual(@as(usize, 1), audio.nodes.items.len);

	const node = audio.nodes.items[0];
	try std.testing.expectEqualStrings("Clip App", node.app);
	try std.testing.expectEqualStrings("clip-bin", node.binary);
	try std.testing.expectEqualStrings("4321", node.pid);
	try std.testing.expectEqualStrings("clip-icon", node.icon_name);
}

test "only audio objects wake the mixer" {
	try std.testing.expect(streamObject("Event 'change' on sink #52"));
	try std.testing.expect(streamObject("Event 'new' on sink-input #118"));
	try std.testing.expect(!streamObject("Event 'change' on client #90"));
	try std.testing.expect(!streamObject("Event 'remove' on module #12"));
	try std.testing.expect(streamObject("Event 'change' on server"));
	try std.testing.expect(streamObject("Event 'change' on card #41"));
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

	var audio: Audio = .{
		.allocator = allocator,
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(allocator),
	};

	audio.sink = 52;
	audio.source = 54;

	try audio.nodes.append(allocator, .{
		.id = 52,
		.name = try allocator.dupe(u8, "speakers"),
		.app = try allocator.dupe(u8, "Speakers"),
		.class = try allocator.dupe(u8, "Audio/Sink"),
		.description = try allocator.dupe(u8, "Speakers"),
		.binary = try allocator.dupe(u8, ""),
		.pid = try allocator.dupe(u8, ""),
		.volume = 0.72,
		.mute = false,
		.is_stream = false,
		.is_sink = true,
		.state = try allocator.dupe(u8, "running"),
	});

	try audio.nodes.append(allocator, .{
		.id = 60,
		.name = try allocator.dupe(u8, "browser"),
		.app = try allocator.dupe(u8, "Browser 12345"),
		.class = try allocator.dupe(u8, "Stream/Output/Audio"),
		.description = try allocator.dupe(u8, "Browser"),
		.binary = try allocator.dupe(u8, "/usr/lib/browser"),
		.pid = try allocator.dupe(u8, "1234"),
		.volume = 0.064,
		.mute = true,
		.is_stream = true,
		.is_sink = false,
		.state = try allocator.dupe(u8, "running"),
	});

	try audio.nodes.append(allocator, .{
		.id = 62,
		.name = try allocator.dupe(u8, "recorder"),
		.app = try allocator.dupe(u8, "Recorder"),
		.class = try allocator.dupe(u8, "Stream/Input/Audio"),
		.description = try allocator.dupe(u8, "Recorder"),
		.binary = try allocator.dupe(u8, ""),
		.pid = try allocator.dupe(u8, ""),
		.volume = 1,
		.mute = false,
		.is_stream = true,
		.is_sink = false,
		.state = try allocator.dupe(u8, "running"),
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
			.name = @constCast("node"),
			.app = @constCast(""),
			.class = @constCast(""),
			.description = try std.fmt.allocPrint(allocator, "device {d}", .{spec.id}),
			.binary = @constCast(""),
			.pid = @constCast(""),
			.volume = 0,
			.mute = false,
			.is_stream = spec.stream,
			.is_sink = spec.sink,
			.state = @constCast(""),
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

	var audio: Audio = .{
		.allocator = allocator,
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.hold_ms = 2000,
	};

	var node = Node{
		.id = 7,
		.name = @constCast("player"),
		.app = @constCast(""),
		.class = @constCast("Stream/Output/Audio"),
		.description = @constCast(""),
		.binary = @constCast(""),
		.pid = @constCast(""),
		.volume = 1,
		.mute = false,
		.is_stream = true,
		.is_sink = false,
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

	var audio: Audio = .{
		.allocator = allocator,
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.sink = 33,
	};

	const node = Node{
		.id = 33,
		.name = @constCast("speaker"),
		.app = @constCast(""),
		.class = @constCast("Audio/Sink"),
		.description = @constCast(""),
		.binary = @constCast(""),
		.pid = @constCast(""),
		.volume = 1,
		.mute = false,
		.is_stream = false,
		.is_sink = true,
		.state = @constCast("running"),
	};

	try audio.nodes.append(allocator, node);

	try std.testing.expectError(error.UnknownNode, audio.setVolume(1, 0.3));
	try std.testing.expectEqual(@as(f64, 1), audio.nodes.items[0].volume);
	try std.testing.expect(audio.takeWrite() == null);

	try audio.setVolume(0, 0.3);
	try std.testing.expectEqual(@as(f64, 0.3), audio.nodes.items[0].volume);
	const volume = audio.takeWrite().?;
	try std.testing.expect(volume.kind == .volume);
	try std.testing.expectEqual(@as(f64, 0.3), volume.level);
	try std.testing.expectEqual(@as(i64, 33), volume.id);
}

test "stepping a muted sink unmutes it" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var audio: Audio = .{
		.allocator = allocator,
		.io = std.Io.Threaded.global_single_threaded.io(),
		.hub = undefined,
		.scratch = std.heap.ArenaAllocator.init(allocator),
		.sink = 9,
	};

	const node = Node{
		.id = 9,
		.name = @constCast("speaker"),
		.app = @constCast(""),
		.class = @constCast("Audio/Sink"),
		.description = @constCast(""),
		.binary = @constCast(""),
		.pid = @constCast(""),
		.volume = 0.25,
		.mute = true,
		.is_stream = false,
		.is_sink = true,
		.state = @constCast("running"),
	};

	try audio.nodes.append(allocator, node);

	audio.step(0.5);

	try std.testing.expectEqual(false, audio.nodes.items[0].mute);
	try std.testing.expectEqual(@as(f64, 0.75), audio.nodes.items[0].volume);

	const mute = audio.takeWrite().?;
	try std.testing.expect(mute.kind == .mute);
	try std.testing.expect(!mute.mute);
	try std.testing.expectEqual(@as(i64, 9), mute.id);

	const volume = audio.takeWrite().?;
	try std.testing.expect(volume.kind == .volume);
	try std.testing.expectEqual(@as(f64, 0.75), volume.level);
	try std.testing.expectEqual(@as(i64, 9), volume.id);

	try std.testing.expect(audio.takeWrite() == null);
}

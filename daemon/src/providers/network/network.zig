const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const Settings = @import("../../services/settings.zig").Settings;
const json = @import("../../lib/text/json.zig");
const views = @import("view.zig");
const proc = @import("../../lib/sys/proc.zig");
const exec = @import("../../lib/sys/exec.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const wifi = @import("radio.zig");
const strmod = @import("../../lib/text/str.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const Hist = struct {
	down: f64,
	up: f64,
};

const history_len = 60;
const speed_seconds_text = "10";
const speed_sample_ms = 200;
const speed_down_url = "https://speed.cloudflare.com/__down";
const speed_down_bytes: u64 = 90_000_000;
const speed_up_url = "https://speed.cloudflare.com/__up";
const speed_up_bytes: u64 = 25_000_000;

const Stage = enum { none, down, up };

pub const Network = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	scratch: std.heap.ArenaAllocator,
	iface: []u8 = &.{},
	kind: []u8 = &.{},
	ssid: []u8 = &.{},
	signal: i64 = 0,
	down: f64 = 0,
	up: f64 = 0,
	connected: bool = false,
	link_speed: i64 = 0,
	peak: f64 = 1,
	history: [history_len]Hist = @splat(.{ .down = 0, .up = 0 }),
	history_count: usize = 0,
	history_start: usize = 0,
	radio: wifi.Radio = undefined,
	ip: []u8 = &.{},
	gateway: []u8 = &.{},
	dns: []u8 = &.{},
	dns_pending: bool = false,
	dns_error: []u8 = &.{},
	cells: usize = 26,
	hold: std.atomic.Value(bool) = .init(false),
	stale: std.atomic.Value(bool) = .init(false),
	speed_stage: Stage = .none,
	speed_live: f64 = 0,
	speed_best: f64 = 0,
	speed_down: f64 = 0,
	speed_up: f64 = 0,
	speed_cancel: std.atomic.Value(bool) = .init(false),
	last_rx: u64 = 0,
	last_tx: u64 = 0,
	last_at: i64 = 0,
	tick: usize = 0,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Network {
		const self = try allocator.create(Network);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.scratch = std.heap.ArenaAllocator.init(allocator),
		};
		self.radio = .{
			.allocator = allocator,
			.io = io,
			.hold = &self.hold,
			.owner = .{ .ctx = self, .changed = radioChanged, .relink = relinkThunk },
		};

		return self;
	}

	pub const commands = [_]catalog.Command(Network){
		.{ .spec = .{ .name = "scan", .summary = "Rescan Wi-Fi networks", .args = &.{catalog.b("scan")}, .safety = .safe }, .run = cmdScan },
		.{ .spec = .{ .name = "connect", .summary = "Connect to a Wi-Fi network", .args = &.{ catalog.s("ssid"), catalog.s("password") }, .safety = .safe }, .run = cmdConnect },
		.{ .spec = .{ .name = "radio", .summary = "Turn the network radio on or off", .args = &.{catalog.b("on")}, .safety = .safe }, .run = cmdRadio },
		.{ .spec = .{ .name = "use", .summary = "Switch to a network adapter kind", .args = &.{catalog.s("kind")}, .safety = .safe }, .run = cmdUse },
		.{ .spec = .{ .name = "dns", .summary = "Show, set or reset DNS servers", .args = &.{ catalog.ev("action", &.{ "show", "set", "reset" }, &.{ "set", "reset" }), catalog.opt(catalog.s("server")) }, .safety = .confirm }, .run = cmdDns },
		.{ .spec = .{ .name = "inject", .summary = "Inject a synthetic network view for testing", .args = &.{ catalog.s("kind"), catalog.s("ssid"), catalog.s("ip"), catalog.i("signal"), catalog.b("connected"), catalog.b("hold") }, .safety = .safe, .hidden = true }, .run = cmdInject },
		.{ .spec = .{ .name = "speed", .summary = "Start a connection speed test", .args = &.{catalog.b("speed")}, .safety = .safe }, .run = cmdSpeed },
		.{ .spec = .{ .name = "speedCancel", .summary = "Cancel the running speed test", .args = &.{catalog.b("speedCancel")}, .safety = .safe }, .run = cmdSpeedCancel },
	};

	pub fn provider(self: *Network) hubmod.Provider {
		return hubmod.Provider.of(Network, "network", self);
	}

	fn cmdScan(self: *Network, value: json.Value) void {
		if (!json.flag(value, "scan")) return;
		self.stale.store(true, .monotonic);
		self.scan(true);
	}

	fn cmdConnect(self: *Network, value: json.Value) void {
		if (json.field(value, "connect")) |target| {
			const ssid = json.textAt(target, "ssid");
			const password = json.textAt(target, "password");

			if (ssid.len > 0) self.radio.connect(ssid, password);
		}
	}

	fn cmdRadio(self: *Network, value: json.Value) void {
		if (json.field(value, "radio")) |target| self.radio.setRadio(json.flag(target, "on"));
	}

	fn cmdUse(self: *Network, value: json.Value) void {
		if (json.field(value, "use")) |target| {
			const kind = json.textAt(target, "kind");

			if (kind.len > 0) self.radio.useKind(kind);
		}
	}

	fn cmdDns(self: *Network, value: json.Value) void {
		if (json.field(value, "dns")) |target| {
			self.dnsCmd(json.textAt(target, "action"), json.textAt(target, "server"));
		}
	}

	fn cmdInject(self: *Network, value: json.Value) void {
		if (json.field(value, "inject")) |target| {
			self.inject(target);
		}
	}

	fn cmdSpeed(self: *Network, value: json.Value) void {
		if (json.flag(value, "speed")) self.speedTest();
	}

	fn cmdSpeedCancel(self: *Network, value: json.Value) void {
		if (json.flag(value, "speedCancel")) self.speedCancel();
	}


	pub fn start(self: *Network) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn loop(self: *Network) void {
		var runner = looper.Loop{ .interval_ms = 1000 };
		runner.run(Network, self, beat);
	}

	fn beat(self: *Network) looper.Next {
		self.sample();

		if (!self.hold.load(.monotonic) and (self.stale.swap(false, .monotonic) or self.tick % self.describeEvery() == 0)) self.describe();

		self.tick += 1;
		return .ok;
	}

	fn describeEvery(self: *Network) usize {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		return if (std.mem.eql(u8, self.kind, "ethernet") and self.connected) 60 else 15;
	}

	fn sample(self: *Network) void {
		if (self.hold.load(.monotonic)) return;

		self.refreshIface();

		const body = proc.readFile(self.io, self.allocator, "/proc/net/dev") catch return;
		defer self.allocator.free(body);

		self.mutex.lockUncancelable(self.io);
		const iface = self.allocator.dupe(u8, self.iface) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(iface);

		const rx = devBytes(body, iface, true);
		const tx = devBytes(body, iface, false);

		const now = std.Io.Clock.real.now(self.io).toMilliseconds();

		self.mutex.lockUncancelable(self.io);
		if (self.hold.load(.monotonic)) {
			self.mutex.unlock(self.io);
			return;
		}

		if (self.last_at > 0 and now > self.last_at) {
			const seconds = @as(f64, @floatFromInt(now - self.last_at)) / 1000.0;
			self.down = if (rx >= self.last_rx) @as(f64, @floatFromInt(rx - self.last_rx)) / seconds else 0;
			self.up = if (tx >= self.last_tx) @as(f64, @floatFromInt(tx - self.last_tx)) / seconds else 0;
		}

		self.last_rx = rx;
		self.last_tx = tx;
		self.last_at = now;

		self.history[self.history_start] = .{ .down = self.down, .up = self.up };
		self.history_start = (self.history_start + 1) % history_len;
		if (self.history_count < history_len) self.history_count += 1;

		self.peak = @max(1, @max(self.down, @max(self.up, self.peak * 0.98)));
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn refreshIface(self: *Network) void {
		const body = proc.readFile(self.io, self.allocator, "/proc/net/route") catch return;
		defer self.allocator.free(body);

		var best_iface: []const u8 = "";
		var best_metric: i64 = std.math.maxInt(i64);

		var lines = std.mem.splitScalar(u8, body, '\n');
		_ = lines.next();

		while (lines.next()) |raw| {
			var fields = std.mem.tokenizeAny(u8, raw, " \t");

			const name = fields.next() orelse continue;
			const dest = fields.next() orelse continue;
			if (!std.mem.eql(u8, dest, "00000000")) continue;

			_ = fields.next() orelse continue;
			_ = fields.next() orelse continue;
			_ = fields.next() orelse continue;
			_ = fields.next() orelse continue;

			const metric_text = fields.next() orelse "0";
			const metric = std.fmt.parseInt(i64, metric_text, 10) catch 0;

			if (metric < best_metric) {
				best_metric = metric;
				best_iface = name;
			}
		}

		if (best_iface.len == 0) {
			self.mutex.lockUncancelable(self.io);
			if (self.iface.len > 0) self.stale.store(true, .monotonic);
			self.setStr(&self.iface, "");
			self.setStr(&self.kind, "");
			self.setStr(&self.ssid, "");
			self.signal = 0;
			self.connected = false;
			self.link_speed = 0;
			self.mutex.unlock(self.io);
			return;
		}

		const wireless_path = std.fmt.allocPrint(self.allocator, "/sys/class/net/{s}/wireless", .{best_iface}) catch return;
		defer self.allocator.free(wireless_path);

		const kind: []const u8 = if (proc.exists(self.io, wireless_path)) "wifi" else "ethernet";

		const state_path = std.fmt.allocPrint(self.allocator, "/sys/class/net/{s}/operstate", .{best_iface}) catch return;
		defer self.allocator.free(state_path);

		const state_body = proc.readFile(self.io, self.allocator, state_path) catch "";
		defer if (state_body.len > 0) self.allocator.free(state_body);

		const up = std.mem.startsWith(u8, state_body, "up");

		const speed_path = std.fmt.allocPrint(self.allocator, "/sys/class/net/{s}/speed", .{best_iface}) catch return;
		defer self.allocator.free(speed_path);

		const speed_body = proc.readFile(self.io, self.allocator, speed_path) catch "";
		defer if (speed_body.len > 0) self.allocator.free(speed_body);

		const speed = std.fmt.parseInt(i64, std.mem.trim(u8, speed_body, " \n\r"), 10) catch 0;

		self.mutex.lockUncancelable(self.io);
		if (!std.mem.eql(u8, self.iface, best_iface) or !std.mem.eql(u8, self.kind, kind)) self.stale.store(true, .monotonic);
		self.setStr(&self.iface, best_iface);
		self.setStr(&self.kind, kind);
		self.connected = up;
		self.link_speed = speed;
		self.mutex.unlock(self.io);
	}

	pub fn describe(self: *Network) void {
		self.readCells();

		self.mutex.lockUncancelable(self.io);
		const iface = self.allocator.dupe(u8, self.iface) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(iface);

		if (iface.len > 0) {
			self.sampleAddresses(iface);
		} else {
			self.mutex.lockUncancelable(self.io);
			self.setStr(&self.ip, "");
			self.setStr(&self.gateway, "");
			self.setStr(&self.dns, "");
			self.mutex.unlock(self.io);
		}

		self.radio.refreshAdapters();
		self.radio.scan(false);
	}

	/// The radio changed: follow the network in use when Wi-Fi carries the link, then publish.
	fn radioChanged(ctx: *anyopaque) void {
		const self: *Network = @ptrCast(@alignCast(ctx));
		self.mutex.lockUncancelable(self.io);
		if (std.mem.eql(u8, self.kind, "wifi") and !self.hold.load(.monotonic)) {
			if (self.radio.inUse(self.allocator)) |hit| {
				defer self.allocator.free(hit.ssid);
				self.setStr(&self.ssid, hit.ssid);
				self.signal = hit.signal;
			} else {
				self.setStr(&self.ssid, "");
				self.signal = 0;
			}
		}
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn relinkThunk(ctx: *anyopaque) void {
		const self: *Network = @ptrCast(@alignCast(ctx));
		self.describe();
	}

	pub fn online(self: *Network) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return self.connected;
	}

	pub fn scan(self: *Network, rescan: bool) void {
		self.radio.scan(rescan);
	}

	fn sampleAddresses(self: *Network, iface: []const u8) void {
		const result = exec.run(self.io, self.allocator, &.{ "nmcli", "-t", "-f", "IP4.ADDRESS,IP4.GATEWAY,IP4.DNS", "device", "show", iface }) catch return;
		defer result.deinit(self.allocator);

		var ip: []const u8 = "";
		var gateway: []const u8 = "";
		var servers: std.ArrayListUnmanaged(u8) = .empty;
		defer servers.deinit(self.allocator);

		var lines = std.mem.splitScalar(u8, result.out, '\n');
		while (lines.next()) |line| {
			if (std.mem.startsWith(u8, line, "IP4.ADDRESS")) ip = afterColon(line);
			if (std.mem.startsWith(u8, line, "IP4.GATEWAY")) gateway = afterColon(line);
			if (std.mem.startsWith(u8, line, "IP4.DNS")) pushServer(self.allocator, &servers, afterColon(line)) catch {};
		}

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.ip, ip);
		self.setStr(&self.gateway, gateway);
		self.setStr(&self.dns, servers.items);
		self.mutex.unlock(self.io);
	}

	fn readDns(self: *Network, iface: []const u8) void {
		const result = exec.run(self.io, self.allocator, &.{ "nmcli", "-g", "IP4.DNS", "device", "show", iface }) catch return;
		defer result.deinit(self.allocator);

		const list = dnsList(self.allocator, result.out) catch return;
		defer self.allocator.free(list);

		self.mutex.lockUncancelable(self.io);
		self.setStr(&self.dns, list);
		self.mutex.unlock(self.io);
	}

	fn readCells(self: *Network) void {
		const cfg = Settings.load(self.io, self.allocator) orelse return;
		defer cfg.deinit();

		const width = cfg.num("networkTooltipWidth", 260);
		const step = @max(1, cfg.num("networkGraphHeight", 40) / 4);
		const limit = cfg.int("networkHistory", history_len);
		const count: i64 = @intFromFloat(@floor(width / step));

		self.mutex.lockUncancelable(self.io);
		self.cells = @intCast(@max(4, @min(count, limit)));
		self.mutex.unlock(self.io);
	}

	pub fn dnsCmd(self: *Network, action: []const u8, raw_server: []const u8) void {
		const server = std.mem.trim(u8, raw_server, " \t\r\n");
		self.mutex.lockUncancelable(self.io);
		const iface = self.allocator.dupe(u8, self.iface) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(iface);

		if (iface.len == 0) {
			self.finishDns("no link");
			return;
		}

		if (std.mem.eql(u8, action, "show")) {
			self.readDns(iface);
			self.hub.publish();
			return;
		}

		const reset = std.mem.eql(u8, action, "reset") or (std.mem.eql(u8, action, "set") and server.len == 0);
		const write = std.mem.eql(u8, action, "set") and server.len > 0;
		if (!reset and !write) return;

		self.setPending(true);
		self.hub.publish();

		var argv: std.ArrayList([]const u8) = .empty;
		defer argv.deinit(self.allocator);

		for ([_][]const u8{
			"nmcli",       "device", "modify", iface,
			"ipv4.dns",    if (reset) "" else server,
			"ipv4.ignore-auto-dns", if (reset) "no" else "yes",
		}) |arg| argv.append(self.allocator, arg) catch return;

		const result = exec.run(self.io, self.allocator, argv.items) catch {
			self.finishDns("nmcli did not run");
			return;
		};
		defer result.deinit(self.allocator);

		const failure = if (result.code == 0) "" else wifi.failureText(&result);

		self.readDns(iface);
		self.finishDns(failure);
	}

	fn setPending(self: *Network, pending: bool) void {
		self.mutex.lockUncancelable(self.io);
		self.dns_pending = pending;
		self.mutex.unlock(self.io);
	}

	fn finishDns(self: *Network, err: []const u8) void {
		const copy = self.allocator.dupe(u8, err);

		self.mutex.lockUncancelable(self.io);
		self.dns_pending = false;

		if (copy) |text| {
			self.allocator.free(self.dns_error);
			self.dns_error = text;
		} else |_| {}

		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn inject(self: *Network, target: json.Value) void {
		self.hold.store(true, .monotonic);

		self.mutex.lockUncancelable(self.io);
		self.seedHistory(json.listAt(target, "history"));
		self.radio.seed(json.listAt(target, "wifi"));

		const kind = json.textAt(target, "kind");
		if (kind.len > 0) self.setStr(&self.kind, kind);

		const ssid = json.textAt(target, "ssid");
		if (ssid.len > 0) self.setStr(&self.ssid, ssid);

		const ip = json.textAt(target, "ip");
		if (ip.len > 0) self.setStr(&self.ip, ip);

		const signal = json.integer(json.field(target, "signal"));
		if (signal > 0) self.signal = signal;

		if (json.field(target, "connected") != null) self.connected = json.flag(target, "connected");

		self.mutex.unlock(self.io);

		self.hold.store(json.flag(target, "hold"), .monotonic);
		self.hub.publish();
	}

	fn seedHistory(self: *Network, items: []const json.Value) void {
		self.history_count = 0;
		self.history_start = 0;

		const first = if (items.len > history_len) items.len - history_len else 0;
		var peak: f64 = 1;

		for (items[first..]) |item| {
			const pair = json.list(item);
			const down = if (pair.len > 0) json.number(pair[0]) else 0;
			const up = if (pair.len > 1) json.number(pair[1]) else 0;

			self.history[self.history_count] = .{ .down = @round(down), .up = @round(up) };
			self.history_count += 1;
			self.down = @round(down);
			self.up = @round(up);
			peak = @max(peak, @max(down, up));
		}

		self.history_start = self.history_count % history_len;
		self.peak = peak;
	}

	pub fn speedTest(self: *Network) void {
		self.mutex.lockUncancelable(self.io);
		const busy = self.speed_stage != .none;
		if (!busy) {
			self.speed_stage = .down;
			self.speed_live = 0;
			self.speed_best = 0;
			self.speed_down = 0;
			self.speed_up = 0;
			self.speed_cancel.store(false, .monotonic);
		}
		self.mutex.unlock(self.io);

		if (busy) return;

		self.hub.publish();

		const thread = std.Thread.spawn(.{}, speedRun, .{self}) catch return;
		thread.detach();
	}

	pub fn speedCancel(self: *Network) void {
		self.speed_cancel.store(true, .monotonic);
	}

	fn speedRun(self: *Network) void {
		const down = self.speedPhase(true);
		self.mutex.lockUncancelable(self.io);
		const cancelled = self.speed_cancel.load(.monotonic);
		self.speed_down = if (cancelled) 0 else down;
		self.speed_stage = if (cancelled) .none else .up;
		self.speed_live = 0;
		self.speed_best = 0;
		self.mutex.unlock(self.io);
		self.hub.publish();

		if (cancelled) return;

		const up = self.speedPhase(false);
		self.mutex.lockUncancelable(self.io);
		if (self.speed_cancel.load(.monotonic)) self.speed_down = 0;
		self.speed_up = if (self.speed_cancel.load(.monotonic)) 0 else up;
		self.speed_stage = .none;
		self.speed_live = 0;
		self.speed_best = 0;
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn speedPhase(self: *Network, download: bool) f64 {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();

		const url = if (download) speed_down_url else speed_up_url;
		const bytes = if (download) speed_down_bytes else speed_up_bytes;

		var argv: std.ArrayList([]const u8) = .empty;

		if (download) {
			const target = std.fmt.allocPrint(allocator, "{s}?bytes={d}", .{ url, bytes }) catch return 0;

			for ([_][]const u8{ "curl", "-s", "-m", speed_seconds_text, "-o", "/dev/null", target }) |arg|
				argv.append(allocator, arg) catch return 0;
		} else {
			const script = std.fmt.allocPrint(allocator, "head -c {d} /dev/zero | curl -s -m {s} -o /dev/null -X POST --data-binary @- '{s}'", .{ bytes, speed_seconds_text, url }) catch return 0;

			for ([_][]const u8{ "sh", "-c", script }) |arg| argv.append(allocator, arg) catch return 0;
		}

		var child = exec.spawn(self.io, .{
			.argv = argv.items,
			.stdin = .ignore,
			.stdout = .ignore,
			.stderr = .ignore,
			.pgid = 0,
		}) catch return 0;

		var stop = std.atomic.Value(bool).init(false);
		const sampler = std.Thread.spawn(.{}, speedSample, .{ self, &stop, download, child.id }) catch {
			if (child.id) |pid| std.posix.kill(-pid, std.posix.SIG.TERM) catch {};
			_ = child.wait(self.io) catch {};
			return 0;
		};

		_ = child.wait(self.io) catch {};

		stop.store(true, .monotonic);
		sampler.join();

		self.mutex.lockUncancelable(self.io);
		const best = self.speed_best;
		self.mutex.unlock(self.io);

		return best;
	}

	fn speedSample(self: *Network, stop: *std.atomic.Value(bool), download: bool, pid: ?std.posix.pid_t) void {
		var prev: u64 = 0;
		var prev_at: i64 = 0;

		while (!stop.load(.monotonic)) {
			if (self.speed_cancel.load(.monotonic)) {
				if (pid) |id| std.posix.kill(-id, std.posix.SIG.TERM) catch {};
				return;
			}

			const bytes = self.counter(download);
			const now = std.Io.Clock.real.now(self.io).toMilliseconds();

			if (prev_at > 0 and now > prev_at and bytes >= prev) {
				const seconds = @as(f64, @floatFromInt(now - prev_at)) / 1000.0;
				const inst = @as(f64, @floatFromInt(bytes - prev)) / seconds;

				if (inst > 0) {
					self.mutex.lockUncancelable(self.io);
					self.speed_live = if (self.speed_live > 0) self.speed_live + (inst - self.speed_live) * 0.15 else inst;
					self.speed_best = @max(self.speed_best, self.speed_live);
					self.mutex.unlock(self.io);

					self.hub.publish();
				}
			}

			prev = bytes;
			prev_at = now;
			sleep.ms(speed_sample_ms);
		}
	}

	fn counter(self: *Network, download: bool) u64 {
		self.mutex.lockUncancelable(self.io);
		const iface = self.allocator.dupe(u8, self.iface) catch {
			self.mutex.unlock(self.io);
			return 0;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(iface);

		const body = proc.readFile(self.io, self.allocator, "/proc/net/dev") catch return 0;
		defer self.allocator.free(body);

		return devBytes(body, iface, download);
	}

	fn devBytes(body: []const u8, iface: []const u8, download: bool) u64 {
		var total: u64 = 0;
		var lines = std.mem.splitScalar(u8, body, '\n');

		while (lines.next()) |raw| {
			const line = std.mem.trim(u8, raw, " \t\r");
			const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;
			const name = std.mem.trim(u8, line[0..colon], " \t");

			if (iface.len > 0 and !std.mem.eql(u8, name, iface)) continue;
			if (iface.len == 0 and (std.mem.eql(u8, name, "lo") or std.mem.startsWith(u8, name, "veth"))) continue;

			var fields = std.mem.tokenizeAny(u8, line[colon + 1 ..], " \t");
			var index: usize = 0;
			const wanted: usize = if (download) 0 else 8;

			while (fields.next()) |field| : (index += 1) {
				if (index == wanted) total += std.fmt.parseInt(u64, field, 10) catch 0;
			}
		}

		return total;
	}

	pub fn setStr(self: *Network, slot: *[]u8, value: []const u8) void {
		strmod.setStr(self.allocator, slot, value) catch {};
	}

	pub fn render(self: *Network, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		_ = self.scratch.reset(.retain_capacity);
		const arena = self.scratch.allocator();

		const down = @round(self.down);
		const up = @round(self.up);
		const speed_down = @round(self.speed_down);
		const speed_up = @round(self.speed_up);
		const speed_live = @round(self.speed_live);
		const speed_best = @round(self.speed_best);
		const testing = self.speed_stage != .none;
		const hero = if (testing) speed_live else speed_down;

		const history = try historyOut(arena, self);
		var scale: f64 = 1;

		for (history) |entry| scale = @max(scale, @max(entry.down, entry.up));

		const radio = try self.radio.view(arena, self.iface);

		const out = views.Out{
			.iface = self.iface,
			.kind = self.kind,
			.connected = self.connected,
			.ssid = self.ssid,
			.signal = self.signal,
			.signalText = try views.signalText(arena, self.signal),
			.bars = views.signalBars(self.signal),
			.down = down,
			.up = up,
			.downText = try views.rateText(arena, down),
			.upText = try views.rateText(arena, up),
			.linkSpeed = self.link_speed,
			.peak = @round(self.peak),
			.history = history,
			.graph = try views.graph(arena, history, scale, self.cells),
			.details = try detailsOut(arena, self),
			.ip = self.ip,
			.gateway = self.gateway,
			.dns = self.dns,
			.dnsPending = self.dns_pending,
			.dnsError = self.dns_error,
			.wifiKnown = radio.known,
			.wifiOther = radio.other,
			.radio = radio.on,
			.hasWifi = radio.has_wifi,
			.adapters = radio.adapters,
			.ethernet = views.adapterOf(radio.adapters, "ethernet"),
			.wifiAdapter = views.adapterOf(radio.adapters, "wifi"),
			.wifiBars = views.barsInUse(&.{ radio.known, radio.other }),
			.wifiPending = radio.pending,
			.wifiError = radio.failure,
			.wifiAsk = radio.ask,
			.speed = .{
				.stage = if (self.speed_stage == .none) "" else @tagName(self.speed_stage),
				.live = speed_live,
				.best = speed_best,
				.down = speed_down,
				.up = speed_up,
				.text = try views.speedText(arena, hero),
				.downText = try views.speedText(arena, speed_down),
				.upText = try views.speedText(arena, speed_up),
				.ceiling = views.speedCeiling(if (testing) speed_best else speed_down),
			},
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

fn historyOut(arena: Allocator, self: *Network) ![]views.HistOut {
	var out: std.ArrayListUnmanaged(views.HistOut) = .empty;
	const start = (self.history_start + history_len - self.history_count) % history_len;

	for (0..self.history_count) |index| {
		const entry = self.history[(start + index) % history_len];
		try out.append(arena, .{ .down = @round(entry.down), .up = @round(entry.up) });
	}

	return out.items;
}

fn detailsOut(arena: Allocator, self: *Network) ![]views.DetailOut {
	var out: std.ArrayListUnmanaged(views.DetailOut) = .empty;

	if (std.mem.eql(u8, self.kind, "wifi"))
		try out.append(arena, .{ .label = "signal", .text = try views.signalText(arena, self.signal), .ink = "up" });

	const link = if (self.connected) (if (self.ip.len > 0) self.ip else self.iface) else "";

	try out.append(arena, .{ .label = "ipv4", .text = link, .ink = "text" });

	return out.items;
}

fn pushServer(allocator: Allocator, list: *std.ArrayListUnmanaged(u8), server: []const u8) !void {
	if (server.len == 0) return;

	if (list.items.len > 0) try list.append(allocator, ' ');

	try list.appendSlice(allocator, server);
}

fn dnsList(allocator: Allocator, body: []const u8) ![]u8 {
	var out: std.ArrayListUnmanaged(u8) = .empty;
	errdefer out.deinit(allocator);

	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |line| {
		var servers = std.mem.splitScalar(u8, line, '|');
		while (servers.next()) |raw| try pushServer(allocator, &out, std.mem.trim(u8, raw, " \t\r"));
	}

	return out.toOwnedSlice(allocator);
}

fn afterColon(line: []const u8) []const u8 {
	const at = std.mem.indexOfScalar(u8, line, ':') orelse return "";
	return std.mem.trim(u8, line[at + 1 ..], " \t\r");
}

test "dns list joins every server nmcli prints" {
	const allocator = std.testing.allocator;

	const one = try dnsList(allocator, "1.1.1.1\n");
	defer allocator.free(one);
	try std.testing.expectEqualStrings("1.1.1.1", one);

	const many = try dnsList(allocator, "1.1.1.1\n1.0.0.1\n\n");
	defer allocator.free(many);
	try std.testing.expectEqualStrings("1.1.1.1 1.0.0.1", many);

	const dhcp = try dnsList(allocator, "75.75.75.75 | 75.75.76.76\n");
	defer allocator.free(dhcp);
	try std.testing.expectEqualStrings("75.75.75.75 75.75.76.76", dhcp);

	const none = try dnsList(allocator, "\n");
	defer allocator.free(none);
	try std.testing.expectEqualStrings("", none);
}

test "dns reads the servers out of the terse device fields" {
	var list: std.ArrayListUnmanaged(u8) = .empty;
	defer list.deinit(std.testing.allocator);

	try pushServer(std.testing.allocator, &list, "9.9.9.9");
	try pushServer(std.testing.allocator, &list, "");
	try pushServer(std.testing.allocator, &list, "149.112.112.112");

	try std.testing.expectEqualStrings("9.9.9.9 149.112.112.112", list.items);
}


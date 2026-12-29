const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const http = @import("../../lib/net/http.zig");
const exec = @import("../../lib/sys/exec.zig");
const clipboard = @import("../../lib/sys/clipboard.zig");
const json = @import("../../lib/text/json.zig");
const paths = @import("../../lib/sys/paths.zig");
const proc = @import("../../lib/sys/proc.zig");
const looper = @import("../../services/loop.zig");
const net = @import("../../services/fetch.zig");
const Settings = @import("../../services/settings.zig").Settings;
const setStr = @import("../../lib/text/str.zig").setStr;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const default_socket = "/var/run/tailscale/tailscaled.sock";
const status_url = "http://local-tailscaled.sock/localapi/v0/status";
const poll_ms: u64 = 5_000;
const max_ms: u64 = 60_000;
const timeout_ms: u64 = 5_000;

const Peer = struct {
	name: []u8,
	ip: []u8,
	online: bool,
	self: bool,
};

const Status = struct {
	state: []const u8 = "off",
	service: []const u8 = "running",
	tailnet: []u8 = &.{},
	name: []u8 = &.{},
	login: []u8 = &.{},
	pic: []u8 = &.{},
	auth: []u8 = &.{},
	peers: std.ArrayListUnmanaged(Peer) = .empty,

	fn deinit(self: *Status, allocator: Allocator) void {
		allocator.free(self.tailnet);
		allocator.free(self.name);
		allocator.free(self.login);
		allocator.free(self.pic);
		allocator.free(self.auth);

		for (self.peers.items) |peer| {
			allocator.free(peer.name);
			allocator.free(peer.ip);
		}

		self.peers.deinit(allocator);
	}
};

const UserOut = struct {
	name: []const u8,
	login: []const u8,
	avatar: []const u8,
};

const Out = struct {
	state: []const u8,
	service: []const u8,
	busy: bool,
	tailnet: []const u8,
	user: UserOut,
	peers: []const Peer,
};

fn stateName(backend: []const u8) []const u8 {
	if (std.mem.eql(u8, backend, "Starting")) return "starting";
	if (std.mem.eql(u8, backend, "Running")) return "running";
	if (std.mem.eql(u8, backend, "NeedsLogin") or std.mem.eql(u8, backend, "NeedsMachineAuth")) return "needsLogin";
	if (std.mem.eql(u8, backend, "Stopped")) return "stopped";
	return "off";
}

fn serviceName(installed: bool, code: u8) []const u8 {
	if (!installed or code == 4) return "missing";
	return "stopped";
}

fn firstIp(addresses: []const json.Value) []const u8 {
	for (addresses) |address| {
		const text = json.text(address);
		if (text.len > 0 and std.mem.indexOfScalar(u8, text, ':') == null) return text;
	}

	return "";
}

fn dnsLabel(name: []const u8) []const u8 {
	return name[0 .. std.mem.indexOfScalar(u8, name, '.') orelse name.len];
}

fn hostOf(node: json.Value) []const u8 {
	const host = json.textAt(node, "HostName");
	return if (host.len > 0) host else dnsLabel(json.textAt(node, "DNSName"));
}

fn userOf(root: json.Value, id: i64) json.Value {
	const users = json.field(root, "User") orelse return json.Value{ .null = {} };
	if (users != .object) return json.Value{ .null = {} };

	var buffer: [24]u8 = undefined;
	const key = std.fmt.bufPrint(&buffer, "{d}", .{id}) catch return json.Value{ .null = {} };

	return users.object.get(key) orelse json.Value{ .null = {} };
}

fn peerLess(_: void, a: Peer, b: Peer) bool {
	if (a.self != b.self) return a.self;
	if (a.online != b.online) return a.online;
	return std.mem.lessThan(u8, a.name, b.name);
}

fn appendNode(allocator: Allocator, out: *std.ArrayListUnmanaged(Peer), node: json.Value, online: bool, self: bool) !void {
	const name = try allocator.dupe(u8, hostOf(node));
	errdefer allocator.free(name);

	const ip = try allocator.dupe(u8, firstIp(json.listAt(node, "TailscaleIPs")));
	errdefer allocator.free(ip);

	try out.append(allocator, .{ .name = name, .ip = ip, .online = online, .self = self });
}

fn appendPeers(allocator: Allocator, out: *std.ArrayListUnmanaged(Peer), root: json.Value) !void {
	const peers = json.field(root, "Peer") orelse return;
	if (peers != .object) return;

	var iterator = peers.object.iterator();
	while (iterator.next()) |entry| {
		const node = entry.value_ptr.*;
		try appendNode(allocator, out, node, json.flag(node, "Online"), false);
	}
}

fn parse(allocator: Allocator, body: []const u8) !Status {
	var out: Status = .{};
	errdefer out.deinit(allocator);

	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();

	const root = (try json.parse(arena.allocator(), body)).value;
	const self_node = json.field(root, "Self") orelse json.Value{ .null = {} };
	const user = userOf(root, json.integer(json.field(self_node, "UserID")));

	out.state = stateName(json.textAt(root, "BackendState"));
	out.tailnet = try allocator.dupe(u8, json.textDeep(root, &.{ "CurrentTailnet", "Name" }));
	out.name = try allocator.dupe(u8, json.textAt(user, "DisplayName"));
	out.login = try allocator.dupe(u8, json.textAt(user, "LoginName"));
	out.pic = try allocator.dupe(u8, json.textAt(user, "ProfilePicURL"));
	out.auth = try allocator.dupe(u8, json.textAt(root, "AuthURL"));

	if (hostOf(self_node).len > 0 or firstIp(json.listAt(self_node, "TailscaleIPs")).len > 0) {
		try appendNode(allocator, &out.peers, self_node, std.mem.eql(u8, out.state, "running"), true);
	}

	try appendPeers(allocator, &out.peers, root);
	sortmod.stable(Peer, out.peers.items, {}, peerLess);

	return out;
}

fn unixGet(client: *http.Client, allocator: Allocator, socket_path: []const u8, url: []const u8) !http.Reply {
	return client.getUnix(allocator, socket_path, url, &.{});
}

fn shouldOpen(url: []const u8, opened: []const u8, explicit: bool) bool {
	return url.len > 0 and (explicit or !std.mem.eql(u8, url, opened));
}

pub const Tailscale = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	http: *http.Client,
	mutex: std.Io.Mutex = .init,
	runner: looper.Loop = .{ .interval_ms = poll_ms, .max_ms = max_ms },
	socket: []u8,
	status: Status = .{},
	avatar: []u8 = &.{},
	avatar_url: []u8 = &.{},
	avatar_tried_ms: i64 = 0,
	opened_auth: []u8 = &.{},
	pending_login: bool = false,
	accept_dns: bool = false,
	busy: bool = false,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub, client: *http.Client) !*Tailscale {
		const self = try allocator.create(Tailscale);
		errdefer allocator.destroy(self);

		const socket = try allocator.dupe(u8, default_socket);
		errdefer allocator.free(socket);

		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.http = client,
			.socket = socket,
		};

		return self;
	}

	pub const commands = [_]catalog.Command(Tailscale){
		.{ .spec = .{ .name = "up", .summary = "Connect Tailscale", .args = &.{catalog.b("up")}, .safety = .safe }, .run = cmdUp },
		.{ .spec = .{ .name = "down", .summary = "Disconnect Tailscale", .args = &.{catalog.b("down")}, .safety = .confirm }, .run = cmdDown },
		.{ .spec = .{ .name = "service", .summary = "Start the tailscaled service", .args = &.{catalog.e("service", &.{"start"})}, .safety = .safe }, .run = cmdService },
		.{ .spec = .{ .name = "login", .summary = "Open Tailscale login", .args = &.{catalog.b("login")}, .safety = .safe }, .run = cmdLogin },
		.{ .spec = .{ .name = "copy", .summary = "Copy Tailscale text to the clipboard", .args = &.{catalog.s("copy")}, .safety = .safe }, .run = cmdCopy },
	};

	pub fn provider(self: *Tailscale) hubmod.Provider {
		return hubmod.Provider.of(Tailscale, "tailscale", self);
	}

	pub fn start(self: *Tailscale) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	fn cmdUp(self: *Tailscale, value: json.Value) void {
		if (json.flag(value, "up")) self.action(.up);
	}

	fn cmdDown(self: *Tailscale, value: json.Value) void {
		if (json.flag(value, "down")) self.action(.down);
	}

	fn cmdService(self: *Tailscale, value: json.Value) void {
		const service = json.textAt(value, "service");
		if (std.mem.eql(u8, service, "start")) self.action(.start);
	}

	fn cmdLogin(self: *Tailscale, value: json.Value) void {
		if (json.flag(value, "login")) self.login();
	}

	fn cmdCopy(self: *Tailscale, value: json.Value) void {
		const text = json.textAt(value, "copy");
		if (text.len > 0) clipboard.copyDetached(self.allocator, self.io, text);
	}

	fn login(self: *Tailscale) void {
		self.mutex.lockUncancelable(self.io);
		const direct = self.status.auth.len > 0;
		if (!direct) self.pending_login = true;
		self.mutex.unlock(self.io);

		if (direct) self.openAuth(true) else self.action(.login);
	}

	fn openAuth(self: *Tailscale, explicit: bool) void {
		self.mutex.lockUncancelable(self.io);
		if (!shouldOpen(self.status.auth, self.opened_auth, explicit)) {
			if (self.status.auth.len > 0) self.pending_login = false;
			self.mutex.unlock(self.io);
			return;
		}

		const target = self.allocator.dupe(u8, self.status.auth) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		defer self.allocator.free(target);

		exec.detach(self.io, &.{ "xdg-open", target }) catch return;

		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.opened_auth, target) catch {};
		self.pending_login = false;
		self.mutex.unlock(self.io);
	}

	fn syncLogin(self: *Tailscale) void {
		self.mutex.lockUncancelable(self.io);
		const needs = std.mem.eql(u8, self.status.state, "needsLogin");
		const pending = self.pending_login;
		if (!needs) self.pending_login = false;
		self.mutex.unlock(self.io);

		if (pending and needs) self.openAuth(false);
	}

	fn clearPendingLogin(self: *Tailscale) void {
		self.mutex.lockUncancelable(self.io);
		self.pending_login = false;
		self.mutex.unlock(self.io);
	}

	fn action(self: *Tailscale, kind: Action) void {
		self.setBusy(true);

		self.mutex.lockUncancelable(self.io);
		const accept_dns = self.accept_dns;
		self.mutex.unlock(self.io);

		const job = self.allocator.create(Job) catch return self.setBusy(false);
		job.* = .{ .owner = self, .kind = kind, .accept_dns = accept_dns };

		const thread = std.Thread.spawn(.{}, actionRun, .{job}) catch {
			self.allocator.destroy(job);
			self.setBusy(false);
			return;
		};
		thread.detach();
	}

	fn setBusy(self: *Tailscale, on: bool) void {
		self.mutex.lockUncancelable(self.io);
		const changed = self.busy != on;
		self.busy = on;
		self.mutex.unlock(self.io);

		if (changed) self.hub.publish();
	}

	fn loop(self: *Tailscale) void {
		self.loadSettings();
		_ = self.poll();
		self.runner.run(Tailscale, self, tick);
	}

	fn tick(self: *Tailscale) looper.Next {
		return self.poll();
	}

	fn poll(self: *Tailscale) looper.Next {
		const reply = net.within(self.io, self.allocator, timeout_ms, unixGet, .{ self.http, self.allocator, self.socket, status_url }) catch {
			self.off(self.classify());
			return .fail;
		};
		defer reply.deinit(self.allocator);

		if (!reply.ok()) {
			self.off(self.classify());
			return .fail;
		}

		var status = parse(self.allocator, reply.body) catch return .fail;
		self.adopt(&status);
		self.syncAvatar();
		self.syncLogin();
		self.hub.publish();

		return .ok;
	}

	fn classify(self: *Tailscale) []const u8 {
		const search = proc.envOr(self.io, self.allocator, "PATH", "/usr/local/bin:/usr/bin");
		const installed = exec.runnable("tailscale", search) and exec.runnable("tailscaled", search);
		if (!installed) return serviceName(false, 0);

		const result = exec.run(self.io, self.allocator, &.{ "systemctl", "is-active", "tailscaled" }) catch return "missing";
		defer result.deinit(self.allocator);

		return serviceName(true, result.code);
	}

	fn off(self: *Tailscale, service: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		self.status.deinit(self.allocator);
		self.status = .{ .service = service };
		self.pending_login = false;
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn adopt(self: *Tailscale, next: *Status) void {
		self.mutex.lockUncancelable(self.io);

		self.status.deinit(self.allocator);
		self.status = next.*;

		self.mutex.unlock(self.io);

		next.* = .{};
	}

	fn syncAvatar(self: *Tailscale) void {
		self.mutex.lockUncancelable(self.io);
		const pic = self.allocator.dupe(u8, self.status.pic) catch null;
		const attempted = std.mem.eql(u8, self.avatar_url, self.status.pic);
		const have = self.avatar.len > 0;
		const waited = Io.Clock.real.now(self.io).toMilliseconds() - self.avatar_tried_ms;
		self.mutex.unlock(self.io);

		const url = pic orelse return;
		defer self.allocator.free(url);

		if (url.len == 0) {
			if (!attempted or have) self.setAvatar("", "");
			return;
		}

		if (!avatarDue(attempted, have, waited)) return;

		const rel = std.fmt.allocPrint(self.allocator, "tailscale/{x:0>16}.png", .{std.hash.Wyhash.hash(0, url)}) catch return;
		defer self.allocator.free(rel);

		const path = paths.cacheFile(self.io, self.allocator, rel);
		defer self.allocator.free(path);

		const found = net.download(self.http, self.allocator, url, path, std.time.ms_per_day, timeout_ms) catch null;
		self.setAvatar(url, found orelse "");
	}

	fn setAvatar(self: *Tailscale, url: []const u8, path: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		setStr(self.allocator, &self.avatar_url, url) catch {};
		setStr(self.allocator, &self.avatar, path) catch {};
		self.avatar_tried_ms = Io.Clock.real.now(self.io).toMilliseconds();
		self.mutex.unlock(self.io);
	}

	fn loadSettings(self: *Tailscale) void {
		const cfg = Settings.load(self.io, self.allocator) orelse return;
		defer cfg.deinit();

		if (cfg.text("tailscaleSocket", self.allocator)) |socket| {
			self.allocator.free(self.socket);
			self.socket = socket;
		}

		self.runner.interval_ms = @intCast(@max(1_000, cfg.int("tailscaleRefreshMs", poll_ms)));
		self.accept_dns = cfg.flag("tailscaleAcceptDns", false);
	}

	pub fn render(self: *Tailscale, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const status = &self.status;
		const out = Out{
			.state = status.state,
			.service = status.service,
			.busy = self.busy,
			.tailnet = status.tailnet,
			.user = .{ .name = status.name, .login = status.login, .avatar = self.avatar },
			.peers = status.peers.items,
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

const Action = enum { up, down, start, login };

const Job = struct {
	owner: *Tailscale,
	kind: Action,
	accept_dns: bool,
};

fn actionRun(job: *Job) void {
	const self = job.owner;
	defer self.allocator.destroy(job);

	const argv: []const []const u8 = switch (job.kind) {
		.up => if (job.accept_dns) &.{ "pkexec", "tailscale", "up" } else &.{ "pkexec", "tailscale", "up", "--accept-dns=false" },
		.down => &.{ "pkexec", "tailscale", "down" },
		.start => &.{ "pkexec", "systemctl", "start", "tailscaled" },
		.login => if (job.accept_dns) &.{ "pkexec", "tailscale", "login" } else &.{ "pkexec", "tailscale", "login", "--accept-dns=false" },
	};

	const result = exec.run(self.io, self.allocator, argv) catch {
		if (job.kind == .login) self.clearPendingLogin();
		self.runner.wake();
		self.setBusy(false);
		return;
	};
	defer result.deinit(self.allocator);

	if (job.kind == .login and result.code != 0) self.clearPendingLogin();

	self.runner.wake();
	self.setBusy(false);
}

fn avatarDue(attempted: bool, have: bool, waited_ms: i64) bool {
	if (!attempted) return true;
	if (have) return false;
	return waited_ms >= @as(i64, @intCast(max_ms));
}

const recorded =
	\\{
	\\  "Version": "1.78.1",
	\\  "TUN": true,
	\\  "BackendState": "Running",
	\\  "AuthURL": "",
	\\  "TailscaleUp": true,
	\\  "Self": {
	\\    "ID": "n1234",
	\\    "HostName": "yudae",
	\\    "DNSName": "yudae.tailnet-abc.ts.net.",
	\\    "UserID": 812345678,
	\\    "TailscaleIPs": ["100.101.102.103", "fd7a:115c:a1e0::1"],
	\\    "Online": true,
	\\    "ExitNode": false
	\\  },
	\\  "Health": [],
	\\  "MagicDNSSuffix": "tailnet-abc.ts.net",
	\\  "CurrentTailnet": {
	\\    "Name": "example.com",
	\\    "MagicDNSSuffix": "tailnet-abc.ts.net",
	\\    "MagicDNSEnabled": true
	\\  },
	\\  "Peer": {
	\\    "nodekey:aaa": {
	\\      "ID": "n2345",
	\\      "HostName": "phone",
	\\      "DNSName": "phone.tailnet-abc.ts.net.",
	\\      "UserID": 812345678,
	\\      "TailscaleIPs": ["100.101.102.104", "fd7a:115c:a1e0::2"],
	\\      "Online": true,
	\\      "ExitNode": false
	\\    },
	\\    "nodekey:bbb": {
	\\      "ID": "n3456",
	\\      "HostName": "",
	\\      "DNSName": "laptop.tailnet-abc.ts.net.",
	\\      "UserID": 812345678,
	\\      "TailscaleIPs": ["fd7a:115c:a1e0::3", "100.101.102.105"],
	\\      "Online": false
	\\    },
	\\    "nodekey:ccc": {
	\\      "ID": "n4567",
	\\      "HostName": "alpha",
	\\      "DNSName": "alpha.tailnet-abc.ts.net.",
	\\      "UserID": 812345678,
	\\      "TailscaleIPs": ["100.101.102.106"],
	\\      "Online": true
	\\    },
	\\    "nodekey:ddd": {
	\\      "ID": "n5678",
	\\      "HostName": "beta",
	\\      "DNSName": "beta.tailnet-abc.ts.net.",
	\\      "UserID": 812345678,
	\\      "TailscaleIPs": ["100.101.102.107"],
	\\      "Online": false
	\\    }
	\\  },
	\\  "User": {
	\\    "812345678": {
	\\      "ID": 812345678,
	\\      "LoginName": "user@example.com",
	\\      "DisplayName": "User",
	\\      "ProfilePicURL": "https://example.com/avatar.png",
	\\      "Roles": []
	\\    }
	\\  }
	\\}
;

const needs_login =
	\\{"BackendState":"NeedsLogin","AuthURL":"https://login.tailscale.com/a/fixture","Self":{"HostName":"yudae","DNSName":"yudae.tailnet-abc.ts.net.","UserID":23,"TailscaleIPs":["fd7a:115c:a1e0::1"]},"CurrentTailnet":{"Name":"example.com"},"Peer":null,"User":null}
;

test "status maps state, tailnet, user and sorted peers" {
	var status = try parse(std.testing.allocator, recorded);
	defer status.deinit(std.testing.allocator);

	try std.testing.expectEqualStrings("running", status.state);
	try std.testing.expectEqualStrings("running", status.service);
	try std.testing.expectEqualStrings("example.com", status.tailnet);
	try std.testing.expectEqualStrings("User", status.name);
	try std.testing.expectEqualStrings("user@example.com", status.login);
	try std.testing.expectEqualStrings("https://example.com/avatar.png", status.pic);
	try std.testing.expectEqualStrings("", status.auth);

	try std.testing.expectEqual(@as(usize, 5), status.peers.items.len);

	try std.testing.expectEqualStrings("yudae", status.peers.items[0].name);
	try std.testing.expectEqualStrings("100.101.102.103", status.peers.items[0].ip);
	try std.testing.expect(status.peers.items[0].online);
	try std.testing.expect(status.peers.items[0].self);

	try std.testing.expectEqualStrings("alpha", status.peers.items[1].name);
	try std.testing.expectEqualStrings("100.101.102.106", status.peers.items[1].ip);
	try std.testing.expect(status.peers.items[1].online);
	try std.testing.expect(!status.peers.items[1].self);

	try std.testing.expectEqualStrings("phone", status.peers.items[2].name);
	try std.testing.expectEqualStrings("100.101.102.104", status.peers.items[2].ip);
	try std.testing.expect(status.peers.items[2].online);

	try std.testing.expectEqualStrings("beta", status.peers.items[3].name);
	try std.testing.expect(!status.peers.items[3].online);

	try std.testing.expectEqualStrings("laptop", status.peers.items[4].name);
	try std.testing.expectEqualStrings("100.101.102.105", status.peers.items[4].ip);
	try std.testing.expect(!status.peers.items[4].online);
}

test "needsLogin keeps the own device and an empty body has no peers" {
	var login = try parse(std.testing.allocator, needs_login);
	defer login.deinit(std.testing.allocator);

	try std.testing.expectEqualStrings("needsLogin", login.state);
	try std.testing.expectEqualStrings("https://login.tailscale.com/a/fixture", login.auth);
	try std.testing.expectEqualStrings("", login.name);
	try std.testing.expectEqualStrings("", login.login);
	try std.testing.expectEqual(@as(usize, 1), login.peers.items.len);
	try std.testing.expectEqualStrings("yudae", login.peers.items[0].name);
	try std.testing.expectEqualStrings("", login.peers.items[0].ip);
	try std.testing.expect(!login.peers.items[0].online);
	try std.testing.expect(login.peers.items[0].self);

	var empty = try parse(std.testing.allocator, "{}");
	defer empty.deinit(std.testing.allocator);

	try std.testing.expectEqualStrings("off", empty.state);
	try std.testing.expectEqual(@as(usize, 0), empty.peers.items.len);
}

test "an explicit auth url always opens and a poll opens each url once" {
	try std.testing.expect(!shouldOpen("", "", true));
	try std.testing.expect(!shouldOpen("", "", false));
	try std.testing.expect(shouldOpen("https://login.tailscale.com/a/one", "", true));
	try std.testing.expect(shouldOpen("https://login.tailscale.com/a/one", "https://login.tailscale.com/a/one", true));
	try std.testing.expect(shouldOpen("https://login.tailscale.com/a/one", "", false));
	try std.testing.expect(!shouldOpen("https://login.tailscale.com/a/one", "https://login.tailscale.com/a/one", false));
	try std.testing.expect(shouldOpen("https://login.tailscale.com/a/two", "https://login.tailscale.com/a/one", false));
}

test "a missing install or unit reads missing and a present unit reads stopped" {
	try std.testing.expectEqualStrings("missing", serviceName(false, 0));
	try std.testing.expectEqualStrings("missing", serviceName(false, 3));
	try std.testing.expectEqualStrings("missing", serviceName(true, 4));
	try std.testing.expectEqualStrings("stopped", serviceName(true, 0));
	try std.testing.expectEqualStrings("stopped", serviceName(true, 3));
}

test "the snapshot carries the documented keys" {
	const peers = [_]Peer{.{ .name = @constCast("yudae"), .ip = @constCast("100.101.102.103"), .online = true, .self = true }};
	const out = Out{
		.state = "off",
		.service = "stopped",
		.busy = false,
		.tailnet = "",
		.user = .{ .name = "", .login = "", .avatar = "" },
		.peers = &peers,
	};

	var buffer: [256]u8 = undefined;
	var writer: std.Io.Writer = .fixed(&buffer);
	try writer.print("{f}", .{std.json.fmt(out, .{})});

	try std.testing.expectEqualStrings(
		"{\"state\":\"off\",\"service\":\"stopped\",\"busy\":false,\"tailnet\":\"\",\"user\":{\"name\":\"\",\"login\":\"\",\"avatar\":\"\"},\"peers\":[{\"name\":\"yudae\",\"ip\":\"100.101.102.103\",\"online\":true,\"self\":true}]}",
		writer.buffered(),
	);
}

test "the avatar is fetched at first sight, kept once cached, and retried after a failure" {
	try std.testing.expect(avatarDue(false, false, 0));
	try std.testing.expect(avatarDue(false, true, 0));
	try std.testing.expect(!avatarDue(true, true, 60_000));
	try std.testing.expect(!avatarDue(true, false, @intCast(max_ms - 1)));
	try std.testing.expect(avatarDue(true, false, @intCast(max_ms)));
}

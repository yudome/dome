const std = @import("std");
const recording = @import("recording.zig");
const access = @import("access.zig");
const scenario = @import("scenario.zig");
const guest = @import("guest.zig");
const bootmod = @import("boot.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const proc = @import("../../lib/sys/proc.zig");
const xdg = @import("../../lib/sys/paths.zig");
const json = @import("../../lib/text/json.zig");
const fmt = @import("../../lib/text/fmt.zig");
const strmod = @import("../../lib/text/str.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const exec = @import("../../lib/sys/exec.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const qmp = @import("qmp.zig");
const vsock = @import("vsock.zig");
const qemu = @import("qemu.zig");
const vmhost = @import("../../lib/sys/vmhost.zig");
const audio = @import("audio.zig");
const inotify = @import("../../lib/sys/watch.zig");
const images = @import("images.zig");
const budget = @import("budget.zig");
const keys = @import("../../lib/input/keys.zig");
const stepsmod = @import("../../lib/input/steps.zig");
const inputmod = @import("../../services/input.zig");
const meta = @import("meta.zig");
const cgroup = @import("cgroup.zig");
const sandbox = @import("sandbox.zig");
const sleep_watch = @import("../../lib/sys/sleep_watch.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;

const tiers = @import("tier.zig");
const Sidecar = bootmod.Sidecar;
const kill = bootmod.kill;
const waitFile = bootmod.waitFile;
const Tier = tiers.Tier;
const idleDestroy = tiers.idleDestroy;

const Vm = struct {
	name: []u8,
	dir: []u8,
	disk: []u8,
	agent: []u8,
	controller: []const u8 = "agent",
	takeovers: u64 = 0,
	harness: []u8,
	session: []u8,
	session_title: []u8 = &.{},
	repo: []u8 = &.{},
	agent_since_ms: i64 = 0,
	last_call_ms: i64 = 0,
	thumb: bool = false,
	thumb_ms: i64 = 0,
	cid: u32,
	key: ?vsock.Key = null,
	cores: u32,
	mem_mb: u32,
	gl: bool,
	shrunk: bool = false,
	sandbox: bool = false,
	net_policy: []const u8 = "open",
	repo_share: bool = true,
	shares: []access.Share = &.{},
	share_procs: []Sidecar = &.{},
	socket: []u8 = &.{},
	init_pid: i32 = 0,
	tier: Tier = .off,
	pid: i32 = 0,
	qmp: ?*qmp.Qmp = null,
	qemu_child: ?std.process.Child = null,
	net: Sidecar = .{ .group = true },
	vfs: Sidecar = .{},
	wall: Sidecar = .{},
	state: Sidecar = .{},
	audio: Sidecar = .{ .group = true },
	cgroup: ?cgroup.Cgroup = null,
	created_ms: i64,
	used_ms: i64,
	saved_used_ms: i64 = 0,
	destroy_ms: i64 = 0,
	cpu_ticks: u64 = 0,
	cpu_ms: i64 = 0,
	cpu_pct: f64 = 0,
	rss_kb: u64 = 0,

	const Spec = struct {
		name: []const u8,
		dir: []u8,
		disk: []u8,
		agent: []const u8,
		harness: []const u8 = "",
		session: []const u8 = "",
		cid: u32,
		cores: u32,
		mem_mb: u32,
		gl: bool = false,
		sandbox: bool = false,
		net_policy: []const u8 = "open",
		repo_share: bool = true,
		shares: []access.Share = &.{},
		socket: []u8 = &.{},
		destroy_ms: i64,
	};

	fn init(allocator: Allocator, io: Io, spec: Spec) !Vm {
		const name = try allocator.dupe(u8, spec.name);
		errdefer allocator.free(name);
		const agent = try allocator.dupe(u8, spec.agent);
		errdefer allocator.free(agent);
		const harness = try allocator.dupe(u8, spec.harness);
		errdefer allocator.free(harness);
		const session = try allocator.dupe(u8, spec.session);
		const net_policy = try allocator.dupe(u8, spec.net_policy);

		return .{
			.name = name,
			.dir = spec.dir,
			.disk = spec.disk,
			.agent = agent,
			.harness = harness,
			.session = session,
			.cid = spec.cid,
			.cores = spec.cores,
			.mem_mb = spec.mem_mb,
			.gl = spec.gl,
			.sandbox = spec.sandbox,
			.net_policy = net_policy,
			.repo_share = spec.repo_share,
			.shares = spec.shares,
			.socket = spec.socket,
			.created_ms = fmt.nowMs(io),
			.used_ms = fmt.nowMs(io),
			.destroy_ms = spec.destroy_ms,
		};
	}
};


fn sharedDir(io: Io, allocator: Allocator, dir: []const u8) ![]u8 {
	const real = std.Io.Dir.cwd().realPathFileAlloc(io, dir, allocator) catch return allocator.dupe(u8, dir);
	defer allocator.free(real);
	return allocator.dupe(u8, real);
}

test "a shared folder behind a symlink resolves" {
	const io = std.testing.io;
	const a = std.testing.allocator;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	try tmp.dir.createDirPath(io, "real");
	try tmp.dir.symLink(io, "real", "link", .{});
	const root = try tmp.dir.realPathFileAlloc(io, ".", a);
	defer a.free(root);
	const link = try std.fs.path.join(a, &.{ root, "link" });
	defer a.free(link);
	const real = try sharedDir(io, a, link);
	defer a.free(real);
	try std.testing.expect(std.mem.endsWith(u8, real, "/real"));
}

fn firstCid(uid: u32) u32 {
	return (uid % 4000) * 1_000_000 + 3;
}

fn keyPath(allocator: Allocator, dir: []const u8) ![]u8 {
	return std.fs.path.join(allocator, &.{ dir, "key" });
}

fn newKey(io: Io, path: []const u8) !vsock.Key {
	var raw: [16]u8 = undefined;
	io.random(&raw);
	const key = std.fmt.bytesToHex(raw, .lower);
	std.Io.Dir.cwd().deleteFile(io, path) catch {};
	var file = try std.Io.Dir.cwd().createFile(io, path, .{ .exclusive = true, .permissions = @enumFromInt(0o600) });
	defer file.close(io);
	try file.writeStreamingAll(io, &key);
	return key;
}

fn readKey(io: Io, allocator: Allocator, dir: []const u8) ?vsock.Key {
	const path = keyPath(allocator, dir) catch return null;
	defer allocator.free(path);
	const body = proc.readFile(io, allocator, path) catch return null;
	defer allocator.free(body);
	return if (body.len == 32) body[0..32].* else null;
}

test "a VM key is private and survives a daemon restart" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const dir = try tmp.dir.realPathFileAlloc(io, ".", std.testing.allocator);
	defer std.testing.allocator.free(dir);
	const path = try keyPath(std.testing.allocator, dir);
	defer std.testing.allocator.free(path);
	try std.testing.expect(readKey(io, std.testing.allocator, dir) == null);
	const key = try newKey(io, path);
	try std.testing.expectEqual(key, readKey(io, std.testing.allocator, dir).?);
	try std.testing.expectEqual(@as(u32, 0o600), @intFromEnum((try tmp.dir.statFile(io, "key", .{})).permissions) & 0o777);
	try std.testing.expect(firstCid(1000) != firstCid(1001));
}

fn copyShares(a: Allocator, list: []const access.Share) ![]access.Share {
	const out = try a.alloc(access.Share, list.len);
	for (out, list) |*dst, src| dst.* = .{
		.host = try a.dupe(u8, src.host),
		.guest = try a.dupe(u8, src.guest),
		.rw = src.rw,
	};
	return out;
}

fn backendOf(vm: *const Vm) []const u8 {
	return if (vm.sandbox) "sandbox" else "gl";
}

fn writeVm(writer: *Writer, vm: *const Vm, now: i64) !void {
	try writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(vm.name, .{}, writer);
	try writer.writeAll(",\"tier\":");
	try std.json.Stringify.encodeJsonString(@tagName(vm.tier), .{}, writer);
	try writer.print(",\"cid\":{d},\"pid\":{d},\"cores\":{d},\"memMb\":{d},\"gl\":{s},\"backend\":\"{s}\",\"cpu\":{d:.1},\"rssKb\":{d},\"agent\":", .{
		vm.cid,
		vm.pid,
		vm.cores,
		vm.mem_mb,
		if (vm.gl) "true" else "false",
		backendOf(vm),
		vm.cpu_pct,
		vm.rss_kb,
	});
	try std.json.Stringify.encodeJsonString(vm.agent, .{}, writer);
	try writer.writeAll(",\"controller\":");
	try std.json.Stringify.encodeJsonString(vm.controller, .{}, writer);
	try writer.writeAll(",\"harness\":");
	try std.json.Stringify.encodeJsonString(vm.harness, .{}, writer);
	try writer.writeAll(",\"session\":");
	try std.json.Stringify.encodeJsonString(vm.session, .{}, writer);
	try writer.writeAll(",\"sessionTitle\":");
	try std.json.Stringify.encodeJsonString(vm.session_title, .{}, writer);
	try writer.print(",\"agentSinceMs\":{d},\"lastCallMs\":{d},\"thumb\":{s},\"thumbAt\":{d},\"lastUsed\":{d},\"upMs\":{d}}}", .{ vm.agent_since_ms, vm.last_call_ms, if (vm.thumb) "true" else "false", vm.thumb_ms, vm.used_ms, now - vm.created_ms });
}

pub const Vms = struct {
	allocator: Allocator,
	io: Io,
	hub: *hubmod.Hub,
	mutex: std.Io.Mutex = .init,
	op: std.Io.Mutex = .init,
	list: std.ArrayList(*Vm) = .empty,
	selected: []u8 = &.{},
	audio_since_ms: i64 = 0,
	titles: ?Titles = null,
	notifications: ?Notify = null,
	limit: budget.Budget,
	slept: std.ArrayList([]u8) = .empty,
	sleep_watch: SleepWatch = undefined,

	const SleepWatch = sleep_watch.Watch(Vms);

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub) !*Vms {
		const self = try allocator.create(Vms);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
			.limit = budget.detect(io, allocator, 0),
		};

		self.recover();
		_ = audio.passthrough(io, allocator, false);

		const thread = try std.Thread.spawn(.{}, background, .{self});
		thread.detach();
		self.sleep_watch = .{ .context = self, .before = hostSleep, .after = hostWake };
		const sleeper = try std.Thread.spawn(.{}, SleepWatch.run, .{&self.sleep_watch});
		sleeper.detach();

		return self;
	}

	pub const Titles = struct {
		ctx: *anyopaque,
		run: *const fn (ctx: *anyopaque, allocator: Allocator, session: []const u8) anyerror![]u8,
	};

	pub fn attachTitles(self: *Vms, titles: Titles) void {
		self.titles = titles;
	}

	pub const Notify = struct {
		ctx: *anyopaque,
		run: *const fn (ctx: *anyopaque, kind: []const u8, app: []const u8, summary: []const u8, body: []const u8, timeout: i32) void,
	};

	pub fn attachNotifications(self: *Vms, notes: Notify) void {
		self.notifications = notes;
	}

	fn notify(self: *Vms, kind: []const u8, app: []const u8, summary: []const u8, body: []const u8) void {
		const notes = self.notifications orelse return;
		notes.run(notes.ctx, kind, app, summary, body, -1);
	}

	pub const Info = struct {
		name: []const u8,
		tier: Tier,
		mem_mb: u32,
		cores: u32,
		gl: bool,
	};

	pub fn info(self: *Vms, allocator: Allocator) ![]Info {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		var out: std.ArrayList(Info) = .empty;

		for (self.list.items) |vm| {
			try out.append(allocator, .{
				.name = try allocator.dupe(u8, vm.name),
				.tier = vm.tier,
				.mem_mb = vm.mem_mb,
				.cores = vm.cores,
				.gl = vm.gl,
			});
		}

		return out.toOwnedSlice(allocator);
	}

	pub fn provider(self: *Vms) hubmod.Provider {
		return hubmod.Provider.of(Vms, "vms", self);
	}


	pub fn render(self: *Vms, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const now = fmt.nowMs(self.io);
		var used_mem: u64 = 0;
		var used_cores: u64 = 0;
		var gl_count: u32 = 0;

		for (self.list.items) |vm| {
			if (vm.tier == .off) continue;

			if (vm.gl) gl_count += 1;

			if (vm.pid > 0 and vm.tier != .off) {
				const sample = self.sampleOf(vm);

				if (vm.cpu_ms > 0 and now > vm.cpu_ms) {
					const delta = sample.cpu_ticks -| vm.cpu_ticks;
					vm.cpu_pct = @as(f64, @floatFromInt(delta)) / @as(f64, @floatFromInt(now - vm.cpu_ms)) * 100.0;
				}

				vm.cpu_ticks = sample.cpu_ticks;
				vm.cpu_ms = now;
				vm.rss_kb = sample.rss_kb;
			}

			const held = budget.held(.{ .mem_mb = vm.mem_mb, .cores = vm.cores }, vm.tier == .parked, vm.rss_kb);
			used_mem += held.mem_mb;
			used_cores += held.cores;
		}

		try writer.print("{{\"budget\":{{\"memMb\":{d},\"cores\":{d},\"usedMemMb\":{d},\"usedCores\":{d},\"gl\":{d},\"maxGl\":{d}}},\"selected\":", .{
			self.limit.mem_mb,
			self.limit.cores,
			used_mem,
			used_cores,
			gl_count,
			@max(self.limit.cores / 2, 1),
		});
		try std.json.Stringify.encodeJsonString(self.selected, .{}, writer);
		try writer.writeAll(",\"list\":[");

		for (self.list.items, 0..) |vm, index| {
			if (index > 0) try writer.writeAll(",");
			try writeVm(writer, vm, now);
		}

		try writer.writeAll("]}");
	}

	const Verb = struct {
		spec: catalog.Spec,
		method: []const u8,
		wake: bool,
	};

	const verbs = [_]Verb{
		.{ .spec = .{ .name = "create", .summary = "Create and start a VM", .args = &.{ catalog.s("name"), catalog.s("from"), catalog.s("session"), catalog.s("backend"), catalog.s("agent"), catalog.s("harness"), catalog.i("mem"), catalog.i("cores"), catalog.b("gl"), catalog.s("net") }, .safety = .safe }, .method = "createVm", .wake = false },
		.{ .spec = .{ .name = "start", .summary = "Boot a stopped VM", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "startVm", .wake = false },
		.{ .spec = .{ .name = "list", .summary = "List VMs and budget", .args = &.{}, .safety = .safe, .reads = true }, .method = "listCall", .wake = false },
		.{ .spec = .{ .name = "doctor", .summary = "Report GPU and VM backend health", .args = &.{}, .safety = .safe, .reads = true }, .method = "doctorCall", .wake = false },
		.{ .spec = .{ .name = "destroy", .summary = "Destroy a VM and delete its files", .args = &.{catalog.s("name")}, .safety = .confirm }, .method = "destroyVm", .wake = false },
		.{ .spec = .{ .name = "stop", .summary = "Shut down a VM", .args = &.{catalog.s("name")}, .safety = .confirm }, .method = "stopVm", .wake = false },
		.{ .spec = .{ .name = "sleep", .summary = "Put a VM to sleep", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "sleepVm", .wake = false },
		.{ .spec = .{ .name = "park", .summary = "Park a VM", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "parkVm", .wake = false },
		.{ .spec = .{ .name = "wake", .summary = "Wake a sleeping VM", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "wakeVm", .wake = true },
		.{ .spec = .{ .name = "exec", .summary = "Run a command inside the VM", .args = &.{ catalog.s("name"), catalog.s("cmd"), catalog.a("argv") }, .safety = .confirm }, .method = "execVm", .wake = true },
		.{ .spec = .{ .name = "state", .summary = "Read the guest state", .args = &.{catalog.s("name")}, .safety = .safe, .reads = true }, .method = "stateVm", .wake = true },
		.{ .spec = .{ .name = "screenshot", .summary = "Capture the VM display to a PNG", .args = &.{ catalog.s("name"), catalog.s("path") }, .safety = .confirm }, .method = "screenshotVm", .wake = true },
		.{ .spec = .{ .name = "key", .summary = "Send keys to the VM", .args = &.{ catalog.s("name"), catalog.a("keys"), catalog.i("hold") }, .safety = .safe }, .method = "keyVm", .wake = true },
		.{ .spec = .{ .name = "type", .summary = "Type text in the VM", .args = &.{ catalog.s("name"), catalog.s("text") }, .safety = .safe }, .method = "typeVm", .wake = true },
		.{ .spec = .{ .name = "click", .summary = "Click at a point in the VM", .args = &.{ catalog.s("name"), catalog.n("x"), catalog.n("y"), catalog.e("button", &.{ "left", "right" }) }, .safety = .safe }, .method = "clickVm", .wake = true },
		.{ .spec = .{ .name = "move", .summary = "Move the pointer in the VM", .args = &.{ catalog.s("name"), catalog.n("x"), catalog.n("y") }, .safety = .safe }, .method = "moveVm", .wake = true },
		.{ .spec = .{ .name = "drag", .summary = "Drag the pointer in the VM", .args = &.{ catalog.s("name"), catalog.n("x"), catalog.n("y"), catalog.n("toX"), catalog.n("toY"), catalog.ir("steps", 0, 200), catalog.e("button", &.{ "left", "right" }) }, .safety = .safe }, .method = "dragVm", .wake = true },
		.{ .spec = .{ .name = "wait", .summary = "Wait for text or a condition in the VM", .args = &.{ catalog.s("name"), catalog.s("until"), catalog.ir("timeout", 1, null) }, .safety = .safe }, .method = "waitVm", .wake = true },
		.{ .spec = .{ .name = "snapshot", .summary = "Create a VM disk snapshot", .args = &.{ catalog.s("name"), catalog.s("tag") }, .safety = .safe }, .method = "snapshotVm", .wake = false },
		.{ .spec = .{ .name = "restore", .summary = "Restore a VM disk snapshot", .args = &.{ catalog.s("name"), catalog.s("tag") }, .safety = .confirm }, .method = "restoreVm", .wake = false },
		.{ .spec = .{ .name = "fork", .summary = "Clone a stopped VM into a new name", .args = &.{ catalog.s("name"), catalog.s("from") }, .safety = .safe }, .method = "forkVm", .wake = false },
		.{ .spec = .{ .name = "view", .summary = "Show a VM on the host for human control", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "viewVm", .wake = true },
		.{ .spec = .{ .name = "agent", .summary = "Record which agent and session own a VM", .args = &.{ catalog.s("name"), catalog.s("harness"), catalog.s("session") }, .safety = .safe }, .method = "agentVm", .wake = false },
		.{ .spec = .{ .name = "select", .summary = "Select a VM in the shell", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "selectVm", .wake = false },
		.{ .spec = .{ .name = "ui", .summary = "Open a shell panel inside the VM", .args = &.{ catalog.s("name"), catalog.e("action", &.{ "clipboard", "windows", "launcher" }) }, .safety = .safe }, .method = "uiVm", .wake = false },
		.{ .spec = .{ .name = "gui", .summary = "Launch an app inside the VM", .args = &.{ catalog.s("name"), catalog.s("app") }, .safety = .safe }, .method = "guiVm", .wake = true },
		.{ .spec = .{ .name = "config", .summary = "Change VM cores or memory", .args = &.{ catalog.s("name"), catalog.ir("cores", 1, 32), catalog.ir("mem", 512, 65536) }, .safety = .confirm }, .method = "configVm", .wake = false },
		.{ .spec = .{ .name = "input", .summary = "Run a list of pointer and keyboard steps in the VM", .args = &.{ catalog.s("name"), catalog.a("steps") }, .safety = .safe }, .method = "inputVm", .wake = true },
		.{ .spec = .{ .name = "scroll", .summary = "Scroll the pointer in the VM", .args = &.{ catalog.s("name"), catalog.ir("dy", -20, 20), catalog.n("x"), catalog.n("y") }, .safety = .safe }, .method = "scrollVm", .wake = true },
		.{ .spec = .{ .name = "release", .summary = "Return a VM from human to agent control", .args = &.{catalog.s("name")}, .safety = .safe }, .method = "releaseVm", .wake = false },
		.{ .spec = .{ .name = "push", .summary = "Copy a host file into the VM", .args = &.{ catalog.s("name"), catalog.s("path"), catalog.s("to") }, .safety = .confirm }, .method = "pushVm", .wake = false },
		.{ .spec = .{ .name = "pull", .summary = "Copy a VM file to the host", .args = &.{ catalog.s("name"), catalog.s("path"), catalog.s("to") }, .safety = .confirm }, .method = "pullVm", .wake = false },
		.{ .spec = .{ .name = "ui_tree", .summary = "Read the guest UI tree", .args = &.{catalog.s("name")}, .safety = .safe, .reads = true }, .method = "uiTreeVm", .wake = false },
		.{ .spec = .{ .name = "record", .summary = "Start or stop a VM video recording", .args = &.{ catalog.s("name"), catalog.e("action", &.{ "start", "stop" }), catalog.s("to") }, .safety = .confirm, .hidden = true }, .method = "recordVm", .wake = false },
		.{ .spec = .{ .name = "run_scenario", .summary = "Run a named VM scenario", .args = &.{catalog.s("scenario")}, .safety = .confirm, .hidden = true }, .method = "scenarioVm", .wake = false },
	};

	pub const calls = blk: {
		var list: [verbs.len]catalog.Call(Vms) = undefined;
		for (verbs, 0..) |verb, index| list[index] = .{ .spec = verb.spec, .run = CallHandler(verb.method).run };
		const result = list;
		break :blk result;
	};

	pub const use_call = true;

	fn CallHandler(comptime method: []const u8) type {
		return struct {
			fn run(self: *Vms, args: json.Value, allocator: Allocator) anyerror![]u8 {
				return @field(Vms, method)(self, args, allocator);
			}
		};
	}

	pub fn call(self: *Vms, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const name = json.textAt(args, "name");

		inline for (verbs) |verb| {
			if (verb.wake and name.len > 0 and std.mem.eql(u8, method, verb.spec.name)) self.wakeForCall(name);
		}

		if (std.mem.eql(u8, method, "fork") and self.isSandbox(json.textAt(args, "from"))) return self.sandboxFork(args, allocator);

		if (self.isSandbox(name)) {
			if (std.mem.eql(u8, method, "snapshot")) return self.sandboxSnapshot(name, json.textAt(args, "tag"), allocator);
			if (std.mem.eql(u8, method, "restore")) return self.sandboxRestore(name, json.textAt(args, "tag"), allocator);
			if (std.mem.eql(u8, method, "view")) return self.sandboxView(name, true, allocator);
			if (std.mem.eql(u8, method, "release")) return self.sandboxView(name, false, allocator);
			if (std.mem.eql(u8, method, "push")) return self.sandboxCopy(args, true, allocator);
			if (std.mem.eql(u8, method, "pull")) return self.sandboxCopy(args, false, allocator);
		}

		return catalog.dispatchCall(Vms, self, Vms.calls, method, args, allocator);
	}

	fn listCall(self: *Vms, _: json.Value, allocator: Allocator) ![]u8 {
		return self.listJson(allocator);
	}

	fn doctorCall(self: *Vms, _: json.Value, allocator: Allocator) ![]u8 {
		return self.doctorVm(allocator);
	}


	fn wakeForCall(self: *Vms, name: []const u8) void {
		const vm = self.lockVm(name) catch return;

		const previous = vm.tier;
		if (previous == .off) {
			self.mutex.unlock(self.io);
			return;
		}

		vm.tier = .hot;
		self.touchUsed(vm, fmt.nowMs(self.io));
		const client = vm.qmp;
		const cid = vm.cid;
		const full = tiers.fullBytes(vm.mem_mb);
		self.mutex.unlock(self.io);

		if (client) |qmp_client| {
			qmp_client.balloon(full) catch {};
			_ = qmp_client.execute(null, "cont", null) catch {};
		}
		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, false, "Hyprland");

		if (previous == .warm or previous == .parked) self.syncGuestClock(cid);
	}

	fn touchUsed(self: *Vms, vm: *Vm, now: i64) void {
		vm.used_ms = now;
		if (now - vm.saved_used_ms < used_save_ms) return;
		self.writeMeta(vm);
	}

	fn shrinkGuest(self: *Vms, name: []const u8) void {
		var spins: usize = 0;
		while (spins < 240) : (spins += 1) {
			const vm = self.lockVm(name) catch return;
			const client = vm.qmp;
			if (vm.tier != .hot or client == null) {
				self.mutex.unlock(self.io);
				return;
			}
			const target = tiers.sleepBytes(vm.mem_mb);
			if (spins == 0) client.?.balloon(target) catch {};
			const actual = client.?.balloonActual() catch 0;
			self.mutex.unlock(self.io);
			if (actual <= target) return;
			sleep.ms(25);
		}
	}

	/// Before the host sleeps: pause every running guest, so nothing runs across the host's suspend.
	fn hostSleep(self: *Vms) void {
		self.mutex.lockUncancelable(self.io);
		for (self.list.items) |vm| {
			if (vm.tier != .hot) continue;
			const client = vm.qmp orelse continue;
			const name = self.allocator.dupe(u8, vm.name) catch continue;
			self.slept.append(self.allocator, name) catch {
				self.allocator.free(name);
				continue;
			};
			client.execute(null, "stop", null) catch {};
		}
		self.mutex.unlock(self.io);
		std.debug.print("vms: host sleep, paused {d}\n", .{self.slept.items.len});
	}

	/// After the host wakes: continue exactly
	/// the guests paused for the sleep and set their clocks.
	fn hostWake(self: *Vms) void {
		var cids: std.ArrayList(u32) = .empty;
		defer cids.deinit(self.allocator);
		self.mutex.lockUncancelable(self.io);
		for (self.slept.items) |name| {
			defer self.allocator.free(name);
			const vm = self.findLocked(name) orelse continue;
			if (vm.tier != .hot) continue;
			const client = vm.qmp orelse continue;
			_ = client.execute(null, "cont", null) catch {};
			cids.append(self.allocator, vm.cid) catch {};
		}
		self.slept.clearRetainingCapacity();
		self.mutex.unlock(self.io);
		for (cids.items) |cid| self.syncGuestClock(cid);
		std.debug.print("vms: host wake, continued {d}\n", .{cids.items.len});
	}

	fn syncGuestClock(self: *Vms, cid: u32) void {
		if (self.targetOf(cid) == .path) return;
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();
		const now: u64 = @intCast(fmt.nowMs(self.io));
		const command = std.fmt.allocPrint(allocator, "sudo -n date -s \"@{d}.{d:0>3}\" >/dev/null 2>&1 || true", .{ now / 1000, now % 1000 }) catch return;

		_ = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch return;
	}

	fn background(self: *Vms) void {
		var watcher = inotify.Watcher.init() catch null;
		defer if (watcher) |*w| w.close();
		const dir = std.fmt.allocPrintSentinel(self.allocator, "{s}/pulse", .{proc.runtimeDir(self.io, self.allocator)}, 0) catch null;
		defer if (dir) |value| self.allocator.free(value);
		var watching = false;
		var govern_at = fmt.nowMs(self.io) + 5000;
		var audio_at = fmt.nowMs(self.io) + 30000;
		while (true) {
			const timeout = @max(0, @min(govern_at, audio_at) - fmt.nowMs(self.io));
			var fired = false;
			if (watcher) |*w| {
				if (!watching) if (dir) |path| {
					w.add(path) catch {};
					watching = true;
				};
				fired = w.wait(@intCast(@min(timeout, std.math.maxInt(i32))));
				if (fired) {
					w.drain();
					watching = false;
					sleep.ms(500);
				}
			} else sleep.ms(@intCast(@min(timeout, std.math.maxInt(i32))));
			const now = fmt.nowMs(self.io);
			if (fired or now >= audio_at) {
				self.audioWindowCheck();
				self.audioRefresh();
				audio_at = fmt.nowMs(self.io) + 30000;
			}
			if (now >= govern_at) {
				self.govern();
				govern_at = fmt.nowMs(self.io) + 5000;
			}
		}
	}

	fn audioRefresh(self: *Vms) void {
		self.mutex.lockUncancelable(self.io);
		const viewing = self.selected.len > 0;
		const idle = !viewing and for (self.list.items) |vm| {
			if (vm.tier != .off) break false;
		} else true;
		self.mutex.unlock(self.io);
		if (idle) return;
		_ = audio.passthrough(self.io, self.allocator, viewing);
	}

	fn audioWindowCheck(self: *Vms) void {
		self.mutex.lockUncancelable(self.io);
		const viewing = self.selected.len > 0;
		const since = self.audio_since_ms;
		self.mutex.unlock(self.io);
		if (!viewing or fmt.nowMs(self.io) - since < 20000) return;

		self.mutex.lockUncancelable(self.io);
		self.audio_since_ms = 0;
		self.allocator.free(self.selected);
		self.selected = self.allocator.dupe(u8, "") catch &.{};
		self.mutex.unlock(self.io);
		_ = audio.passthrough(self.io, self.allocator, false);
		self.hub.publish();
	}

	fn govern(self: *Vms) void {
		const now = fmt.nowMs(self.io);
		var changed = false;
		var doomed: std.ArrayListUnmanaged([]u8) = .empty;
		var halts: std.ArrayListUnmanaged([]u8) = .empty;
		defer {
			for (halts.items) |name| self.allocator.free(name);
			halts.deinit(self.allocator);
			doomed.deinit(self.allocator);
		}

		self.mutex.lockUncancelable(self.io);

		for (self.list.items) |vm| {
			if (vm.tier != .off and !proc.running(self.io, self.allocator, vm.pid)) {
				const copy = self.allocator.dupe(u8, vm.name) catch continue;
				halts.append(self.allocator, copy) catch self.allocator.free(copy);
				changed = true;
				continue;
			}

			if (std.mem.eql(u8, vm.controller, "human") and now - vm.used_ms > 600000) {
				vm.controller = "agent";
				changed = true;
			}

			const target = tiers.next(vm.tier, vm.used_ms, if (vm.shrunk) 0 else vm.cpu_pct, now);
			if (vm.qmp) |client| if (vm.tier == .hot and vm.shrunk != (target == .warm)) {
				vm.shrunk = target == .warm;
				client.balloon(if (vm.shrunk) tiers.sleepBytes(vm.mem_mb) else tiers.fullBytes(vm.mem_mb)) catch {};
				if (vm.shrunk) continue;
			};
			if (target != vm.tier) {
				if (target == .off) {
					const copy = self.allocator.dupe(u8, vm.name) catch continue;
					halts.append(self.allocator, copy) catch self.allocator.free(copy);
					changed = true;
					continue;
				}
				vm.tier = target;
				changed = true;
				switch (target) {
					.warm => {
						if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, true, "Hyprland");
						if (vm.qmp) |client| {
							client.execute(null, "stop", null) catch {};
						}
					},
					.parked => if (vm.cgroup) |group| group.park(self.io, self.allocator),
					.off => unreachable,
					.hot => {},
				}
			}

			if (vm.tier == .off and vm.pid == 0 and idleDestroy(vm.destroy_ms, vm.used_ms, now)) {
				const copy = self.allocator.dupe(u8, vm.name) catch continue;
				doomed.append(self.allocator, copy) catch self.allocator.free(copy);
			}
		}

		self.mutex.unlock(self.io);

		for (halts.items) |name| self.haltNamed(name);

		for (doomed.items) |name| {
			_ = self.removeVm(name, self.allocator) catch {};
			self.allocator.free(name);
		}

		if (changed) self.hub.publish();
	}

	fn haltNamed(self: *Vms, name: []const u8) void {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const vm = self.lockVm(name) catch return;
		self.mutex.unlock(self.io);
		self.haltVm(vm);
		if (vm.cgroup) |group| group.destroy(self.io);
		vm.cgroup = null;
	}

	fn doctorVm(self: *Vms, allocator: Allocator) ![]u8 {
		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		return allocator.dupe(u8, try vmhost.report(self.io, arena.allocator()));
	}

	fn parseShares(self: *Vms, args: json.Value) ![]access.Share {
		const specs = json.listAt(args, "shares");
		if (specs.len == 0) return &.{};
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const runs = xdg.runsDir(self.io, a);
		const guard: access.Guard = .{ .home = proc.home(self.io, a), .dirs = &.{runs} };
		const out = try self.allocator.alloc(access.Share, specs.len);
		for (specs, 0..) |item, i| out[i] = access.share(self.io, self.allocator, guard, json.text(item)) catch |err| return err;
		return out;
	}

	fn createVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = try self.vmName(args);
		const from = json.textAt(args, "from");

		if (!validName(name)) return error.BadName;

		self.mutex.lockUncancelable(self.io);

		const session = json.textAt(args, "session");

		if (self.findLocked(name)) |existing| {
			const same = session.len > 0 and std.mem.eql(u8, existing.session, session);
			if (!same) {
				self.mutex.unlock(self.io);
				return error.NameTaken;
			}

			const boot = existing.tier == .off;
			if (existing.sandbox) self.moveCheckout(existing, args, allocator) catch |err| {
				self.mutex.unlock(self.io);
				return err;
			};
			if (boot) existing.used_ms = fmt.nowMs(self.io) else self.touchUsed(existing, fmt.nowMs(self.io));
			self.mutex.unlock(self.io);

			if (boot) {
				self.bootVm(existing) catch |err| {
					self.cleanupVm(existing);
					return err;
				};
				self.hub.publish();
			}

			return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d},\"reused\":true}}", .{ existing.name, existing.cid, existing.pid });
		}

		const backend = json.textAt(args, "backend");
		if (std.mem.eql(u8, backend, "sandbox")) {
			const cid = self.nextCidLocked();
			self.mutex.unlock(self.io);
			return self.createSandbox(name, cid, args, allocator);
		}

		const used = self.usedLocked();
		const mem = self.memOf(args);
		const cores = self.coresOf(args);
		const gl = if (json.field(args, "gl")) |value| switch (value) {
			.bool => |flag| flag,
			else => true,
		} else true;

		budget.fits(self.limit, used, self.glCountLocked(), .{ .mem_mb = mem, .cores = cores }, gl) catch |err| {
			self.mutex.unlock(self.io);
			return err;
		};

		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);
		const net_arg = json.textAt(args, "net");
		const net = if (net_arg.len == 0) "open" else access.canonical(self.allocator, net_arg) catch return error.BadNet;
		const shares = try self.parseShares(args);
		const repo_share = json.field(args, "repoShare") == null or json.flag(args, "repoShare");

		const vm = try self.allocator.create(Vm);
		const dir = try self.runDir(name);
		const disk = if (from.len > 0) blk: {
			if (self.diskOf(from) != null) break :blk try self.cloneDisk(name, from);
			break :blk images.overlayFrom(self.io, self.allocator, name, from) catch return error.NotFound;
		} else try images.overlay(self.io, self.allocator, name);

		vm.* = try Vm.init(self.allocator, self.io, .{
			.name = name,
			.dir = dir,
			.disk = disk,
			.agent = json.textAt(args, "agent"),
			.harness = json.textAt(args, "harness"),
			.session = json.textAt(args, "session"),
			.cid = cid,
			.cores = cores,
			.mem_mb = mem,
			.gl = gl,
			.net_policy = net,
			.repo_share = repo_share,
			.shares = shares,
			.destroy_ms = destroyIdleOf(args),
		});

		self.bootVm(vm) catch |err| {
			self.cleanupVm(vm);
			return err;
		};

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		if (vm.harness.len > 0) self.notify("vm", vm.harness, "Agent created a VM", vm.name);
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d}}}", .{ vm.name, vm.cid, vm.pid });
	}

	fn startVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		const boot = vm.tier == .off;
		self.mutex.unlock(self.io);

		if (boot) {
			self.bootVm(vm) catch |err| {
				self.cleanupVm(vm);
				return err;
			};
			self.hub.publish();
		}

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d}}}", .{ vm.name, vm.cid, vm.pid });
	}

	fn wallpaperDir(self: *Vms) []const u8 {
		const path = xdg.stateFile(self.io, self.allocator, "settings.lua");
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return "";
		defer self.allocator.free(body);

		const file = strmod.luaString(body, "wallpaper") orelse return "";
		if (file.len == 0) return "";
		const slash = std.mem.lastIndexOfScalar(u8, file, '/') orelse return "";
		return self.allocator.dupe(u8, file[0..slash]) catch "";
	}

	fn syncDesktop(self: *Vms) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const dir = std.fmt.allocPrint(a, "{s}/yudae-state", .{proc.runtimeDir(self.io, a)}) catch return;
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch return;

		const settings = proc.readFile(self.io, a, xdg.stateFile(self.io, a, "settings.lua")) catch "";
		const facts = [_][2][]const u8{ .{ "timezone", hostZone(self.io, a) }, .{ "wallpaper", strmod.luaString(settings, "wallpaper") orelse "" } };
		for (facts) |fact| {
			const path = std.fs.path.join(a, &.{ dir, fact[0] }) catch return;
			const body = std.fmt.allocPrint(a, "{s}\n", .{fact[1]}) catch return;
			proc.writeFile(self.io, path, body) catch {};
		}
	}

	fn runDir(self: *Vms, name: []const u8) ![]u8 {
		const runs = xdg.runsDir(self.io, self.allocator);
		defer self.allocator.free(runs);
		return std.fs.path.join(self.allocator, &.{ runs, name });
	}

	fn landing(self: *Vms, allocator: Allocator, to: []const u8) ![]const u8 {
		return images.landing(allocator, proc.repo(self.io, self.allocator), xdg.runsDir(self.io, allocator), to);
	}

	fn applyDesktop(self: *Vms, cid: u32) void {
		const repo = proc.repo(self.io, self.allocator);
		const script = std.fmt.allocPrint(self.allocator, "{s}/vm/desktop", .{repo}) catch return;
		defer self.allocator.free(script);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		if (self.guestExec(cid, &.{ "bash", script }, arena.allocator())) |result| {
			_ = result;
		} else |_| {}

		self.syncGuestClock(cid);
	}

	fn runQemu(self: *Vms, vm: *Vm, spec: struct { argv: []const []const u8, attach: []const i32 }) !void {
		const running = try bootmod.runQemu(self.io, self.allocator, .{
			.argv = spec.argv,
			.dir = vm.dir,
			.name = vm.name,
			.mem_mb = vm.mem_mb,
			.cores = vm.cores,
			.attach = spec.attach,
		});
		vm.pid = running.pid;
		vm.qemu_child = running.child;
		vm.cgroup = running.group;
		vm.qmp = running.qmp;
		vm.tier = .hot;
	}

	fn startNet(self: *Vms, vm: *Vm) !void {
		const socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "passt.sock" });
		defer self.allocator.free(socket);
		std.Io.Dir.cwd().deleteFile(self.io, socket) catch {};
		const script = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "net" });
		defer self.allocator.free(script);
		if (std.mem.eql(u8, vm.net_policy, "off")) return;
		if (!std.mem.eql(u8, vm.net_policy, "open") and vmhost.tool(self.io, self.allocator, .dnsmasq) == null) return error.DnsmasqMissing;
		const argv: []const []const u8 = if (std.mem.eql(u8, vm.net_policy, "open")) &.{ "setsid", "bash", script, socket } else &.{ "setsid", "bash", script, socket, vm.net_policy };
		try bootmod.launch(self.io, &vm.net, .{ .argv = argv, .socket = socket, .timeout_ms = 5000, .spawn_error = error.PasstFailed, .socket_error = error.PasstSocket });
	}


	fn startWall(self: *Vms, vm: *Vm, wall_dir: []const u8) !bool {
		if (wall_dir.len == 0) return false;
		return self.startShare(vm, wall_dir, "wallpaper", &vm.wall, true);
	}

	/// Shares the host's wallpaper state read-only, so the guest daemon shows the same still
	/// image and ink without decoding video or measuring.
	fn startState(self: *Vms, vm: *Vm) bool {
		const dir = std.fmt.allocPrint(self.allocator, "{s}/yudae-state", .{proc.runtimeDir(self.io, self.allocator)}) catch return false;
		defer self.allocator.free(dir);
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch return false;
		return self.startShare(vm, dir, "state", &vm.state, true);
	}

	fn startShare(self: *Vms, vm: *Vm, dir: []const u8, name: []const u8, slot: *Sidecar, readonly: bool) bool {
		const socket = std.fmt.allocPrint(self.allocator, "{s}/{s}.sock", .{ vm.dir, name }) catch return false;
		defer self.allocator.free(socket);
		std.Io.Dir.cwd().deleteFile(self.io, socket) catch {};
		const socket_arg = std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{socket}) catch return false;
		defer self.allocator.free(socket_arg);
		const real = sharedDir(self.io, self.allocator, dir) catch return false;
		defer self.allocator.free(real);
		const dir_arg = std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{real}) catch return false;
		defer self.allocator.free(dir_arg);
		const virtiofsd = vmhost.tool(self.io, self.allocator, .virtiofsd) orelse return false;
		defer self.allocator.free(virtiofsd);
		const uid_arg = if (readonly) "" else std.fmt.allocPrint(self.allocator, "--translate-uid=squash-guest:0:{d}:65536", .{std.os.linux.getuid()}) catch return false;
		defer if (uid_arg.len > 0) self.allocator.free(uid_arg);
		const gid_arg = if (readonly) "" else std.fmt.allocPrint(self.allocator, "--translate-gid=squash-guest:0:{d}:65536", .{std.os.linux.getgid()}) catch return false;
		defer if (gid_arg.len > 0) self.allocator.free(gid_arg);
		var argv: [8][]const u8 = undefined;
		var n: usize = 0;
		argv[n] = virtiofsd;
		n += 1;
		argv[n] = socket_arg;
		n += 1;
		argv[n] = dir_arg;
		n += 1;
		if (readonly) {
			argv[n] = "--readonly";
			n += 1;
		} else {
			argv[n] = uid_arg;
			n += 1;
			argv[n] = gid_arg;
			n += 1;
		}
		argv[n] = "--cache=never";
		n += 1;
		bootmod.launch(self.io, slot, .{ .argv = argv[0..n], .socket = socket, .timeout_ms = 5000, .spawn_error = error.VirtiofsSpawnFailed, .socket_error = error.VirtiofsSocket }) catch return false;
		return true;
	}



	fn startBridge(self: *Vms, vm: *Vm, index: u8) !void {
		const repo = proc.repo(self.io, self.allocator);
		const script = try std.fs.path.join(self.allocator, &.{ repo, "vm", "audio-bridge" });
		const idx = try std.fmt.allocPrint(self.allocator, "{d}", .{index});
		const child = exec.spawn(self.io, .{
			.argv = &.{ "setsid", "sh", script, idx, "yudae-vm" },
			.stdin = .ignore,
			.stdout = .ignore,
			.stderr = .ignore,
		}) catch return error.BridgeFailed;
		vm.audio.adopt(child);
	}



	fn bootVm(self: *Vms, vm: *Vm) !void {
		if (vm.sandbox) return self.bootSandbox(vm);
		self.syncDesktop();
		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);

		if (vm.shares.len > 0) {
			var check_arena = std.heap.ArenaAllocator.init(self.allocator);
			defer check_arena.deinit();
			const ca = check_arena.allocator();
			const runs = xdg.runsDir(self.io, ca);
			const guard: access.Guard = .{ .home = proc.home(self.io, ca), .dirs = &.{runs} };
			access.check(self.io, ca, guard, vm.shares) catch return error.ShareMoved;
		}

		const repo = proc.repo(self.io, self.allocator);
		if (vm.repo_share) {
			const vfs_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "virtiofsd.sock" });
			const vfs_args = [_][]const u8{
				vmhost.tool(self.io, self.allocator, .virtiofsd) orelse return error.VirtiofsSpawnFailed,
				try std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{vfs_socket}),
				try std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{try sharedDir(self.io, self.allocator, repo)}),
				"--readonly",
				"--cache=never",
			};
			try bootmod.launch(self.io, &vm.vfs, .{ .argv = &vfs_args, .socket = vfs_socket, .timeout_ms = 5000, .spawn_error = error.VirtiofsSpawnFailed, .socket_error = error.VirtiofsSocket });
		}

		const wall_dir = self.wallpaperDir();
		defer if (wall_dir.len > 0) self.allocator.free(wall_dir);
		const share_wall = try self.startWall(vm, wall_dir);
		const share_state = self.startState(vm);
		try self.startNet(vm);
		if (vm.shares.len > 0) {
			const procs = try self.allocator.alloc(Sidecar, vm.shares.len);
			vm.share_procs = procs;
			for (vm.shares, procs, 0..) |share, *slot, i| {
				const tag = try std.fmt.allocPrint(self.allocator, "share{d}", .{i});
				defer self.allocator.free(tag);
				if (!self.startShare(vm, share.host, tag, slot, !share.rw)) return error.ShareStartFailed;
			}
		}

		var mode = bootmod.audioMode(qemu.Audio, self.io, self.allocator, qemu.binary());
		const audio_index: u8 = @intCast(vm.cid % 8);
		if (mode == .alsa) self.startBridge(vm, audio_index) catch {
			mode = bootmod.audioFallback(qemu.Audio, self.io, self.allocator, qemu.binary());
		};
		const boot = images.boot(self.io, self.allocator, vm.disk);
		const virgl = vmhost.tool(self.io, self.allocator, .virgl) orelse "";
		var cmdline = if (boot) |value| value.cmdline else "";
		if (vm.shares.len > 0) {
			if (boot == null) return error.ShareNeedsKernel;
			cmdline = try access.cmdline(self.allocator, cmdline, vm.shares);
		}
		const key_file = try keyPath(self.allocator, vm.dir);
		defer self.allocator.free(key_file);
		if (vm.key == null) vm.key = try newKey(self.io, key_file);
		const argv = try qemu.args(self.allocator, .{
			.key_file = key_file,
			.kernel = if (boot) |value| value.kernel else "",
			.initrd = if (boot) |value| value.initrd else "",
			.cmdline = cmdline,
			.audio = mode,
			.audio_index = audio_index,
			.name = vm.name,
			.dir = vm.dir,
			.disk = vm.disk,
			.dotfiles = if (vm.repo_share) repo else "",
			.wallpaper_dir = if (share_wall) wall_dir else "",
			.state = share_state,
			.cores = vm.cores,
			.mem_mb = vm.mem_mb,
			.cid = vm.cid,
			.gl = vm.gl,
			.vulkan = virgl.len > 0,
			.net = !std.mem.eql(u8, vm.net_policy, "off"),
			.share_count = vm.shares.len,
		});

		const alsa_config = if (mode == .alsa) try std.fs.path.join(self.allocator, &.{ repo, "vm", "asound.conf" }) else "";
		const attach = [_]i32{ vm.vfs.pid, vm.wall.pid, vm.state.pid };
		try self.runQemu(vm, .{ .argv = try bootmod.qemuEnv(self.allocator, argv, .{ .pulse_sink = mode == .pa, .alsa_config = alsa_config, .virgl = virgl }), .attach = &attach });
		vm.used_ms = fmt.nowMs(self.io);
		self.writeMeta(vm);


		const boot_name = self.allocator.dupe(u8, vm.name) catch null;
		const agent = if (boot_name) |name|
			std.Thread.spawn(.{}, agentBoot, .{ self, vm.cid, name }) catch null
		else
			null;
		if (agent) |thread| {
			thread.detach();
		} else if (boot_name) |name| {
			self.allocator.free(name);
		}
	}

	fn recover(self: *Vms) void {
		const runs = xdg.runsDir(self.io, self.allocator);
		var dir = std.Io.Dir.cwd().openDir(self.io, runs, .{ .iterate = true }) catch return;
		defer dir.close(self.io);

		var iterator = dir.iterate();

		while (iterator.next(self.io) catch null) |entry| {
			if (entry.kind != .directory) continue;

			const meta_path = std.fs.path.join(self.allocator, &.{ runs, entry.name, "vm.json" }) catch continue;
			const body = proc.readFile(self.io, self.allocator, meta_path) catch continue;

			var arena = std.heap.ArenaAllocator.init(self.allocator);
			const parsed = json.parse(arena.allocator(), body) catch {
				arena.deinit();
				continue;
			};

			const record = meta.parse(arena.allocator(), parsed.value) orelse {
				arena.deinit();
				continue;
			};
			const name = record.name;
			const pid = record.pid;

			const vm = self.allocator.create(Vm) catch {
				arena.deinit();
				continue;
			};

			const alive_pid = pid > 0 and proc.running(self.io, self.allocator, pid);
			const is_sandbox = record.sandbox;
			var init_pid = if (is_sandbox and alive_pid) sandbox.initPid(self.io, self.allocator, pid) else 0;
			const init_alive = init_pid > 0 and proc.running(self.io, self.allocator, init_pid);
			const stale_sandbox = is_sandbox and alive_pid and !init_alive;
			const alive = if (is_sandbox) alive_pid and init_alive else alive_pid;
			const now = fmt.nowMs(self.io);
			const meta_mtime_ms = fileMtimeMs(self.io, meta_path) orelse 0;
			const dir_path = std.fs.path.join(self.allocator, &.{ runs, entry.name }) catch {
				arena.deinit();
				continue;
			};

			if (stale_sandbox) {
				var group = cgroup.Cgroup.open(self.allocator, name);
				group.freeze(self.io, self.allocator, false, "Hyprland");
				if (init_pid > 0) std.posix.kill(init_pid, std.posix.SIG.KILL) catch {};
				if (pid > 0) std.posix.kill(pid, std.posix.SIG.KILL) catch {};
				var spins: usize = 0;
				while (spins < 100 and proc.running(self.io, self.allocator, pid)) : (spins += 1) sleep.ms(5);
				self.clearWork(dir_path);
				if (sandbox.dir(self.allocator, proc.runtimeDir(self.io, self.allocator), name)) |sandbox_dir| {
					defer self.allocator.free(sandbox_dir);
					std.Io.Dir.cwd().deleteTree(self.io, sandbox_dir) catch {};
				} else |_| {}
				group.destroy(self.io);
				init_pid = 0;
			}

			vm.* = .{
				.name = self.allocator.dupe(u8, name) catch {
					arena.deinit();
					continue;
				},
				.dir = dir_path,
				.disk = std.fs.path.join(self.allocator, &.{ dir_path, "disk.qcow2" }) catch "",
				.agent = self.allocator.dupe(u8, record.agent) catch "",
				.harness = self.allocator.dupe(u8, record.harness) catch "",
				.session = self.allocator.dupe(u8, record.session) catch "",
				.session_title = self.allocator.dupe(u8, record.session_title) catch "",
				.repo = self.allocator.dupe(u8, record.repo) catch &.{},
				.cid = record.cid,
				.key = readKey(self.io, self.allocator, dir_path),
				.cores = record.cores,
				.mem_mb = record.mem_mb,
				.sandbox = is_sandbox,
				.socket = if (is_sandbox) self.sandboxSocket(name) catch &.{} else &.{},
				.init_pid = if (is_sandbox and alive) init_pid else 0,
				.gl = record.gl,
				.net_policy = self.allocator.dupe(u8, record.net) catch "open",
				.repo_share = record.repo_share,
				.shares = copyShares(self.allocator, record.shares) catch &.{},
				.tier = if (alive) .hot else .off,
				.pid = if (alive) pid else 0,
				.audio = .{ .group = true, .pid = blk: {
					const apid = record.audio_pid;
					break :blk if (apid > 0 and proc.running(self.io, self.allocator, apid)) apid else 0;
				} },
				.created_ms = now,
				.used_ms = recoveredUsedMs(alive, record.used_ms, meta_mtime_ms, now),
				.saved_used_ms = record.used_ms orelse 0,
				.destroy_ms = record.destroy_ms orelse idleDestroyDefault(),
			};

			const thumb_path = std.fs.path.join(self.allocator, &.{ vm.dir, "thumb.jpg" }) catch "";
			if (thumb_path.len > 0) {
				if (std.Io.Dir.cwd().statFile(self.io, thumb_path, .{})) |stat| {
					vm.thumb = true;
					vm.thumb_ms = @intCast(@divTrunc(stat.mtime.nanoseconds, std.time.ns_per_ms));
				} else |_| {}
			}

			if (alive and is_sandbox) {
				vm.cgroup = cgroup.Cgroup.open(self.allocator, vm.name);
				vm.cgroup.?.freeze(self.io, self.allocator, false, "Hyprland");
			}

			if (alive and !is_sandbox) {
				const socket = std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" }) catch "";
				const client = self.allocator.create(qmp.Qmp) catch null;

				if (client) |value| {
					value.init(self.io, socket) catch {
						vm.tier = .off;
						vm.pid = 0;
					};

					if (vm.tier == .hot) vm.qmp = value;
				}

				vm.cgroup = cgroup.Cgroup.open(self.allocator, vm.name);
			}

			self.list.append(self.allocator, vm) catch {};
			arena.deinit();
		}
	}

	fn writeMeta(self: *Vms, vm: *Vm) void {
		const stamp = meta.stamp(self.io, self.allocator, self.repoOf(vm), vm.dir);
		defer stamp.deinit(self.allocator);
		meta.write(self.io, self.allocator, vm.dir, .{
			.name = vm.name,
			.cid = vm.cid,
			.cores = vm.cores,
			.mem_mb = vm.mem_mb,
			.gl = vm.gl,
			.backend = backendOf(vm),
			.pid = vm.pid,
			.audio_pid = vm.audio.pid,
			.agent = vm.agent,
			.harness = vm.harness,
			.session = vm.session,
			.session_title = vm.session_title,
			.repo = vm.repo,
			.net = vm.net_policy,
			.repo_share = vm.repo_share,
			.shares = vm.shares,
			.base = stamp.base orelse "",
			.dirty = stamp.dirty,
			.packages = stamp.packages orelse "",
			.used_ms = vm.used_ms,
			.destroy_ms = vm.destroy_ms,
		});
		vm.saved_used_ms = vm.used_ms;
	}

	fn haltVm(self: *Vms, vm: *Vm) void {
		self.stopSandbox(vm);
		vm.audio.stop(self.io);
		_ = audio.passthrough(self.io, self.allocator, false);
		if (vm.qmp) |client| {
			_ = client.execute(null, "quit", null) catch {};
			client.close();
			vm.qmp = null;
		}

		if (vm.pid > 0) kill(vm.pid);
		vm.wall.stop(self.io);
		vm.state.stop(self.io);
		for (vm.share_procs) |*slot| slot.stop(self.io);
		if (vm.share_procs.len > 0) self.allocator.free(vm.share_procs);
		vm.share_procs = &.{};
		vm.net.stop(self.io);

		if (vm.qemu_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.qemu_child = null;
		}
		vm.vfs.stop(self.io);

		vm.pid = 0;
		vm.tier = .off;
		vm.cpu_pct = 0;
		vm.cpu_ticks = 0;
		vm.cpu_ms = 0;
		vm.rss_kb = 0;
	}

	fn setGuestMode(self: *Vms, cid: u32, width: u32, height: u32, scale: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const command = std.fmt.allocPrint(allocator, "sudo -n timedatectl set-ntp false >/dev/null 2>&1; " ++
			guest.environment ++
			"out=$(hyprctl monitors | sed -n 's/^Monitor \\([^ ]*\\) .*/\\1/p' | head -1); mode={d}x{d}@279.96; scale={s}; " ++
			"hyprctl dispatch \"function() hl.monitor({{output=\\\"$out\\\",mode=\\\"$mode\\\",position=\\\"auto\\\",scale=\\\"$scale\\\"}}) end\"", .{ width, height, scale }) catch return;

		_ = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch return;
	}

	fn agentBoot(self: *Vms, cid: u32, name: []const u8) void {
		defer self.allocator.free(name);

		var attempt: usize = 0;
		while (attempt < 360) : (attempt += 1) {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();
			if (self.guestExec(cid, &.{ "sh", "-lc", guest.environment ++ "hyprctl monitors | grep -q ^Monitor" }, arena.allocator())) |result| {
				if (result.code == 0) break;
			} else |_| {}
			sleep.ms(250);
		}
		var human = false;
		self.mutex.lockUncancelable(self.io);
		if (self.findLocked(name)) |vm| human = std.mem.eql(u8, vm.controller, "human");
		self.mutex.unlock(self.io);

		if (human) self.setGuestMode(cid, 2560, 1440, "1.6667") else self.setGuestMode(cid, 1536, 864, "1");
		self.applyDesktop(cid);
	}


	fn cleanupVm(self: *Vms, vm: *Vm) void {
		self.haltVm(vm);
		if (vm.cgroup) |group| group.destroy(self.io);
		vm.cgroup = null;
	}

	fn destroyVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		return self.removeVm(json.textAt(args, "name"), allocator);
	}

	fn removeVm(self: *Vms, name: []const u8, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const vm = try self.lockVm(name);
		var index: usize = 0;
		while (index < self.list.items.len) : (index += 1) {
			if (self.list.items[index] == vm) {
				_ = self.list.swapRemove(index);
				break;
			}
		}
		self.mutex.unlock(self.io);

		self.cleanupVm(vm);
		std.Io.Dir.cwd().deleteTree(self.io, vm.dir) catch {};

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"destroyed\":\"{s}\"}}", .{vm.name});
	}

	fn stopVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		self.mutex.unlock(self.io);

		self.captureThumb(vm);
		self.haltVm(vm);
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"tier\":\"off\"}}", .{vm.name});
	}

	fn sleepVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		self.shrinkGuest(name);

		const vm = try self.lockVm(name);

		if (vm.qmp) |client| {
			client.execute(null, "stop", null) catch {};
		}

		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, true, "Hyprland");

		vm.tier = .warm;
		self.touchUsed(vm, fmt.nowMs(self.io));
		const reply = std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"tier\":\"warm\"}}", .{vm.name}) catch {
			self.mutex.unlock(self.io);
			return error.OutOfMemory;
		};
		self.mutex.unlock(self.io);
		self.hub.publish();

		return reply;
	}

	fn parkVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		self.shrinkGuest(name);

		const vm = try self.lockVm(name);

		if (vm.qmp) |client| {
			client.execute(null, "stop", null) catch {};
		}

		if (vm.cgroup) |group| {
			if (vm.sandbox) group.freeze(self.io, self.allocator, true, "Hyprland");
			group.park(self.io, self.allocator);
		}

		vm.tier = .parked;
		self.touchUsed(vm, fmt.nowMs(self.io));
		const reply = std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"tier\":\"parked\"}}", .{vm.name}) catch {
			self.mutex.unlock(self.io);
			return error.OutOfMemory;
		};
		self.mutex.unlock(self.io);
		self.hub.publish();

		return reply;
	}

	fn wakeVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		const off = vm.tier == .off;
		if (off) {
			self.mutex.unlock(self.io);
			return self.startVm(args, allocator);
		}

		const slept = vm.tier != .hot;
		if (vm.qmp) |client| {
			client.balloon(tiers.fullBytes(vm.mem_mb)) catch {};
			_ = client.execute(null, "cont", null) catch {};
		}
		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, false, "Hyprland");

		vm.tier = .hot;
		self.touchUsed(vm, fmt.nowMs(self.io));
		const cid = vm.cid;
		self.mutex.unlock(self.io);

		if (slept) self.syncGuestClock(cid);

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"tier\":\"hot\"}}", .{vm.name});
	}

	fn execVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		const command = json.textAt(args, "cmd");

		var argv: []const []const u8 = undefined;

		if (command.len > 0) {
			argv = &.{ "sh", "-lc", command };
		} else {
			const list = json.listAt(args, "argv");
			const built = try allocator.alloc([]const u8, list.len);

			for (list, 0..) |item, index| built[index] = json.text(item);
			argv = built;
		}

		if (argv.len == 0) return error.MissingArgs;

		const result = self.guestExec(cid, argv, allocator) catch |err| {
			return std.fmt.allocPrint(allocator, "{{\"code\":255,\"out\":\"\",\"err\":\"{s}\"}}", .{@errorName(err)});
		};

		var out: std.Io.Writer.Allocating = .init(allocator);
		const writer = &out.writer;
		try writer.print("{{\"code\":{d},\"out\":", .{result.code});
		try json.encodeText(writer, result.out);
		try writer.writeAll(",\"err\":");
		try json.encodeText(writer, result.err);
		try writer.writeAll("}");

		return out.written();
	}

	fn stateVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		return self.guestState(cid, allocator);
	}

	fn guestScreenshot(self: *Vms, vm: *Vm, path: []const u8, allocator: Allocator) !void {
		return guest.screenshot(self.io, allocator, self.targetOf(vm.cid), guest.env(vm.sandbox), path);
	}

	fn guestThumb(self: *Vms, vm: *Vm, path: []const u8, allocator: Allocator) !void {
		const command =
			guest.environment ++
			"timeout 3 grim -t jpeg -q 80 /tmp/yudae-thumb.jpg >/dev/null 2>&1; [ $? = 124 ] && exit 124; base64 -w0 /tmp/yudae-thumb.jpg";

		var text: []const u8 = "";
		var attempts: usize = 0;
		while (attempts < 20) : (attempts += 1) {
			const result = self.guestExec(vm.cid, &.{ "sh", "-lc", command }, allocator) catch null;
			if (result) |value| {
				if (value.code == 124) return error.ScreenshotFailed;
				if (value.code == 0) {
					const trimmed = std.mem.trim(u8, value.out, " \r\n");
					if (trimmed.len > 0) {
						text = trimmed;
						break;
					}
				}
			}
			sleep.ms(250);
		}
		if (text.len == 0) return error.ScreenshotFailed;

		const decoder = std.base64.standard.Decoder;
		const size = try decoder.calcSizeForSlice(text);
		const bytes = try allocator.alloc(u8, size);
		defer allocator.free(bytes);
		try decoder.decode(bytes, text);
		try proc.writeFile(self.io, path, bytes);
	}

	fn captureThumb(self: *Vms, vm: *Vm) void {
		if (vm.tier != .hot or vm.cid == 0) return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();
		const dst = std.fmt.allocPrint(allocator, "{s}/thumb.jpg", .{vm.dir}) catch return;

		self.guestThumb(vm, dst, allocator) catch return;

		self.mutex.lockUncancelable(self.io);
		vm.thumb = true;
		vm.thumb_ms = fmt.nowMs(self.io);
		self.mutex.unlock(self.io);
	}

	fn screenshotVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		self.mutex.unlock(self.io);

		const path = if (json.textAt(args, "path").len > 0)
			try allocator.dupe(u8, json.textAt(args, "path"))
		else
			try std.fmt.allocPrint(allocator, "{s}/shot-{d}.png", .{ vm.dir, fmt.nowMs(self.io) });

		if (vm.gl or vm.sandbox) {
			if (self.guestScreenshot(vm, path, allocator)) |_| {
				return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\"}}", .{path});
			} else |_| {}
		}

		const client = vm.qmp orelse return error.NotRunning;

		var body: std.Io.Writer.Allocating = .init(allocator);
		const writer = &body.writer;
		try writer.writeAll("{\"filename\":");
		try std.json.Stringify.encodeJsonString(path, .{}, writer);
		try writer.writeAll(",\"format\":\"png\"}");

		_ = client.execute(allocator, "screendump", body.written()) catch {
			var fallback: std.Io.Writer.Allocating = .init(allocator);
			try fallback.writer.writeAll("{\"filename\":");
			try std.json.Stringify.encodeJsonString(path, .{}, &fallback.writer);
			try fallback.writer.writeAll("}");
			_ = client.execute(allocator, "screendump", fallback.written()) catch return error.ScreenshotFailed;
		};

		return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\"}}", .{path});
	}

	fn guestExec(self: *Vms, cid: u32, argv: []const []const u8, allocator: Allocator) !vsock.Result {
		return guest.exec(self.io, allocator, self.targetOf(cid), argv);
	}

	fn guestState(self: *Vms, cid: u32, allocator: Allocator) ![]u8 {
		return guest.state(self.io, allocator, self.targetOf(cid));
	}

	fn pushVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		const path = json.textAt(args, "path");
		const to = if (json.textAt(args, "to").len > 0) json.textAt(args, "to") else path;
		return guest.push(self.io, allocator, self.targetOf(cid), path, to);
	}

	fn pullVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		const path = json.textAt(args, "path");
		const raw_to = json.textAt(args, "to");
		if (std.mem.indexOf(u8, raw_to, "..") != null) return error.BadPath;
		const to = try self.landing(allocator, raw_to);
		return guest.pull(self.io, allocator, self.targetOf(cid), path, to);
	}

	/// `record start` runs wf-recorder at 60 fps inside the guest or sandbox; `record stop [to]`
	/// ends it, pulls the video and writes `<video>.trace` (time, mean luma, mean change from the
	/// previous frame), and returns frames, fps, the luma range, flashes and stalls.
	fn recordVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const action = json.textAt(args, "action");
		const guest_file = "/tmp/yudae-rec.mp4";

		if (std.mem.eql(u8, action, "start")) {
			const command = guest.environment ++ "pkill -INT -f 'wf-recorder.*yudae-rec' ; rm -f " ++ guest_file ++ "; " ++
				"setsid wf-recorder -y -r 60 -f " ++ guest_file ++ " >/tmp/yudae-rec.log 2>&1 </dev/null & sleep 0.6; " ++
				"pgrep -f 'wf-recorder.*yudae-rec' >/dev/null || { tail -3 /tmp/yudae-rec.log; exit 1; }";
			const started = try self.call("exec", try execArgs(allocator, name, command), allocator);
			if (json.integer(json.field((try json.parse(allocator, started)).value, "code")) != 0) return error.RecordFailed;
			return allocator.dupe(u8, "{\"recording\":true}");
		}
		if (!std.mem.eql(u8, action, "stop")) return error.MissingArgs;

		const stop = "pkill -INT -f 'wf-recorder.*yudae-rec'; for i in $(seq 50); do pgrep -f 'wf-recorder.*yudae-rec' >/dev/null || break; sleep 0.1; done; test -s " ++ guest_file;
		const stopped = try self.call("exec", try execArgs(allocator, name, stop), allocator);
		if (json.integer(json.field((try json.parse(allocator, stopped)).value, "code")) != 0) return error.NoRecording;

		const to = if (json.textAt(args, "to").len > 0)
			try allocator.dupe(u8, json.textAt(args, "to"))
		else
			try std.fmt.allocPrint(allocator, "{s}/shots/{s}/rec-{d}.mp4", .{ xdg.runsDir(self.io, allocator), name, fmt.nowMs(self.io) });

		var pull: std.Io.Writer.Allocating = .init(allocator);
		try pull.writer.writeAll("{\"name\":");
		try std.json.Stringify.encodeJsonString(name, .{}, &pull.writer);
		try pull.writer.writeAll(",\"path\":\"" ++ guest_file ++ "\",\"to\":");
		try std.json.Stringify.encodeJsonString(to, .{}, &pull.writer);
		try pull.writer.writeAll("}");
		_ = try self.call("pull", (try json.parse(allocator, pull.written())).value, allocator);

		const absolute = try self.landing(allocator, to);
		const luma = try self.frameStat(allocator, absolute, "signalstats");
		const diff = try self.frameStat(allocator, absolute, "tblend=all_mode=difference,signalstats");
		const trace = try recording.trace(allocator, luma, diff);
		try proc.writeFile(self.io, try std.fmt.allocPrint(allocator, "{s}.trace", .{absolute}), trace.lines);
		return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"trace\":\"{s}.trace\",{s}}}", .{ absolute, absolute, trace.summary });
	}

	/// Mean luma per frame of `video` after `filter`, from ffmpeg's metadata printer.
	fn frameStat(self: *Vms, allocator: Allocator, video: []const u8, filter: []const u8) ![]const recording.Sample {
		const out = try std.fmt.allocPrint(allocator, "{s}.stat", .{video});
		defer std.Io.Dir.cwd().deleteFile(self.io, out) catch {};
		const graph = try std.fmt.allocPrint(allocator, "{s},metadata=print:key=lavfi.signalstats.YAVG:file={s}", .{ filter, out });
		const result = try exec.run(self.io, allocator, &.{ "ffmpeg", "-v", "error", "-i", video, "-vf", graph, "-f", "null", "-" });
		if (result.code != 0) return error.AnalyseFailed;
		return recording.parse(allocator, try proc.readFile(self.io, allocator, out));
	}

	fn uiTreeVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;

		const state = try self.guestState(cid, allocator);
		const command =
			guest.environment ++
			"hyprctl -j clients";

		const clients = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch null;
		var tree: []const u8 = "[]";

		if (clients) |value| {
			const trimmed = std.mem.trim(u8, value.out, " \r\n");
			if (value.code == 0 and trimmed.len > 0 and (trimmed[0] == '[' or trimmed[0] == '{')) tree = trimmed;
		}

		var out: std.Io.Writer.Allocating = .init(allocator);
		const writer = &out.writer;
		try writer.writeAll("{\"state\":");
		try writer.writeAll(state);
		try writer.writeAll(",\"clients\":");
		try writer.writeAll(tree);
		try writer.writeAll("}");
		return out.written();
	}

	fn scenarioVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "scenario");
		if (name.len == 0) return error.MissingArgs;

		const repo = proc.repo(self.io, self.allocator);
		const path = try std.fs.path.join(allocator, &.{ repo, "vm", "scenarios", try std.fmt.allocPrint(allocator, "{s}.json", .{name}) });
		const body = proc.readFile(self.io, allocator, path) catch return error.ScenarioMissing;
		return scenario.run(self.io, allocator, .{ .context = self, .callFn = callErased }, xdg.runsDir(self.io, allocator), name, args, body);
	}

	fn callErased(context: *anyopaque, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const self: *Vms = @ptrCast(@alignCast(context));
		return self.call(method, args, allocator);
	}

	pub const Identity = struct { human: bool, sandbox: bool, epoch: u64 };

	pub fn identity(self: *Vms, name: []const u8) ?Identity {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		var hash = std.hash.Wyhash.init(vm.cid);
		hash.update(vm.name);
		hash.update(vm.controller);
		hash.update(std.mem.asBytes(&vm.pid));
		hash.update(std.mem.asBytes(&vm.init_pid));
		hash.update(std.mem.asBytes(&vm.takeovers));
		return .{ .human = std.mem.eql(u8, vm.controller, "human"), .sandbox = vm.sandbox, .epoch = hash.final() };
	}

	fn humanHolds(self: *Vms, name: []const u8) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return false;
		return std.mem.eql(u8, vm.controller, "human");
	}

	fn selectVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (name.len == 0) return error.MissingArgs;

		const vm = try self.lockVm(name);
		self.allocator.free(self.selected);
		self.selected = try self.allocator.dupe(u8, vm.name);
		self.mutex.unlock(self.io);

		self.hub.publish();
		return allocator.dupe(u8, "{}");
	}

	fn agentVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (name.len == 0) return error.MissingArgs;

		const vm = try self.lockVm(name);
		const harness = json.textAt(args, "harness");
		const session = json.textAt(args, "session");
		const now = fmt.nowMs(self.io);
		const Joined = struct {
			harness: []u8,
			name: []u8,
		};
		var joined: ?Joined = null;
		defer if (joined) |note| {
			self.allocator.free(note.harness);
			self.allocator.free(note.name);
		};

		if (harness.len > 0) {
			self.allocator.free(vm.harness);
			vm.harness = try self.allocator.dupe(u8, harness);
		}
		if (session.len > 0) {
			const changed = !std.mem.eql(u8, vm.session, session);
			self.allocator.free(vm.session);
			vm.session = try self.allocator.dupe(u8, session);

			if (self.titles) |source| {
				const title = source.run(source.ctx, self.allocator, session) catch null;
				if (title) |value| {
					self.allocator.free(vm.session_title);
					vm.session_title = value;
				}
			}

			if (changed) {
				const app = self.allocator.dupe(u8, vm.harness) catch null;
				if (app) |value| {
					const vm_name = self.allocator.dupe(u8, vm.name) catch null;
					if (vm_name) |text| {
						joined = .{ .harness = value, .name = text };
					} else {
						self.allocator.free(value);
					}
				}
			}
		}
		if (vm.agent_since_ms == 0) vm.agent_since_ms = now;
		vm.last_call_ms = now;
		self.touchUsed(vm, now);
		self.mutex.unlock(self.io);

		if (joined) |note| self.notify("vm", note.harness, "Agent joined a VM", note.name);
		self.hub.publish();

		return allocator.dupe(u8, "{}");
	}

	fn viewVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		vm.controller = "human";
		vm.takeovers += 1;
		self.touchUsed(vm, fmt.nowMs(self.io));
		self.allocator.free(self.selected);
		self.selected = try self.allocator.dupe(u8, vm.name);
		const cid = vm.cid;
		const off = vm.tier == .off;
		self.mutex.unlock(self.io);

		if (off) _ = try self.startVm(args, allocator);

		_ = audio.passthrough(self.io, self.allocator, true);
		self.audio_since_ms = fmt.nowMs(self.io);
		self.setGuestMode(cid, 2560, 1440, "1.6667");

		self.hub.publish();

		self.syncDesktop();
		self.applyDesktop(cid);

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"human\"}}", .{vm.name});
	}

	fn guiVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const app = json.textAt(args, "app");
		if (name.len == 0 or app.len == 0) return error.MissingArgs;
		if (!validName(app)) return error.BadName;

		const cid = self.cidOf(name) orelse return error.NotFound;
		const env =
			"export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(for d in $(ls -t /run/user/1000/hypr); do [ -S /run/user/1000/hypr/$d/.socket.sock ] && echo $d && break; done); ";

		const command = try std.fmt.allocPrint(allocator, "{s}setsid {s} >/tmp/{s}.log 2>&1 &", .{ env, app, app });

		const result = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch return error.GuestUnreachable;
		if (result.code != 0) return error.AppFailed;

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"app\":\"{s}\"}}", .{ name, app });
	}

	fn configVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (name.len == 0) return error.MissingArgs;

		const cores = json.integer(json.field(args, "cores"));
		const mem = json.integer(json.field(args, "mem"));
		if (cores == 0 and mem == 0) return error.MissingArgs;
		if (cores != 0 and (cores < 1 or cores > 32)) return error.BadValue;
		if (mem != 0 and (mem < 512 or mem > 65536)) return error.BadValue;

		const vm = try self.lockVm(name);

		if (cores > 0) vm.cores = @intCast(cores);
		if (mem > 0) vm.mem_mb = @intCast(mem);
		if (vm.sandbox) if (vm.cgroup) |group| group.limit(self.io, self.allocator, vm.mem_mb, vm.cores) catch {};
		self.writeMeta(vm);

		const reply = std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cores\":{d},\"memMb\":{d}}}", .{ vm.name, vm.cores, vm.mem_mb }) catch {
			self.mutex.unlock(self.io);
			return error.OutOfMemory;
		};
		self.mutex.unlock(self.io);
		self.hub.publish();

		return reply;
	}

	fn scrollVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		var steps: std.ArrayList(stepsmod.Step) = .empty;
		const at = [2]f64{ json.numberAt(args, "x"), json.numberAt(args, "y") };
		if (at[0] > 0 or at[1] > 0) try stepsmod.move(allocator, &steps, at);
		const dx = json.integer(json.field(args, "dx"));
		const dy = json.integer(json.field(args, "dy"));
		try stepsmod.scroll(allocator, &steps, dx, dy);
		try self.sendSteps(args, steps.items, allocator);
		return std.fmt.allocPrint(allocator, "{{\"scrolled\":{d}}}", .{@min(20, @max(@abs(dx), @abs(dy)))});
	}


	fn uiVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const action = json.textAt(args, "action");
		const cid = self.cidOf(name) orelse return error.NotFound;

		const glyph = if (std.mem.eql(u8, action, "clipboard"))
			"clipboard"
		else if (std.mem.eql(u8, action, "windows"))
			"windows"
		else
			"launcher";

		const command = try std.fmt.allocPrint(allocator, guest.environment ++
			"hyprctl dispatch 'hl.dsp.event(\"dome-shell {s}\")'", .{glyph});

		const result = try self.guestExec(cid, &.{ "sh", "-lc", command }, allocator);
		if (result.code != 0) return error.UiFailed;

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"action\":\"{s}\"}}", .{ name, action });
	}

	fn releaseVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		const vm = try self.lockVm(name);
		vm.controller = "agent";
		const cid = vm.cid;

		if (vm.tier == .warm or vm.tier == .parked) {
			if (vm.qmp) |client| {
				client.balloon(tiers.fullBytes(vm.mem_mb)) catch {};
				_ = client.execute(null, "cont", null) catch {};
			}
			vm.tier = .hot;
		}

		self.allocator.free(self.selected);
		self.selected = try self.allocator.dupe(u8, "");
		_ = audio.passthrough(self.io, self.allocator, false);
		self.mutex.unlock(self.io);

		self.captureThumb(vm);
		self.setGuestMode(cid, 1536, 864, "1");
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"agent\"}}", .{vm.name});
	}

	fn keyVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const list = json.listAt(args, "keys");
		if (list.len == 0) return error.MissingArgs;
		const names = try allocator.alloc([]const u8, list.len);
		for (list, names) |item, *name| name.* = json.text(item);
		var steps: std.ArrayList(stepsmod.Step) = .empty;
		try stepsmod.chord(allocator, &steps, names, json.integer(json.field(args, "hold")));
		try self.sendSteps(args, steps.items, allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}


	fn typeVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const body = json.textAt(args, "text");
		var steps: std.ArrayList(stepsmod.Step) = .empty;
		try stepsmod.text(allocator, &steps, body);
		try self.sendSteps(args, steps.items, allocator);
		return std.fmt.allocPrint(allocator, "{{\"typed\":{d}}}", .{try std.unicode.utf8CountCodepoints(body)});
	}


	fn clickVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		var steps: std.ArrayList(stepsmod.Step) = .empty;
		try stepsmod.move(allocator, &steps, .{ json.numberAt(args, "x"), json.numberAt(args, "y") });
		try stepsmod.click(allocator, &steps, buttonOf(args), 1);
		try self.sendSteps(args, steps.items, allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}


	fn moveVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		try self.sendSteps(args, &.{.{ .move = .{ json.numberAt(args, "x"), json.numberAt(args, "y") } }}, allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}


	fn dragVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		var steps: std.ArrayList(stepsmod.Step) = .empty;
		try stepsmod.drag(allocator, &steps, .{ json.numberAt(args, "x"), json.numberAt(args, "y") }, .{ json.numberAt(args, "toX"), json.numberAt(args, "toY") }, json.integer(json.field(args, "steps")), buttonOf(args));
		try self.sendSteps(args, steps.items, allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn inputVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		try self.sendSteps(args, try stepsmod.parse(allocator, json.listAt(args, "steps")), allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn sendSteps(self: *Vms, args: json.Value, steps: []const stepsmod.Step, allocator: Allocator) !void {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		if (self.sandboxCid(name)) |cid| return self.guestSteps(cid, steps, allocator);
		const client = self.qmpOf(name) orelse return error.NotRunning;
		for (steps) |step| if (step == .text) for (step.text) |char| if (keys.keyOf(char) == null) {
			return self.guestSteps(self.cidOf(name) orelse return error.NotFound, steps, allocator);
		};
		var screen = [2]u32{ 2560, 1440 };
		for (steps) |step| if (step == .move) {
			const cid = self.cidOf(name) orelse return error.NotFound;
			screen = guest.screenSize(self.io, allocator, self.targetOf(cid), guest.env(false)) catch screen;
			break;
		};
		var machine: Machine = .{ .vms = self, .client = client, .allocator = allocator, .screen = screen };
		defer machine.letGo();
		for (steps) |step| try machine.run(step, if (humanRequest(args)) "" else name);
	}


	fn waitVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const until = json.textAt(args, "until");
		const timeout = if (json.integer(json.field(args, "timeout")) > 0) json.integer(json.field(args, "timeout")) else 30000;
		const cid = self.cidOf(name) orelse return error.NotFound;
		return guest.wait(self.io, allocator, self.targetOf(cid), until, timeout);
	}

	fn snapshotVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const tag = json.textAt(args, "tag");
		if (tag.len == 0) return error.MissingArgs;

		const disk = self.diskOf(name) orelse return error.NotFound;

		if (self.tierOf(name) != .off) {
			const client = self.qmpOf(name) orelse return error.NotRunning;
			const body = try std.fmt.allocPrint(allocator, "{{\"device\":\"disk0\",\"name\":\"{s}\"}}", .{tag});
			_ = client.execute(allocator, "blockdev-snapshot-internal-sync", body) catch return error.SnapshotFailed;
			return allocator.dupe(u8, "{\"ok\":true,\"live\":true}");
		}

		const result = try exec.run(self.io, allocator, &.{ "qemu-img", "snapshot", "-c", tag, disk });
		defer result.deinit(allocator);

		if (result.code != 0) return error.SnapshotFailed;
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn restoreVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const tag = json.textAt(args, "tag");
		if (tag.len == 0) return error.MissingArgs;

		const disk = self.diskOf(name) orelse return error.NotFound;
		if (self.tierOf(name) != .off) return error.MustStop;

		const result = try exec.run(self.io, allocator, &.{ "qemu-img", "snapshot", "-a", tag, disk });
		defer result.deinit(allocator);

		if (result.code != 0) return error.SnapshotFailed;
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn forkVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = json.textAt(args, "name");
		const from = json.textAt(args, "from");
		if (!validName(name)) return error.BadName;

		const source = try self.lockVm(from);
		if (self.findLocked(name) != null) {
			self.mutex.unlock(self.io);
			return error.NameTaken;
		}

		const cores = source.cores;
		const mem = source.mem_mb;
		const gl = source.gl;
		const net = try self.allocator.dupe(u8, source.net_policy);
		const repo_share = source.repo_share;
		const shares = try copyShares(self.allocator, source.shares);
		const source_disk = try self.allocator.dupe(u8, source.disk);
		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);

		const dir = try self.runDir(name);
		try std.Io.Dir.cwd().createDirPath(self.io, dir);
		const target = try std.fs.path.join(self.allocator, &.{ dir, "disk.qcow2" });

		try images.copy(self.io, allocator, source_disk, target);

		const vm = try self.allocator.create(Vm);
		vm.* = try Vm.init(self.allocator, self.io, .{
			.name = name,
			.dir = dir,
			.disk = target,
			.agent = "agent",
			.cid = cid,
			.cores = cores,
			.mem_mb = mem,
			.gl = gl,
			.net_policy = net,
			.repo_share = repo_share,
			.shares = shares,
			.destroy_ms = idleDestroyDefault(),
		});

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"from\":\"{s}\",\"cid\":{d}}}", .{ name, from, cid });
	}

	fn isSandbox(self: *Vms, name: []const u8) bool {
		return self.sandboxCid(name) != null;
	}

	fn sandboxCid(self: *Vms, name: []const u8) ?u32 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		return if (vm.sandbox) vm.cid else null;
	}

	/// Guests answer on vsock; a sandbox answers on its own daemon's socket.
	fn targetOf(self: *Vms, cid: u32) vsock.Target {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		for (self.list.items) |vm| {
			if (vm.cid != cid) continue;
			if (vm.sandbox) return .{ .path = vm.socket };
			if (vm.key) |key| return .{ .keyed = .{ .cid = cid, .key = key } };
		}
		return .{ .cid = cid };
	}

	fn sandboxSocket(self: *Vms, name: []const u8) ![]u8 {
		const sandbox_dir = try sandbox.dir(self.allocator, proc.runtimeDir(self.io, self.allocator), name);
		defer self.allocator.free(sandbox_dir);
		return sandbox.socket(self.allocator, sandbox_dir);
	}

	fn repoOf(self: *Vms, vm: *const Vm) []const u8 {
		return if (vm.repo.len > 0) vm.repo else proc.repo(self.io, self.allocator);
	}

	fn moveCheckout(self: *Vms, vm: *Vm, args: json.Value, allocator: Allocator) !void {
		const repo = try sandbox.checkout(self.io, allocator, json.textAt(args, "cwd")) orelse return;
		if (std.mem.eql(u8, repo, self.repoOf(vm))) return;
		if (vm.tier != .off) return error.OtherCheckout;
		const next = try self.allocator.dupe(u8, repo);
		self.allocator.free(vm.repo);
		vm.repo = next;
	}

	fn createSandbox(self: *Vms, name: []const u8, cid: u32, args: json.Value, allocator: Allocator) ![]u8 {
		const vm = try self.allocator.create(Vm);
		vm.* = try Vm.init(self.allocator, self.io, .{
			.name = name,
			.dir = try self.runDir(name),
			.disk = try self.allocator.dupe(u8, ""),
			.agent = json.textAt(args, "agent"),
			.harness = json.textAt(args, "harness"),
			.session = json.textAt(args, "session"),
			.cid = cid,
			.cores = @intCast(std.math.clamp(json.integer(json.field(args, "cores")), 0, 32)),
			.mem_mb = @intCast(std.math.clamp(json.integer(json.field(args, "mem")), 0, 65536)),
			.sandbox = true,
			.socket = try self.sandboxSocket(name),
			.destroy_ms = destroyIdleOf(args),
		});
		try self.moveCheckout(vm, args, allocator);

		const from = json.textAt(args, "from");
		if (from.len > 0) {
			const source = self.sandboxDir(from) orelse return error.NotFound;
			try self.copyUpper(source, vm.dir, allocator);
		}

		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);
		const marker = try std.fs.path.join(allocator, &.{ vm.dir, "dev" });
		if (json.flag(args, "dev")) try proc.writeFile(self.io, marker, "") else std.Io.Dir.cwd().deleteFile(self.io, marker) catch {};

		self.bootVm(vm) catch |err| {
			self.cleanupVm(vm);
			return err;
		};

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		if (vm.harness.len > 0) self.notify("vm", vm.harness, "Agent created a VM", vm.name);
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d},\"backend\":\"sandbox\"}}", .{ vm.name, vm.cid, vm.pid });
	}

	fn bootSandbox(self: *Vms, vm: *Vm) !void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const runtime = proc.runtimeDir(self.io, allocator);
		const display = proc.env(self.io, allocator, "WAYLAND_DISPLAY") orelse "";
		const wayland = if (sandbox.waylandLive(self.io, allocator, runtime, display)) display else "";
		const host_view = wayland.len > 0;
		const sandbox_dir = try sandbox.dir(allocator, runtime, vm.name);

		std.Io.Dir.cwd().deleteTree(self.io, sandbox_dir) catch {};
		try std.Io.Dir.cwd().createDirPath(self.io, sandbox_dir);
		const dir_z = try allocator.dupeSentinel(u8, sandbox_dir, 0);
		_ = std.os.linux.chmod(dir_z.ptr, 0o700);
		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);

		const repo = std.Io.Dir.cwd().realPathFileAlloc(self.io, self.repoOf(vm), allocator) catch return error.NoCheckout;
		const bin = if (proc.exists(self.io, try std.fs.path.join(allocator, &.{ vm.dir, "dev" }))) try self.devBin(allocator, vm.dir, repo) else "";
		var env: std.ArrayList([2][]const u8) = .empty;
		for (sandbox.passed_env) |key| if (proc.env(self.io, allocator, key)) |value| try env.append(allocator, .{ key, value });
		const settings = proc.readFile(self.io, allocator, xdg.stateFile(self.io, allocator, "settings.lua")) catch "";
		const paths: sandbox.Paths = .{
			.name = vm.name,
			.repo = repo,
			.home = proc.home(self.io, allocator),
			.homes = .{ proc.stateHome(self.io, allocator), proc.cacheHome(self.io, allocator), proc.configHome(self.io, allocator), proc.dataHome(self.io, allocator) },
			.runtime = runtime,
			.wayland = wayland,
			.dir = sandbox_dir,
			.state = vm.dir,
			.bin = bin,
			.path = proc.env(self.io, allocator, "PATH") orelse "/usr/local/bin:/usr/bin",
			.kwin = vmhost.tool(self.io, allocator, .kwin) orelse "",
			.wallpaper = strmod.luaString(settings, "wallpaper") orelse "",
			.env = env.items,
		};
		const argv = try sandbox.argv(self.io, allocator, paths);
		try sandbox.prepare(self.io, allocator, paths);

		const group = cgroup.Cgroup.create(self.io, self.allocator, vm.name, vm.mem_mb, vm.cores) catch null;
		vm.cgroup = group;
		if (group) |value| value.freeze(self.io, allocator, false, "Hyprland");
		const spawn_argv = if (group) |value| try std.mem.concat(allocator, []const u8, &.{ &.{ "sh", "-c", "echo $$ > \"$0/cgroup.procs\" && exec \"$@\"", value.path }, argv }) else argv;

		if (host_view) hostRule(self.io, allocator, true);
		defer if (host_view) hostRule(self.io, allocator, false);

		try self.startSandbox(vm, spawn_argv);

		if (host_view) {
			var attempt: usize = 0;
			while (attempt < 200) : (attempt += 1) {
				if (sandboxWindow(self.io, allocator, vm.init_pid) != 0) break;
				sleep.ms(50);
			}
		}

		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
		self.writeMeta(vm);
	}

	/// `--dev`: `<run dir>/bin/yudaemond` and `yudae` point at the repo's `target/bin/daemon/yudaemond`, first
	/// on the sandbox's PATH, so the sandbox runs the daemon as built, with its `target/bin/lib` shim.
	fn devBin(self: *Vms, allocator: Allocator, run_dir: []const u8, repo: []const u8) ![]const u8 {
		const built = try std.fs.path.join(allocator, &.{ repo, "target", "bin", "daemon", "yudaemond" });
		if (!proc.exists(self.io, built)) return error.NoDaemonBuild;
		const bin = try std.fs.path.join(allocator, &.{ run_dir, "bin" });
		try std.Io.Dir.cwd().createDirPath(self.io, bin);
		for ([_][]const u8{ "yudaemond", "yudae" }) |link| {
			const at = try std.fs.path.join(allocator, &.{ bin, link });
			std.Io.Dir.cwd().deleteFile(self.io, at) catch {};
			try std.Io.Dir.cwd().symLink(self.io, built, at, .{});
		}
		return bin;
	}

	fn sandboxDir(self: *Vms, name: []const u8) ?[]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const vm = self.findLocked(name) orelse return null;
		return if (vm.sandbox) vm.dir else null;
	}

	/// Copies `<from>/upper` to `<to>/upper`, reflinked where the filesystem can.
	fn copyUpper(self: *Vms, from: []const u8, to: []const u8, allocator: Allocator) !void {
		const source = try std.fs.path.join(allocator, &.{ from, "upper" });
		const target = try std.fs.path.join(allocator, &.{ to, "upper" });
		std.Io.Dir.cwd().deleteTree(self.io, target) catch {};
		try std.Io.Dir.cwd().createDirPath(self.io, to);
		if (!proc.exists(self.io, source)) return;

		const result = try exec.run(self.io, allocator, &.{ "cp", "-a", "--reflink=auto", source, target });
		if (result.code != 0) return error.CopyFailed;
	}

	/// A snapshot copies the overlays' upper dirs; a running sandbox is frozen
	/// for the copy so it is consistent.
	fn sandboxSnapshot(self: *Vms, name: []const u8, tag: []const u8, allocator: Allocator) ![]u8 {
		if (!validName(tag)) return error.BadName;
		const dir = self.sandboxDir(name) orelse return error.NotFound;

		const vm = try self.lockVm(name);
		const group = if (vm.tier == .hot) vm.cgroup else null;
		self.mutex.unlock(self.io);

		if (group) |value| value.freeze(self.io, allocator, true, "Hyprland");
		defer if (group) |value| value.freeze(self.io, allocator, false, "Hyprland");

		try self.copyUpper(dir, try std.fs.path.join(allocator, &.{ dir, "snapshots", tag }), allocator);
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn sandboxRestore(self: *Vms, name: []const u8, tag: []const u8, allocator: Allocator) ![]u8 {
		if (!validName(tag)) return error.BadName;
		const dir = self.sandboxDir(name) orelse return error.NotFound;
		if (self.tierOf(name) != .off) return error.MustStop;

		const snapshot = try std.fs.path.join(allocator, &.{ dir, "snapshots", tag });
		if (!proc.exists(self.io, snapshot)) return error.NotFound;

		try self.copyUpper(snapshot, dir, allocator);
		self.clearWork(dir);
		return allocator.dupe(u8, "{\"ok\":true}");
	}

	/// Like a VM fork: a new, stopped sandbox carrying a copy of the source's
	/// overlays.
	fn sandboxFork(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = json.textAt(args, "name");
		const from = json.textAt(args, "from");
		if (!validName(name)) return error.BadName;
		const source = self.sandboxDir(from) orelse return error.NotFound;

		self.mutex.lockUncancelable(self.io);
		if (self.findLocked(name) != null) {
			self.mutex.unlock(self.io);
			return error.NameTaken;
		}
		const repo: []const u8 = if (self.findLocked(from)) |vm| vm.repo else "";
		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);

		const vm = try self.allocator.create(Vm);
		vm.* = try Vm.init(self.allocator, self.io, .{
			.name = name,
			.dir = try self.runDir(name),
			.disk = try self.allocator.dupe(u8, ""),
			.agent = "agent",
			.cid = cid,
			.cores = 0,
			.mem_mb = 0,
			.sandbox = true,
			.socket = try self.sandboxSocket(name),
			.destroy_ms = idleDestroyDefault(),
		});

		if (repo.len > 0) vm.repo = try self.allocator.dupe(u8, repo);

		try self.copyUpper(source, vm.dir, allocator);
		self.writeMeta(vm);

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"from\":\"{s}\",\"cid\":{d}}}", .{ name, from, cid });
	}

	fn startSandbox(self: *Vms, vm: *Vm, argv: []const []const u8) !void {
		var attempt: usize = 0;
		while (!try self.spawnSandbox(vm, argv)) : (attempt += 1) {
			if (attempt == 40) return error.SandboxSpawnFailed;
			sleep.ms(50);
		}
	}

	fn spawnSandbox(self: *Vms, vm: *Vm, argv: []const []const u8) !bool {
		var child = exec.spawn(self.io, .{ .argv = argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.SandboxSpawnFailed;
		const pid = child.id orelse 0;

		var attempt: usize = 0;
		while (attempt < 100 and proc.running(self.io, self.allocator, pid)) : (attempt += 1) {
			const init_pid = sandbox.initPid(self.io, self.allocator, pid);
			if (init_pid > 0 and sandbox.initPid(self.io, self.allocator, init_pid) > 0) {
				vm.pid = pid;
				vm.init_pid = init_pid;
				vm.qemu_child = child;
				return true;
			}
			sleep.ms(20);
		}
		if (attempt == 100) std.posix.kill(pid, std.posix.SIG.KILL) catch {};
		_ = child.wait(self.io) catch {};
		return if (attempt == 100) error.SandboxSpawnFailed else false;
	}

	fn stopSandbox(self: *Vms, vm: *Vm) void {
		if (!vm.sandbox) return;

		if (vm.cgroup) |group| group.freeze(self.io, self.allocator, false, "Hyprland");
		const init_pid = if (vm.init_pid > 0) vm.init_pid else sandbox.initPid(self.io, self.allocator, vm.pid);
		if (init_pid > 0) std.posix.kill(init_pid, std.posix.SIG.KILL) catch {};
		if (vm.pid > 0) std.posix.kill(vm.pid, std.posix.SIG.KILL) catch {};
		vm.init_pid = 0;

		if (vm.qemu_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.qemu_child = null;
		}
		self.clearWork(vm.dir);

		const sandbox_dir = sandbox.dir(self.allocator, proc.runtimeDir(self.io, self.allocator), vm.name) catch return;
		defer self.allocator.free(sandbox_dir);
		std.Io.Dir.cwd().deleteTree(self.io, sandbox_dir) catch {};
	}

	/// overlayfs leaves mode 000 `work/<name>/work` dirs that deleteTree
	/// cannot open.
	fn clearWork(self: *Vms, dir: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const work = std.fs.path.join(allocator, &.{ dir, "work" }) catch return;
		if (!proc.exists(self.io, work)) return;
		if (exec.run(self.io, allocator, &.{ "chmod", "-R", "u+rwx", work })) |result| result.deinit(allocator) else |_| {}
		std.Io.Dir.cwd().deleteTree(self.io, work) catch {};
	}

	fn sandboxRun(self: *Vms, cid: u32, argv: []const []const u8, allocator: Allocator) !void {
		const result = self.guestExec(cid, argv, allocator) catch return error.GuestUnreachable;
		if (result.code != 0) return error.InputFailed;
	}

	fn guestSteps(self: *Vms, cid: u32, steps: []const stepsmod.Step, allocator: Allocator) !void {
		const result = self.guestExec(cid, &.{ "yudaemond", "input", try inputmod.encode(allocator, steps) }, allocator) catch return error.GuestUnreachable;
		if (result.code != 0) return error.InputFailed;
	}


	/// The sandbox's nested Hyprland is one window on the host: view moves it
	/// onto the active workspace and focuses it, release hides it again.
	fn sandboxView(self: *Vms, name: []const u8, show: bool, allocator: Allocator) ![]u8 {
		const vm = try self.lockVm(name);
		vm.controller = if (show) "human" else "agent";
		if (show) vm.takeovers += 1;
		self.touchUsed(vm, fmt.nowMs(self.io));
		const init_pid = vm.init_pid;
		self.mutex.unlock(self.io);

		const window_pid = sandboxWindow(self.io, allocator, init_pid);
		if (window_pid == 0) return error.SandboxWindowMissing;

		const lua = if (show)
			try std.fmt.allocPrint(allocator, "local ws = hl.get_active_workspace() for _, w in ipairs(hl.get_windows()) do if w.pid == {d} then hl.dispatch(hl.dsp.window.move({{ window = w, workspace = ws.id, follow = false }})) hl.dispatch(hl.dsp.focus({{ window = w }})) end end", .{window_pid})
		else
			try std.fmt.allocPrint(allocator, "for _, w in ipairs(hl.get_windows()) do if w.pid == {d} then hl.dispatch(hl.dsp.window.move({{ window = w, workspace = \"special:yudae-sandbox\", follow = false }})) end end", .{window_pid});

		const moved = try hypr.ctl(self.io, allocator, &.{ "eval", lua });
		if (moved.code != 0) return error.SandboxViewFailed;
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"{s}\",\"backend\":\"sandbox\"}}", .{ name, if (show) "human" else "agent" });
	}

	/// The sandbox shares the host filesystem; its /tmp and overlays are
	/// reached through the namespace init's root.
	fn sandboxCopy(self: *Vms, args: json.Value, push: bool, allocator: Allocator) ![]u8 {
		const vm = try self.lockVm(json.textAt(args, "name"));
		const init_pid = vm.init_pid;
		self.mutex.unlock(self.io);
		if (init_pid == 0) return error.NotRunning;

		const path = json.textAt(args, "path");
		const raw_to = json.textAt(args, "to");

		if (push) {
			const to = if (raw_to.len > 0) raw_to else path;
			if (!guest.safePath(to)) return error.BadPath;
			const body = try proc.readFile(self.io, allocator, path);
			try proc.writeFile(self.io, try sandbox.hostPath(allocator, init_pid, to), body);
			return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, body.len });
		}

		if (std.mem.indexOf(u8, raw_to, "..") != null) return error.BadPath;
		const to = try self.landing(allocator, raw_to);
		if (!guest.safePath(path) or !guest.safePath(to)) return error.BadPath;

		const body = try proc.readFile(self.io, allocator, try sandbox.hostPath(allocator, init_pid, path));
		try proc.writeFile(self.io, to, body);
		return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, body.len });
	}

	fn listJson(self: *Vms, allocator: Allocator) ![]u8 {
		var out: std.Io.Writer.Allocating = .init(allocator);
		const writer = &out.writer;

		writer.writeAll("[") catch return error.OutOfMemory;

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		for (self.list.items, 0..) |vm, index| {
			if (index > 0) try writer.writeAll(",");
			try writer.print("{{\"name\":\"{s}\",\"tier\":\"{s}\",\"cid\":{d},\"pid\":{d},\"cores\":{d},\"memMb\":{d},\"gl\":{s},\"backend\":\"{s}\"}}", .{
				vm.name,
				@tagName(vm.tier),
				vm.cid,
				vm.pid,
				vm.cores,
				vm.mem_mb,
				if (vm.gl) "true" else "false",
				backendOf(vm),
			});
		}

		try writer.writeAll("]");
		return out.written();
	}

	fn vmName(self: *Vms, args: json.Value) ![]const u8 {
		const name = json.textAt(args, "name");
		if (name.len > 0) return name;

		const session = json.textAt(args, "session");
		if (session.len > 0) return session;

		return std.fmt.allocPrint(self.allocator, "vm-{d}", .{fmt.nowMs(self.io)});
	}

	fn memOf(self: *Vms, args: json.Value) u32 {
		const value = json.integer(json.field(args, "mem"));
		if (value <= 0) return @min(2048, self.limit.mem_mb);
		return @intCast(@min(@as(i64, self.limit.mem_mb), value));
	}

	fn coresOf(self: *Vms, args: json.Value) u32 {
		const value = json.integer(json.field(args, "cores"));
		if (value <= 0) return @min(self.limit.cores, 2);
		return @intCast(@min(@as(i64, self.limit.cores), value));
	}

	fn sampleOf(self: *Vms, vm: *const Vm) cgroup.Sample {
		return if (vm.cgroup) |group| group.sample(self.io, self.allocator) else cgroup.sampleProc(self.io, self.allocator, vm.pid);
	}

	fn usedLocked(self: *Vms) budget.Budget {
		var total: budget.Budget = .{ .mem_mb = 0, .cores = 0 };
		var rss_mb: u64 = 0;
		for (self.list.items) |vm| {
			if (vm.tier == .off) continue;
			const rss_kb = self.sampleOf(vm).rss_kb;
			const held = budget.held(.{ .mem_mb = vm.mem_mb, .cores = vm.cores }, vm.tier == .parked, rss_kb);
			total.mem_mb += held.mem_mb;
			total.cores += held.cores;
			rss_mb += rss_kb / 1024;
		}
		self.limit = budget.detect(self.io, self.allocator, rss_mb);
		return total;
	}

	fn glCountLocked(self: *Vms) u32 {
		var total: u32 = 0;
		for (self.list.items) |vm| {
			if (vm.tier != .off and vm.gl) total += 1;
		}
		return total;
	}

	fn nextCidLocked(self: *Vms) u32 {
		var cid = firstCid(std.os.linux.getuid());
		for (self.list.items) |vm| {
			if (vm.cid >= cid) cid = vm.cid + 1;
		}
		return cid;
	}

	fn lockVm(self: *Vms, name: []const u8) error{NotFound}!*Vm {
		self.mutex.lockUncancelable(self.io);
		return self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
	}

	fn findLocked(self: *Vms, name: []const u8) ?*Vm {
		for (self.list.items) |vm| {
			if (std.mem.eql(u8, vm.name, name)) return vm;
		}
		return null;
	}

	fn read(self: *Vms, name: []const u8, comptime field: []const u8) ?@FieldType(Vm, field) {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		return @field(vm, field);
	}

	fn cidOf(self: *Vms, name: []const u8) ?u32 {
		return self.read(name, "cid");
	}

	fn tierOf(self: *Vms, name: []const u8) Tier {
		return self.read(name, "tier") orelse .off;
	}

	fn diskOf(self: *Vms, name: []const u8) ?[]const u8 {
		return self.read(name, "disk");
	}

	fn qmpOf(self: *Vms, name: []const u8) ?*qmp.Qmp {
		return self.read(name, "qmp") orelse null;
	}

	fn cloneDisk(self: *Vms, name: []const u8, from: []const u8) ![]u8 {
		const source = self.diskOf(from) orelse return error.NotFound;
		const dir = try self.runDir(name);
		try std.Io.Dir.cwd().createDirPath(self.io, dir);

		const target = try std.fs.path.join(self.allocator, &.{ dir, "disk.qcow2" });
		const result = try exec.run(self.io, self.allocator, &.{ "qemu-img", "create", "-f", "qcow2", "-F", "qcow2", "-b", source, target });
		defer result.deinit(self.allocator);

		if (result.code != 0) return error.ForkFailed;
		try images.keepBase(self.io, self.allocator, source, target);
		return target;
	}
};

fn hostZone(io: Io, a: Allocator) []const u8 {
	const written = std.mem.trim(u8, proc.readFile(io, a, "/etc/timezone") catch "", " \r\n");
	if (written.len > 0) return written;
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const len = std.Io.Dir.readLinkAbsolute(io, "/etc/localtime", &buffer) catch return "";
	return a.dupe(u8, zoneOf(buffer[0..len])) catch "";
}

fn zoneOf(link: []const u8) []const u8 {
	const mark = "zoneinfo/";
	const at = std.mem.indexOf(u8, link, mark) orelse return "";
	return link[at + mark.len ..];
}

test "the timezone is what follows zoneinfo in the localtime link" {
	try std.testing.expectEqualStrings("Europe/Paris", zoneOf("/usr/share/zoneinfo/Europe/Paris"));
	try std.testing.expectEqualStrings("UTC", zoneOf("/etc/zoneinfo/UTC"));
	try std.testing.expectEqualStrings("", zoneOf("/nowhere"));
}

fn execArgs(allocator: Allocator, name: []const u8, command: []const u8) !json.Value {
	var out: std.Io.Writer.Allocating = .init(allocator);
	try out.writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(name, .{}, &out.writer);
	try out.writer.writeAll(",\"cmd\":");
	try std.json.Stringify.encodeJsonString(command, .{}, &out.writer);
	try out.writer.writeAll("}");
	return (try json.parse(allocator, out.written())).value;
}

/// The host rule that hides a sandbox's window is on only while one boots,
/// so other nested Hyprland windows are never matched.
fn hostRule(io: Io, allocator: Allocator, enabled: bool) void {
	const lua = if (enabled)
		"if not _G.yudae_sandbox_rule then _G.yudae_sandbox_rule = hl.window_rule({ name = \"yudae-sandbox\", match = { class = \"aquamarine\" }, workspace = \"special:yudae-sandbox silent\", float = true, size = \"1536 864\", no_initial_focus = true, render_unfocused = true }) end _G.yudae_sandbox_rule:set_enabled(true)"
	else
		"if _G.yudae_sandbox_rule then _G.yudae_sandbox_rule:set_enabled(false) end";
	const result = hypr.ctl(io, allocator, &.{ "eval", lua }) catch return;
	result.deinit(allocator);
}

/// The host pid of the sandbox's nested Hyprland window, or 0.
fn sandboxWindow(io: Io, allocator: Allocator, init_pid: i32) i64 {
	const listing = hypr.ctl(io, allocator, &.{ "clients", "-j" }) catch return 0;
	defer listing.deinit(allocator);
	const parsed = json.parse(allocator, listing.out) catch return 0;
	for (json.list(parsed.value)) |client| {
		const pid = json.integer(json.field(client, "pid"));
		if (pid > 0 and sandbox.owns(io, allocator, init_pid, @intCast(pid))) return pid;
	}
	return 0;
}

fn humanRequest(args: json.Value) bool {
	const value = json.field(args, "human") orelse return false;
	return switch (value) {
		.bool => |flag| flag,
		else => false,
	};
}

fn validName(name: []const u8) bool {
	if (name.len == 0 or name.len > 64 or name[0] == '-') return false;

	for (name) |char| {
		if (std.ascii.isAlphanumeric(char)) continue;
		if (char == '-' or char == '_') continue;
		return false;
	}

	return true;
}

const used_save_ms: i64 = 60000;

fn idleDestroyDefault() i64 {
	const raw = std.c.getenv("YUDAE_VM_IDLE_DESTROY_MS") orelse return 86400000;
	return @max(std.fmt.parseInt(i64, std.mem.span(raw), 10) catch 86400000, 0);
}

fn fileMtimeMs(io: Io, path: []const u8) ?i64 {
	const stat = std.Io.Dir.cwd().statFile(io, path, .{}) catch return null;
	return @intCast(@divTrunc(stat.mtime.nanoseconds, std.time.ns_per_ms));
}

fn recoveredUsedMs(alive: bool, recorded: ?i64, mtime_ms: i64, now: i64) i64 {
	if (alive) return now;
	if (recorded) |value| return value;
	return if (mtime_ms > 0 and mtime_ms <= now) mtime_ms else now;
}

fn destroyIdleOf(args: json.Value) i64 {
	if (json.field(args, "destroyIdleMs")) |value| return @max(json.integer(value), 0);
	return idleDestroyDefault();
}

fn pointer(client: *qmp.Qmp, allocator: Allocator, x: f64, y: f64, screen: [2]u32) !void {
	const width: f64 = @floatFromInt(screen[0]);
	const height: f64 = @floatFromInt(screen[1]);
	const px: i64 = @intFromFloat(@max(0, @min(32767, x / width * 32767.0)));
	const py: i64 = @intFromFloat(@max(0, @min(32767, y / height * 32767.0)));

	var body: std.Io.Writer.Allocating = .init(allocator);
	const writer = &body.writer;
	try writer.print("{{\"events\":[{{\"type\":\"abs\",\"data\":{{\"axis\":\"x\",\"value\":{d}}}}},{{\"type\":\"abs\",\"data\":{{\"axis\":\"y\",\"value\":{d}}}}}]}}", .{ px, py });

	_ = client.execute(allocator, "input-send-event", body.written()) catch return error.InputFailed;
}

test "stopping a frozen sandbox thaws and reaps its child" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const name = try std.fmt.allocPrint(a, "test-{d}-{d}", .{ std.os.linux.getpid(), fmt.nowMs(io) });
	var group = cgroup.Cgroup.create(io, a, name, 0, 0) catch return error.SkipZigTest;
	defer group.destroy(io);

	const child = exec.spawn(io, .{ .argv = &.{ "sh", "-c", "exec sleep 30" }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.SkipZigTest;
	const pid = child.id orelse return error.NoPid;
	errdefer std.posix.kill(pid, std.posix.SIG.KILL) catch {};

	group.attach(io, pid);
	group.freeze(io, a, true, "Hyprland");
	sleep.ms(30);

	var vms: Vms = .{ .allocator = a, .io = io, .hub = undefined, .limit = .{ .mem_mb = 1, .cores = 1 } };
	var vm: Vm = .{
		.name = name,
		.dir = try a.dupe(u8, ""),
		.disk = try a.dupe(u8, ""),
		.agent = try a.dupe(u8, ""),
		.harness = try a.dupe(u8, ""),
		.session = try a.dupe(u8, ""),
		.cid = 3,
		.cores = 1,
		.mem_mb = 1,
		.gl = false,
		.sandbox = true,
		.pid = pid,
		.qemu_child = child,
		.cgroup = group,
		.created_ms = 0,
		.used_ms = 0,
	};

	const started = fmt.nowMs(io);
	vms.stopSandbox(&vm);
	try std.testing.expect(fmt.nowMs(io) - started < 2000);
	try std.testing.expectError(error.ProcessNotFound, std.posix.kill(pid, @enumFromInt(0)));
}

test "a sandbox start retries until something runs in it" {
	const a = std.testing.allocator;
	const io = std.testing.io;
	var vms: Vms = .{ .allocator = a, .io = io, .hub = undefined, .limit = .{ .mem_mb = 1, .cores = 1 } };
	var vm: Vm = undefined;
	vm.pid = 0;
	vm.init_pid = 0;

	try std.testing.expect(!try vms.spawnSandbox(&vm, &.{ "sh", "-c", "exit 1" }));
	try std.testing.expectEqual(@as(i32, 0), vm.pid);

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const marker = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}/tried", .{tmp.sub_path});
	defer a.free(marker);
	try vms.startSandbox(&vm, &.{ "sh", "-c", "mkdir \"$0\" && exit 1; sh -c 'sleep 1; :'; :", marker });
	try std.testing.expect(vm.init_pid > 0 and vm.init_pid != vm.pid);
	_ = try vm.qemu_child.?.wait(io);
}

fn buttonOf(args: json.Value) stepsmod.Button {
	return if (std.mem.eql(u8, json.textAt(args, "button"), "right")) .right else .left;
}

const Machine = struct {
	vms: *Vms,
	client: *qmp.Qmp,
	allocator: Allocator,
	screen: [2]u32,
	at: ?[2]f64 = null,
	buttons: std.ArrayList(stepsmod.Button) = .empty,
	pressed: std.ArrayList([]const u8) = .empty,

	fn run(self: *Machine, step: stepsmod.Step, watched: []const u8) !void {
		if (watched.len > 0 and self.vms.humanHolds(watched)) return error.HumanControl;
		switch (step) {
			.move => |to| {
				try pointer(self.client, self.allocator, to[0], to[1], self.screen);
				self.at = to;
			},
			.by => |by| {
				const from = self.at orelse return error.NoPosition;
				try self.run(.{ .move = .{ from[0] + by[0], from[1] + by[1] } }, "");
			},
			.down => |button| {
				try self.buttons.append(self.allocator, button);
				try buttonEvent(self.client, self.allocator, @tagName(button), true);
			},
			.up => |button| {
				for (self.buttons.items, 0..) |held, index| if (held == button) {
					_ = self.buttons.orderedRemove(index);
					break;
				};
				try buttonEvent(self.client, self.allocator, @tagName(button), false);
			},
			.scroll => |amount| {
				for ([_]struct { i32, []const u8, []const u8 }{ .{ amount[1], "wheel-up", "wheel-down" }, .{ amount[0], "wheel-left", "wheel-right" } }) |axis| {
					for (0..@abs(axis[0])) |_| for ([_]bool{ true, false }) |down| try buttonEvent(self.client, self.allocator, if (axis[0] < 0) axis[1] else axis[2], down);
				}
			},
			.press => |sym| {
				const code = try keys.qcodeOf(self.allocator, sym);
				try keyEvent(self.client, self.allocator, code, true);
				try self.pressed.append(self.allocator, code);
			},
			.release => |sym| {
				const code = try keys.qcodeOf(self.allocator, sym);
				for (self.pressed.items, 0..) |held, index| if (std.mem.eql(u8, held, code)) {
					_ = self.pressed.orderedRemove(index);
					break;
				};
				try keyEvent(self.client, self.allocator, code, false);
			},
			.text => |body| for (body, 0..) |char, index| {
				if (index % 16 == 0 and watched.len > 0 and self.vms.humanHolds(watched)) return error.HumanControl;
				const key = keys.keyOf(char) orelse return error.UnsupportedText;
				if (key.shift) try keyEvent(self.client, self.allocator, "shift", true);
				defer if (key.shift) keyEvent(self.client, self.allocator, "shift", false) catch {};
				try keyEvent(self.client, self.allocator, key.code, true);
				sleep.ms(8);
				try keyEvent(self.client, self.allocator, key.code, false);
				sleep.ms(8);
			},
			.wait => |ms| {
				var left = ms;
				while (left > 0) {
					const slice = @min(left, 50);
					sleep.ms(slice);
					left -= slice;
					if (watched.len > 0 and self.vms.humanHolds(watched)) return error.HumanControl;
				}
			},
		}
	}

	fn letGo(self: *Machine) void {
		for (self.buttons.items) |button| buttonEvent(self.client, self.allocator, @tagName(button), false) catch {};
		while (self.pressed.pop()) |code| keyEvent(self.client, self.allocator, code, false) catch {};
	}
};

fn keyEvent(client: *qmp.Qmp, allocator: Allocator, code: []const u8, down: bool) !void {
	const body = try std.fmt.allocPrint(allocator, "{{\"events\":[{{\"type\":\"key\",\"data\":{{\"down\":{},\"key\":{{\"type\":\"qcode\",\"data\":{f}}}}}}}]}}", .{ down, std.json.fmt(code, .{}) });
	_ = client.execute(allocator, "input-send-event", body) catch return error.KeyFailed;
}

fn buttonEvent(client: *qmp.Qmp, allocator: Allocator, button: []const u8, down: bool) !void {
	var body: std.Io.Writer.Allocating = .init(allocator);
	const writer = &body.writer;
	try writer.writeAll("{\"events\":[{\"type\":\"btn\",\"data\":{\"down\":");
	try writer.writeAll(if (down) "true" else "false");
	try writer.writeAll(",\"button\":");
	try std.json.Stringify.encodeJsonString(button, .{}, writer);
	try writer.writeAll("}}]}");

	_ = client.execute(allocator, "input-send-event", body.written()) catch return error.InputFailed;
}

test "a dead recovered vm keeps its recorded use time or falls back to the meta mtime" {
	try std.testing.expectEqual(@as(i64, 900), recoveredUsedMs(true, 100, 500, 900));
	try std.testing.expectEqual(@as(i64, 100), recoveredUsedMs(false, 100, 500, 900));
	try std.testing.expectEqual(@as(i64, 500), recoveredUsedMs(false, null, 500, 900));
	try std.testing.expectEqual(@as(i64, 900), recoveredUsedMs(false, null, 0, 900));
	try std.testing.expectEqual(@as(i64, 900), recoveredUsedMs(false, null, 1000, 900));
}

test "the vm json carries the agent fields" {
	var vm: Vm = .{
		.name = @constCast("demo"),
		.dir = @constCast(""),
		.disk = @constCast(""),
		.agent = @constCast("agent-1"),
		.harness = @constCast("opencode"),
		.session = @constCast("ses_123"),
		.session_title = @constCast("fix the vm"),
		.cid = 3,
		.cores = 2,
		.mem_mb = 2048,
		.gl = true,
		.created_ms = 1000,
		.used_ms = 2000,
		.agent_since_ms = 1500,
		.last_call_ms = 2500,
	};

	var buffer: [1024]u8 = undefined;
	var writer = std.Io.Writer.fixed(&buffer);
	try writeVm(&writer, &vm, 3000);

	const body = writer.buffered();
	try std.testing.expect(std.mem.indexOf(u8, body, "\"harness\":\"opencode\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"session\":\"ses_123\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"sessionTitle\":\"fix the vm\"") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"agentSinceMs\":1500") != null);
	try std.testing.expect(std.mem.indexOf(u8, body, "\"lastCallMs\":2500") != null);
}

test "Vm.init copies the names and takes the rest as given" {
	const a = std.testing.allocator;
	const dir = try a.dupe(u8, "/runs/demo");
	defer a.free(dir);
	const disk = try a.dupe(u8, "");
	defer a.free(disk);
	const vm = try Vm.init(a, std.testing.io, .{ .name = "demo", .dir = dir, .disk = disk, .agent = "agent", .session = "s1", .cid = 7, .cores = 2, .mem_mb = 1024, .sandbox = true, .destroy_ms = 5 });
	defer {
		a.free(vm.name);
		a.free(vm.agent);
		a.free(vm.harness);
		a.free(vm.session);
		a.free(vm.net_policy);
	}
	try std.testing.expectEqualStrings("demo", vm.name);
	try std.testing.expectEqualStrings("s1", vm.session);
	try std.testing.expectEqual(@as(u32, 7), vm.cid);
	try std.testing.expect(vm.sandbox and !vm.gl);
	try std.testing.expectEqual(@as(i64, 5), vm.destroy_ms);
	try std.testing.expect(vm.created_ms == vm.used_ms or vm.used_ms >= vm.created_ms);
}

test "read returns a field of the named vm and null for a stranger" {
	var vms: Vms = .{ .allocator = std.testing.allocator, .io = std.testing.io, .hub = undefined, .limit = .{ .mem_mb = 1, .cores = 1 } };
	defer vms.list.deinit(std.testing.allocator);
	var vm: Vm = .{ .name = @constCast("demo"), .dir = &.{}, .disk = @constCast("/d"), .agent = &.{}, .harness = &.{}, .session = &.{}, .cid = 9, .cores = 1, .mem_mb = 1, .gl = false, .tier = .warm, .created_ms = 0, .used_ms = 0 };
	try vms.list.append(std.testing.allocator, &vm);
	try std.testing.expectEqual(@as(?u32, 9), vms.cidOf("demo"));
	try std.testing.expectEqual(@as(?u32, null), vms.cidOf("nope"));
	try std.testing.expectEqual(Tier.warm, vms.tierOf("demo"));
	try std.testing.expectEqual(Tier.off, vms.tierOf("nope"));
	try std.testing.expectEqualStrings("/d", vms.diskOf("demo").?);
	try std.testing.expect(vms.qmpOf("demo") == null);
}

test "a new agent session posts once and a repeated one does not" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const io = std.testing.io;

	var hub: hubmod.Hub = .{ .allocator = a, .io = io };
	var vms: Vms = .{
		.allocator = a,
		.io = io,
		.hub = &hub,
		.limit = .{ .mem_mb = 1, .cores = 1 },
	};
	defer vms.list.deinit(a);

	const Sink = struct {
		count: usize = 0,
		kind: [16]u8 = undefined,
		kind_len: usize = 0,
		app: [32]u8 = undefined,
		app_len: usize = 0,
		summary: [32]u8 = undefined,
		summary_len: usize = 0,
		body: [32]u8 = undefined,
		body_len: usize = 0,
		timeout: i32 = 0,

		fn put(buffer: []u8, len: *usize, value: []const u8) void {
			len.* = @min(buffer.len, value.len);
			@memcpy(buffer[0..len.*], value[0..len.*]);
		}

		fn run(ctx: *anyopaque, kind: []const u8, app: []const u8, summary: []const u8, body: []const u8, timeout: i32) void {
			const self: *@This() = @ptrCast(@alignCast(ctx));
			self.count += 1;
			put(&self.kind, &self.kind_len, kind);
			put(&self.app, &self.app_len, app);
			put(&self.summary, &self.summary_len, summary);
			put(&self.body, &self.body_len, body);
			self.timeout = timeout;
		}
	};

	var sink: Sink = .{};
	vms.notifications = .{ .ctx = &sink, .run = Sink.run };

	const vm = try a.create(Vm);
	vm.* = .{
		.name = try a.dupe(u8, "demo"),
		.dir = try a.dupe(u8, ""),
		.disk = try a.dupe(u8, ""),
		.agent = try a.dupe(u8, ""),
		.harness = try a.dupe(u8, ""),
		.session = try a.dupe(u8, ""),
		.cid = 3,
		.cores = 1,
		.mem_mb = 1,
		.gl = false,
		.created_ms = 0,
		.used_ms = 0,
	};
	try vms.list.append(a, vm);

	const first = (try json.parse(a, "{\"name\":\"demo\",\"harness\":\"opencode\",\"session\":\"s1\"}")).value;
	hub.last_publish_ms.store(0, .monotonic);
	_ = try vms.agentVm(first, a);
	try std.testing.expectEqual(@as(usize, 1), sink.count);
	try std.testing.expectEqualStrings("vm", sink.kind[0..sink.kind_len]);
	try std.testing.expectEqualStrings("opencode", sink.app[0..sink.app_len]);
	try std.testing.expectEqualStrings("Agent joined a VM", sink.summary[0..sink.summary_len]);
	try std.testing.expectEqualStrings("demo", sink.body[0..sink.body_len]);
	try std.testing.expectEqual(@as(i32, -1), sink.timeout);

	const again = (try json.parse(a, "{\"name\":\"demo\",\"harness\":\"opencode\",\"session\":\"s1\"}")).value;
	hub.last_publish_ms.store(0, .monotonic);
	_ = try vms.agentVm(again, a);
	try std.testing.expectEqual(@as(usize, 1), sink.count);
	try std.testing.expectEqualStrings("s1", vm.session);
}

const std = @import("std");
const recording = @import("vms/recording.zig");
const hubmod = @import("../hub.zig");
const proc = @import("../primitives/proc.zig");
const json = @import("../primitives/json.zig");
const fmt = @import("../primitives/fmt.zig");
const sleep = @import("../primitives/sleep.zig");
const exec = @import("../primitives/exec.zig");
const hypr = @import("../primitives/hypr.zig");
const qmp = @import("vms/qmp.zig");
const vsock = @import("vms/vsock.zig");
const qemu = @import("vms/qemu.zig");
const nvidia = @import("vms/nvidia.zig");
const audio = @import("vms/audio.zig");
const inotify = @import("../primitives/watch.zig");
const images = @import("vms/images.zig");
const budget = @import("vms/budget.zig");
const tiers = @import("vms/tiers.zig");
const input = @import("vms/input.zig");
const cgroup = @import("vms/cgroup.zig");
const sandbox = @import("vms/sandbox.zig");
const sleep_watch = @import("../primitives/sleep_watch.zig");
const opencode = @import("opencode.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;

const Vm = struct {
	name: []u8,
	dir: []u8,
	disk: []u8,
	agent: []u8,
	controller: []u8,
	harness: []u8,
	session: []u8,
	session_title: []u8 = &.{},
	agent_since_ms: i64 = 0,
	last_call_ms: i64 = 0,
	thumb: bool = false,
	thumb_ms: i64 = 0,
	screen_w: u32 = 0,
	screen_h: u32 = 0,
	cid: u32,
	cores: u32,
	mem_mb: u32,
	gl: bool,
	nvidia: bool = false,
	sandbox: bool = false,
	socket: []u8 = &.{},
	init_pid: i32 = 0,
	tier: tiers.Tier = .off,
	pid: i32 = 0,
	vfs_pid: i32 = 0,
	wall_pid: i32 = 0,
	state_pid: i32 = 0,
	pump_pid: i32 = 0,
	backend_pid: i32 = 0,
	nvfs_pid: i32 = 0,
	audio_pid: i32 = 0,
	net_pid: i32 = 0,
	net_child: ?std.process.Child = null,
	pkg_pid: i32 = 0,
	pkg_child: ?std.process.Child = null,
	qmp: ?*qmp.Qmp = null,
	qemu_child: ?std.process.Child = null,
	vfs_child: ?std.process.Child = null,
	wall_child: ?std.process.Child = null,
	state_child: ?std.process.Child = null,
	pump_child: ?std.process.Child = null,
	backend_child: ?std.process.Child = null,
	nvfs_child: ?std.process.Child = null,
	audio_child: ?std.process.Child = null,
	cgroup: ?cgroup.Cgroup = null,
	created_ms: i64,
	used_ms: i64,
	destroy_ms: i64 = 0,
	cpu_ticks: u64 = 0,
	cpu_ms: i64 = 0,
	cpu_pct: f64 = 0,
	rss_kb: u64 = 0,
};


fn backendOf(vm: *const Vm) []const u8 {
	if (vm.sandbox) return "sandbox";
	return if (vm.nvidia) "nvidia" else "gl";
}

fn writeVm(writer: *Writer, vm: *const Vm, now: i64) !void {
	try writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(vm.name, .{}, writer);
	try writer.writeAll(",\"tier\":");
	try std.json.Stringify.encodeJsonString(vm.tier.text(), .{}, writer);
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
	opencode: ?*opencode.Opencode = null,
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
			.limit = budget.detect(io, allocator),
		};

		self.recover();
		_ = audio.passthrough(io, allocator, false);

		const thread = try std.Thread.spawn(.{}, governorLoop, .{self});
		thread.detach();
		const watch = try std.Thread.spawn(.{}, audioWatch, .{self});
		watch.detach();
		self.sleep_watch = .{ .context = self, .before = hostSleep, .after = hostWake };
		const sleeper = try std.Thread.spawn(.{}, SleepWatch.run, .{&self.sleep_watch});
		sleeper.detach();

		return self;
	}

	pub fn attachOpencode(self: *Vms, client: *opencode.Opencode) void {
		self.opencode = client;
	}

	pub const Info = struct {
		name: []const u8,
		tier: tiers.Tier,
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
		return .{ .key = "vms", .ctx = self, .render = renderThunk };
	}

	fn renderThunk(ctx: *anyopaque, writer: *Writer) anyerror!void {
		const self: *Vms = @ptrCast(@alignCast(ctx));
		try self.render(writer);
	}

	fn render(self: *Vms, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const now = fmt.nowMs(self.io);
		var used_mem: u64 = 0;
		var used_cores: u64 = 0;
		var gl_count: u32 = 0;

		for (self.list.items) |vm| {
			if (vm.tier == .off) continue;

			used_mem += vm.mem_mb;
			used_cores += vm.cores;
			if (vm.gl) gl_count += 1;

			if (vm.pid > 0 and vm.tier != .off) {
				const sample = if (vm.cgroup) |group|
					group.sample(self.io, self.allocator)
				else
					cgroup.sampleProc(self.io, self.allocator, vm.pid);

				if (vm.cpu_ms > 0 and now > vm.cpu_ms) {
					const delta = sample.cpu_ticks -| vm.cpu_ticks;
					vm.cpu_pct = @as(f64, @floatFromInt(delta)) / @as(f64, @floatFromInt(now - vm.cpu_ms)) * 100.0;
				}

				vm.cpu_ticks = sample.cpu_ticks;
				vm.cpu_ms = now;
				vm.rss_kb = sample.rss_kb;
			}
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

	pub fn call(self: *Vms, method: []const u8, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const name = json.textAt(args, "name");

		if (name.len > 0) {
			const wakeable = std.mem.eql(u8, method, "exec") or std.mem.eql(u8, method, "state") or
				std.mem.eql(u8, method, "screenshot") or std.mem.eql(u8, method, "key") or
				std.mem.eql(u8, method, "type") or std.mem.eql(u8, method, "click") or
				std.mem.eql(u8, method, "move") or std.mem.eql(u8, method, "drag") or std.mem.eql(u8, method, "wait") or
				std.mem.eql(u8, method, "wake") or std.mem.eql(u8, method, "view") or
				std.mem.eql(u8, method, "gui") or std.mem.eql(u8, method, "scroll");

			if (wakeable) self.wakeForCall(name);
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

		if (std.mem.eql(u8, method, "create")) return self.createVm(args, allocator);
		if (std.mem.eql(u8, method, "start")) return self.startVm(args, allocator);
		if (std.mem.eql(u8, method, "list")) return self.listJson(allocator);
		if (std.mem.eql(u8, method, "doctor")) return self.doctorVm(allocator);
		if (std.mem.eql(u8, method, "destroy")) return self.destroyVm(args, allocator);
		if (std.mem.eql(u8, method, "stop")) return self.stopVm(args, allocator);
		if (std.mem.eql(u8, method, "sleep")) return self.sleepVm(args, allocator);
		if (std.mem.eql(u8, method, "park")) return self.parkVm(args, allocator);
		if (std.mem.eql(u8, method, "wake")) return self.wakeVm(args, allocator);
		if (std.mem.eql(u8, method, "exec")) return self.execVm(args, allocator);
		if (std.mem.eql(u8, method, "state")) return self.stateVm(args, allocator);
		if (std.mem.eql(u8, method, "screenshot")) return self.screenshotVm(args, allocator);
		if (std.mem.eql(u8, method, "key")) return self.keyVm(args, allocator);
		if (std.mem.eql(u8, method, "type")) return self.typeVm(args, allocator);
		if (std.mem.eql(u8, method, "click")) return self.clickVm(args, allocator);
		if (std.mem.eql(u8, method, "move")) return self.moveVm(args, allocator);
		if (std.mem.eql(u8, method, "drag")) return self.dragVm(args, allocator);
		if (std.mem.eql(u8, method, "wait")) return self.waitVm(args, allocator);
		if (std.mem.eql(u8, method, "snapshot")) return self.snapshotVm(args, allocator);
		if (std.mem.eql(u8, method, "restore")) return self.restoreVm(args, allocator);
		if (std.mem.eql(u8, method, "fork")) return self.forkVm(args, allocator);
		if (std.mem.eql(u8, method, "view")) return self.viewVm(args, allocator);
		if (std.mem.eql(u8, method, "agent")) return self.agentVm(args, allocator);
		if (std.mem.eql(u8, method, "app")) return self.openApp(allocator);
		if (std.mem.eql(u8, method, "select")) return self.selectVm(args, allocator);
		if (std.mem.eql(u8, method, "ui")) return self.uiVm(args, allocator);
		if (std.mem.eql(u8, method, "gui")) return self.guiVm(args, allocator);
		if (std.mem.eql(u8, method, "config")) return self.configVm(args, allocator);
		if (std.mem.eql(u8, method, "scroll")) return self.scrollVm(args, allocator);
		if (std.mem.eql(u8, method, "release")) return self.releaseVm(args, allocator);
		if (std.mem.eql(u8, method, "push")) return self.pushVm(args, allocator);
		if (std.mem.eql(u8, method, "pull")) return self.pullVm(args, allocator);
		if (std.mem.eql(u8, method, "ui_tree")) return self.uiTreeVm(args, allocator);
		if (std.mem.eql(u8, method, "record")) return self.recordVm(args, allocator);
		if (std.mem.eql(u8, method, "run_scenario")) return self.scenarioVm(args, allocator);

		return error.UnknownMethod;
	}


	fn wakeForCall(self: *Vms, name: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return;
		};

		const previous = vm.tier;
		if (previous == .off) {
			self.mutex.unlock(self.io);
			return;
		}

		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
		const client = vm.qmp;
		const cid = vm.cid;
		self.mutex.unlock(self.io);

		if (client) |qmp_client| {
			_ = qmp_client.execute(null, "balloon", "{\"value\":0}") catch {};
			_ = qmp_client.execute(null, "cont", null) catch {};
		}
		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, false, "Hyprland");

		if (previous == .warm or previous == .parked) self.syncGuestClock(cid);
	}

	fn pidAlive(self: *Vms, pid: i32) bool {
		if (pid <= 0) return false;

		var buffer: [64]u8 = undefined;
		const path = std.fmt.bufPrint(&buffer, "/proc/{d}/stat", .{pid}) catch return false;
		const body = proc.readFile(self.io, self.allocator, path) catch return false;
		defer self.allocator.free(body);

		const close = std.mem.lastIndexOfScalar(u8, body, ')') orelse return false;
		if (close + 2 >= body.len) return false;

		const state = body[close + 2];
		return state != 'Z' and state != 'X';
	}

	/// Conduit restarts its device on the next QMP cont and drops the guest's
	/// GPU objects unless the backend was told to keep them (docs/SUSPEND.md).
	fn pauseGuest(vm: *Vm, client: *qmp.Qmp) void {
		if (vm.nvidia) _ = nvidia.power(vm.dir, "keep");
		_ = client.execute(null, "stop", null) catch {};
	}

	/// Before the host sleeps: pause every running guest, and have each Conduit
	/// backend drain its GPU work, so nothing runs across the host's suspend.
	fn hostSleep(self: *Vms) void {
		var held: std.ArrayList([]const u8) = .empty;
		defer held.deinit(self.allocator);
		self.mutex.lockUncancelable(self.io);
		for (self.list.items) |vm| {
			if (vm.tier != .hot) continue;
			const client = vm.qmp orelse continue;
			const name = self.allocator.dupe(u8, vm.name) catch continue;
			self.slept.append(self.allocator, name) catch {
				self.allocator.free(name);
				continue;
			};
			pauseGuest(vm, client);
			if (vm.nvidia) held.append(self.allocator, vm.dir) catch {};
		}
		self.mutex.unlock(self.io);
		for (held.items) |dir| _ = nvidia.power(dir, "hold 2000");
		std.debug.print("vms: host sleep, paused {d}\n", .{self.slept.items.len});
	}

	/// After the host wakes: let the backends serve again, continue exactly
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
			if (vm.nvidia) _ = nvidia.power(vm.dir, "release");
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
		const command = std.fmt.allocPrint(allocator, "sudo -n date -s \"@{d}\" >/dev/null 2>&1 || true", .{@divTrunc(fmt.nowMs(self.io), 1000)}) catch return;

		_ = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch return;
	}

	fn governorLoop(self: *Vms) void {
		while (true) {
			sleep.ms(5000);
			self.govern();
		}
	}

	fn audioWatch(self: *Vms) void {
		var watcher = inotify.Watcher.init() catch null;
		defer if (watcher) |*w| w.close();

		const runtime = proc.runtimeDir(self.io, self.allocator);
		const dir = std.fmt.allocPrintSentinel(self.allocator, "{s}/pulse", .{runtime}, 0) catch {
			sleep.ms(30000);
			return;
		};
		defer self.allocator.free(dir);

		var watching = false;
		while (true) {
			if (!watching) {
				if (watcher) |*w| {
					w.add(dir) catch {};
					watching = true;
				}
			}

			const fired = if (watcher) |*w| w.wait(30000) else blk: {
				sleep.ms(30000);
				break :blk false;
			};

			if (fired) {
				watcher.?.drain();
				watching = false;
				sleep.ms(500);
			}

			self.audioWindowCheck();
			self.audioRefresh();
		}
	}

	fn audioRefresh(self: *Vms) void {
		self.mutex.lockUncancelable(self.io);
		const viewing = self.selected.len > 0;
		self.mutex.unlock(self.io);
		_ = audio.passthrough(self.io, self.allocator, viewing);
	}

	fn audioWindowCheck(self: *Vms) void {
		self.mutex.lockUncancelable(self.io);
		const viewing = self.selected.len > 0;
		const since = self.audio_since_ms;
		self.mutex.unlock(self.io);
		if (!viewing or fmt.nowMs(self.io) - since < 20000) return;

		const listing = hypr.ctl(self.io, self.allocator, &.{ "clients", "-j" }) catch return;
		defer listing.deinit(self.allocator);
		if (std.mem.indexOf(u8, listing.out, "com.yudae.vms") != null) return;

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
		const hot_idle: i64 = 300000;
		const warm_idle: i64 = 900000;
		const parked_idle: i64 = 3600000;
		var changed = false;
		var doomed: std.ArrayListUnmanaged([]u8) = .empty;
		defer doomed.deinit(self.allocator);

		self.mutex.lockUncancelable(self.io);

		for (self.list.items) |vm| {
			if (vm.tier != .off and !self.pidAlive(vm.pid)) {
				self.haltVm(vm);
				changed = true;
				continue;
			}

			if (std.mem.eql(u8, vm.controller, "human") and now - vm.used_ms > 600000) {
				vm.controller = self.allocator.dupe(u8, "agent") catch vm.controller;
				changed = true;
			}

			if (vm.tier == .hot and now - vm.used_ms > hot_idle and vm.cpu_pct < 1.0) {
				vm.tier = .warm;
				vm.used_ms = now;
				changed = true;
				if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, true, "Hyprland");

				if (vm.qmp) |client| {
					pauseGuest(vm, client);
					var buffer: [128]u8 = undefined;
					const body = std.fmt.bufPrint(&buffer, "{{\"value\":{d}}}", .{balloonBytes(vm.mem_mb)}) catch continue;
					_ = client.execute(null, "balloon", body) catch {};
				}
			} else if (vm.tier == .warm and now - vm.used_ms > warm_idle) {
				vm.tier = .parked;
				vm.used_ms = now;
				changed = true;
				if (vm.cgroup) |group| group.park(self.io, self.allocator);
			} else if (vm.tier == .parked and now - vm.used_ms > parked_idle) {
				vm.tier = .off;
				vm.used_ms = now;
				changed = true;
				self.haltVm(vm);
				if (vm.cgroup) |group| group.destroy(self.io);
				vm.cgroup = null;
			}

			if (idleDestroy(vm.destroy_ms, vm.used_ms, now)) {
				const copy = self.allocator.dupe(u8, vm.name) catch continue;
				doomed.append(self.allocator, copy) catch self.allocator.free(copy);
			}
		}

		self.mutex.unlock(self.io);

		for (doomed.items) |name| {
			_ = self.removeVm(name, self.allocator) catch {};
			self.allocator.free(name);
		}

		if (changed) self.hub.publish();
	}

	fn doctorVm(self: *Vms, allocator: Allocator) ![]u8 {
		const repo = proc.repo(self.io, self.allocator);
		const result = exec.runDir(self.io, self.allocator, &.{ "xmake", "doctor", "--json" }, repo, null) catch return error.DoctorFailed;
		defer result.deinit(self.allocator);
		return allocator.dupe(u8, result.out);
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
			existing.used_ms = fmt.nowMs(self.io);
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

		const mem = self.memOf(args);
		const cores = self.coresOf(args);
		const force_gl = std.mem.eql(u8, backend, "gl") or json.field(args, "gl") != null;
		const force_nvidia = std.mem.eql(u8, backend, "nvidia") or json.flag(args, "nvidia");
		const use_nvidia = force_nvidia or (!force_gl and nvidia.available(self.io, self.allocator));
		if (force_nvidia and !use_nvidia) return error.NvidiaUnavailable;
		const gl = if (use_nvidia) false else if (json.field(args, "gl")) |value| switch (value) {
			.bool => |flag| flag,
			else => true,
		} else true;

		if (self.usedMemLocked() + mem > self.limit.mem_mb) {
			self.mutex.unlock(self.io);
			return error.BudgetFull;
		}
		if (self.usedCoresLocked() + cores > self.limit.cores) {
			self.mutex.unlock(self.io);
			return error.BudgetFull;
		}
		if (gl and self.glCountLocked() >= @max(self.limit.cores / 2, 1)) {
			self.mutex.unlock(self.io);
			return error.GlBudgetFull;
		}

		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);

		const vm = try self.allocator.create(Vm);
		const dir = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs", name });
		const disk = if (from.len > 0) blk: {
			if (self.diskOf(from) != null) break :blk try self.cloneDisk(name, from);
			break :blk images.overlayFrom(self.io, self.allocator, name, from) catch return error.NotFound;
		} else try images.overlay(self.io, self.allocator, name);

		vm.* = .{
			.name = try self.allocator.dupe(u8, name),
			.dir = dir,
			.disk = disk,
			.agent = try self.allocator.dupe(u8, json.textAt(args, "agent")),
			.controller = try self.allocator.dupe(u8, "agent"),
			.harness = try self.allocator.dupe(u8, json.textAt(args, "harness")),
			.session = try self.allocator.dupe(u8, json.textAt(args, "session")),
			.cid = cid,
			.cores = cores,
			.mem_mb = mem,
			.gl = gl,
			.nvidia = use_nvidia,
			.tier = .off,
			.created_ms = fmt.nowMs(self.io),
			.used_ms = fmt.nowMs(self.io),
			.destroy_ms = destroyIdleOf(args),
		};

		self.bootVm(vm) catch |err| {
			self.cleanupVm(vm);
			return err;
		};

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d}}}", .{ vm.name, vm.cid, vm.pid });
	}

	fn startVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		const name = json.textAt(args, "name");

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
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

	fn wallpaperDir(self: *Vms, repo: []const u8) []const u8 {
		const path = std.fs.path.join(self.allocator, &.{ repo, "cache", ".shell", "settings.lua" }) catch return "";
		defer self.allocator.free(path);

		const body = proc.readFile(self.io, self.allocator, path) catch return "";
		defer self.allocator.free(body);

		const marker = "wallpaper = \"";
		const start = std.mem.indexOf(u8, body, marker) orelse return "";
		const rest = body[start + marker.len ..];
		const end = std.mem.indexOfScalar(u8, rest, '"') orelse return "";
		const file = rest[0..end];
		if (file.len == 0) return "";
		const slash = std.mem.lastIndexOfScalar(u8, file, '/') orelse return "";
		return self.allocator.dupe(u8, file[0..slash]) catch "";
	}

	fn syncDesktop(self: *Vms) void {
		const repo = proc.repo(self.io, self.allocator);
		const script = std.fmt.allocPrint(self.allocator, "{s}/vm/desktop-sync", .{repo}) catch return;
		defer self.allocator.free(script);

		if (exec.run(self.io, self.allocator, &.{ "bash", script })) |result| {
			result.deinit(self.allocator);
		} else |_| {}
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
	}

	fn bootNvidia(self: *Vms, vm: *Vm) !void {
		self.syncDesktop();
		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);

		const repo = proc.repo(self.io, self.allocator);
		const paths = nvidia.paths(self.io, self.allocator) catch return error.NvidiaUnavailable;
		const share = nvidia.ensureShare(self.io, self.allocator) catch return error.ShareFailed;

		const vfs_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "virtiofsd.sock" });
		const vfs_args = [_][]const u8{
			"/usr/lib/virtiofsd",
			try std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{vfs_socket}),
			try std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{repo}),
			"--readonly",
			"--cache=never",
		};
		const vfs = exec.spawn(self.io, .{ .argv = &vfs_args, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.VirtiofsSpawnFailed;
		vm.vfs_pid = vfs.id orelse 0;
		vm.vfs_child = vfs;
		if (!try waitFile(self.io, vfs_socket, 5000)) return error.VirtiofsSocket;

		const nvfs_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "nvidiafsd.sock" });
		const nvfs_args = [_][]const u8{
			"/usr/lib/virtiofsd",
			try std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{nvfs_socket}),
			try std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{share}),
			"--readonly",
			"--cache=never",
		};
		const nvfs = exec.spawn(self.io, .{ .argv = &nvfs_args, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.VirtiofsSpawnFailed;
		vm.nvfs_pid = nvfs.id orelse 0;
		vm.nvfs_child = nvfs;
		if (!try waitFile(self.io, nvfs_socket, 5000)) return error.VirtiofsSocket;

		const nvgpu_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "nvgpu.sock" });
		const backend_args = try nvidia.backendArgs(self.allocator, vm.dir, paths.backend);
		const log_path = try std.fs.path.join(self.allocator, &.{ vm.dir, "backend.log" });
		var log_file = std.Io.Dir.cwd().createFile(self.io, log_path, .{ .truncate = true }) catch null;
		defer if (log_file) |*file| file.close(self.io);
		const backend_err: std.process.SpawnOptions.StdIo = if (log_file) |file| .{ .file = file } else .ignore;
		const backend = exec.spawn(self.io, .{ .argv = backend_args, .stdin = .ignore, .stdout = .ignore, .stderr = backend_err }) catch return error.NvidiaBackendFailed;
		vm.backend_pid = backend.id orelse 0;
		vm.backend_child = backend;
		if (!try waitFile(self.io, nvgpu_socket, 10000)) return error.NvidiaBackendSocket;

		const wall_dir = self.wallpaperDir(repo);
		defer if (wall_dir.len > 0) self.allocator.free(wall_dir);
		const share_wall = try self.startWall(vm, wall_dir);
		const share_state = self.startState(vm);
		const share_pkg = self.startPkg(vm);
		try self.startNet(vm);

		var mode: nvidia.Audio = if (audio.alsaAvailable(self.io, self.allocator) and audio.qemuHas(self.io, self.allocator, paths.qemu, "alsa") and audio.ensureSink(self.io, self.allocator)) .alsa else if (audio.qemuHas(self.io, self.allocator, paths.qemu, "pa") and audio.ensureSink(self.io, self.allocator)) .pa else .none;
		const audio_index: u8 = @intCast(vm.cid % 8);
		if (mode == .alsa) self.startBridge(vm, audio_index) catch {
			mode = if (audio.qemuHas(self.io, self.allocator, paths.qemu, "pa")) .pa else .none;
		};
		const boot = images.boot(self.io, self.allocator, vm.disk);
		const argv = try nvidia.args(self.allocator, .{
			.kernel = if (boot) |value| value.kernel else "",
			.cmdline = if (boot) |value| value.cmdline else "",
			.wallpaper = share_wall,
			.state = share_state,
			.pkg = share_pkg,
			.audio = mode,
			.audio_index = audio_index,
			.name = vm.name,
			.dir = vm.dir,
			.disk = vm.disk,
			.dotfiles = repo,
			.share = share,
			.cid = vm.cid,
			.cores = vm.cores,
			.mem_mb = vm.mem_mb,
			.qemu = paths.qemu,
		});
		const qmp_path = try std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" });
		std.Io.Dir.cwd().deleteFile(self.io, qmp_path) catch {};
		const alsa_config = if (mode == .alsa) try std.fs.path.join(self.allocator, &.{ repo, "vm", "asound.conf" }) else "";
		const child = exec.spawn(self.io, .{ .argv = try qemuEnv(self.allocator, argv, mode == .pa, alsa_config), .stdin = .ignore, .stdout = .ignore, .stderr = .inherit }) catch return error.QemuSpawnFailed;
		vm.pid = child.id orelse 0;
		vm.qemu_child = child;

		const group = cgroup.Cgroup.create(self.io, self.allocator, vm.name, vm.mem_mb, vm.cores) catch null;
		if (group) |value| {
			value.attach(self.io, vm.pid);
			value.attach(self.io, vm.vfs_pid);
			value.attach(self.io, vm.nvfs_pid);
			value.attach(self.io, vm.backend_pid);
			if (vm.wall_pid > 0) value.attach(self.io, vm.wall_pid);
			if (vm.state_pid > 0) value.attach(self.io, vm.state_pid);
			if (vm.pkg_pid > 0) value.attach(self.io, vm.pkg_pid);
			vm.cgroup = value;
		}
		const pidfile = try std.fs.path.join(self.allocator, &.{ vm.dir, "qemu.pid" });
		proc.writeFile(self.io, pidfile, try std.fmt.allocPrint(self.allocator, "{d}\n", .{vm.pid})) catch {};

		const socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" });
		if (!try waitFile(self.io, socket, 10000)) return error.QmpSocket;
		const client = try self.allocator.create(qmp.Qmp);
		try client.init(socket);
		vm.qmp = client;
		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
		self.writeMeta(vm);

		const boot_name = self.allocator.dupe(u8, vm.name) catch null;
		if (boot_name) |name| {
			const thread = std.Thread.spawn(.{}, agentBoot, .{ self, vm.cid, name }) catch null;
			if (thread) |value| value.detach() else self.allocator.free(name);
		}
	}

	fn startNet(self: *Vms, vm: *Vm) !void {
		const socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "passt.sock" });
		defer self.allocator.free(socket);
		std.Io.Dir.cwd().deleteFile(self.io, socket) catch {};
		const script = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "net" });
		defer self.allocator.free(script);
		const child = exec.spawn(self.io, .{ .argv = &.{ "setsid", "bash", script, socket }, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.PasstFailed;
		vm.net_pid = child.id orelse 0;
		vm.net_child = child;
		if (!try waitFile(self.io, socket, 5000)) return error.PasstSocket;
	}

	fn stopNet(self: *Vms, vm: *Vm) void {
		if (vm.net_pid > 0) killGroup(vm.net_pid);
		if (vm.net_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.net_child = null;
		}
		vm.net_pid = 0;
	}

	fn startWall(self: *Vms, vm: *Vm, wall_dir: []const u8) !bool {
		if (wall_dir.len == 0) return false;
		const wall_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "wallpaper.sock" });
		std.Io.Dir.cwd().deleteFile(self.io, wall_socket) catch {};
		const wall_args = [_][]const u8{
			"/usr/lib/virtiofsd",
			try std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{wall_socket}),
			try std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{wall_dir}),
			"--readonly",
			"--cache=never",
		};
		const child = exec.spawn(self.io, .{ .argv = &wall_args, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return false;
		vm.wall_pid = child.id orelse 0;
		vm.wall_child = child;
		if (try waitFile(self.io, wall_socket, 5000)) return true;
		self.stopWall(vm);
		self.stopState(vm);
		return false;
	}

	/// Shares the host's wallpaper state read-only, so the guest daemon shows the same still
	/// image and ink without decoding video or measuring.
	fn startState(self: *Vms, vm: *Vm) bool {
		const dir = std.fmt.allocPrint(self.allocator, "{s}/yudae-state", .{proc.runtimeDir(self.io, self.allocator)}) catch return false;
		defer self.allocator.free(dir);
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch return false;
		const child = self.startShare(vm, dir, "state") orelse return false;
		vm.state_pid = child.id orelse 0;
		vm.state_child = child;
		return true;
	}

	fn startPkg(self: *Vms, vm: *Vm) bool {
		const result = exec.run(self.io, self.allocator, &.{ "pacman-conf", "CacheDir" }) catch return false;
		defer result.deinit(self.allocator);
		var lines = std.mem.tokenizeScalar(u8, result.out, '\n');
		const dir = lines.next() orelse return false;
		if (result.code != 0 or !proc.exists(self.io, dir)) return false;
		const child = self.startShare(vm, dir, "hostpkg") orelse return false;
		vm.pkg_pid = child.id orelse 0;
		vm.pkg_child = child;
		return true;
	}

	fn startShare(self: *Vms, vm: *Vm, dir: []const u8, name: []const u8) ?std.process.Child {
		const socket = std.fmt.allocPrint(self.allocator, "{s}/{s}.sock", .{ vm.dir, name }) catch return null;
		defer self.allocator.free(socket);
		std.Io.Dir.cwd().deleteFile(self.io, socket) catch {};
		const socket_arg = std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{socket}) catch return null;
		defer self.allocator.free(socket_arg);
		const dir_arg = std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{dir}) catch return null;
		defer self.allocator.free(dir_arg);
		const argv = [_][]const u8{ "/usr/lib/virtiofsd", socket_arg, dir_arg, "--readonly", "--cache=never" };
		var child = exec.spawn(self.io, .{ .argv = &argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return null;
		if (waitFile(self.io, socket, 5000) catch false) return child;
		if (child.id) |pid| kill(pid);
		_ = child.wait(self.io) catch {};
		return null;
	}

	fn stopPkg(self: *Vms, vm: *Vm) void {
		if (vm.pkg_pid > 0) kill(vm.pkg_pid);
		if (vm.pkg_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.pkg_child = null;
		}
		vm.pkg_pid = 0;
	}

	fn stopState(self: *Vms, vm: *Vm) void {
		if (vm.state_pid > 0) kill(vm.state_pid);
		if (vm.state_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.state_child = null;
		}
		vm.state_pid = 0;
	}

	fn startBridge(self: *Vms, vm: *Vm, index: u8) !void {
		const repo = proc.repo(self.io, self.allocator);
		const script = try std.fs.path.join(self.allocator, &.{ repo, "vm", "audio-bridge" });
		const idx = try std.fmt.allocPrint(self.allocator, "{d}", .{index});
		const child = exec.spawn(self.io, .{
			.argv = &.{ "/usr/bin/setsid", "sh", script, idx, "yudae-vm" },
			.stdin = .ignore,
			.stdout = .ignore,
			.stderr = .ignore,
		}) catch return error.BridgeFailed;
		vm.audio_pid = child.id orelse 0;
		vm.audio_child = child;
	}

	fn stopBridge(self: *Vms, vm: *Vm) void {
		if (vm.audio_pid > 0) killGroup(vm.audio_pid);
		if (vm.audio_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.audio_child = null;
		}
		vm.audio_pid = 0;
	}

	fn stopNvidia(self: *Vms, vm: *Vm) void {
		if (vm.backend_pid > 0) kill(vm.backend_pid);
		if (vm.nvfs_pid > 0) kill(vm.nvfs_pid);
		if (vm.backend_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.backend_child = null;
		}
		if (vm.nvfs_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.nvfs_child = null;
		}
		vm.backend_pid = 0;
		vm.nvfs_pid = 0;
	}

	fn bootVm(self: *Vms, vm: *Vm) !void {
		if (vm.sandbox) return self.bootSandbox(vm);
		if (vm.nvidia) return self.bootNvidia(vm);
		self.syncDesktop();
		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);

		const repo = proc.repo(self.io, self.allocator);
		const vfs_socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "virtiofsd.sock" });
		const vfs_args = [_][]const u8{
			"/usr/lib/virtiofsd",
			try std.fmt.allocPrint(self.allocator, "--socket-path={s}", .{vfs_socket}),
			try std.fmt.allocPrint(self.allocator, "--shared-dir={s}", .{repo}),
			"--readonly",
			"--cache=never",
		};

		const vfs = exec.spawn(self.io, .{
			.argv = &vfs_args,
			.stdin = .ignore,
			.stdout = .ignore,
			.stderr = .ignore,
		}) catch return error.VirtiofsSpawnFailed;
		vm.vfs_pid = vfs.id orelse 0;
		vm.vfs_child = vfs;

		if (!try waitFile(self.io, vfs_socket, 5000)) return error.VirtiofsSocket;

		const wall_dir = self.wallpaperDir(repo);
		defer if (wall_dir.len > 0) self.allocator.free(wall_dir);
		const share_wall = try self.startWall(vm, wall_dir);
		const share_state = self.startState(vm);
		const share_pkg = self.startPkg(vm);
		try self.startNet(vm);

		var mode: qemu.Audio = if (audio.alsaAvailable(self.io, self.allocator) and audio.qemuHas(self.io, self.allocator, qemu.binary(), "alsa") and audio.ensureSink(self.io, self.allocator)) .alsa else if (audio.qemuHas(self.io, self.allocator, qemu.binary(), "pa") and audio.ensureSink(self.io, self.allocator)) .pa else .none;
		const audio_index: u8 = @intCast(vm.cid % 8);
		if (mode == .alsa) self.startBridge(vm, audio_index) catch {
			mode = if (audio.qemuHas(self.io, self.allocator, qemu.binary(), "pa")) .pa else .none;
		};
		const boot = images.boot(self.io, self.allocator, vm.disk);
		const argv = try qemu.args(self.allocator, .{
			.kernel = if (boot) |value| value.kernel else "",
			.cmdline = if (boot) |value| value.cmdline else "",
			.audio = mode,
			.audio_index = audio_index,
			.name = vm.name,
			.dir = vm.dir,
			.disk = vm.disk,
			.dotfiles = repo,
			.wallpaper_dir = if (share_wall) wall_dir else "",
			.state = share_state,
			.pkg = share_pkg,
			.cores = vm.cores,
			.mem_mb = vm.mem_mb,
			.cid = vm.cid,
			.gl = vm.gl,
		});

		const qmp_path = try std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" });
		std.Io.Dir.cwd().deleteFile(self.io, qmp_path) catch {};

		const alsa_config = if (mode == .alsa) try std.fs.path.join(self.allocator, &.{ repo, "vm", "asound.conf" }) else "";
		const child = exec.spawn(self.io, .{
			.argv = try qemuEnv(self.allocator, argv, mode == .pa, alsa_config),
			.stdin = .ignore,
			.stdout = .ignore,
			.stderr = .inherit,
		}) catch return error.QemuSpawnFailed;
		vm.pid = child.id orelse 0;
		vm.qemu_child = child;

		const group = cgroup.Cgroup.create(self.io, self.allocator, vm.name, vm.mem_mb, vm.cores) catch |err| blk: {
			std.debug.print("cgroup {s}: {s}\n", .{ vm.name, @errorName(err) });
			break :blk null;
		};

		if (group) |value| {
			value.attach(self.io, vm.pid);
			value.attach(self.io, vm.vfs_pid);
			if (vm.wall_pid > 0) value.attach(self.io, vm.wall_pid);
			if (vm.state_pid > 0) value.attach(self.io, vm.state_pid);
			if (vm.pkg_pid > 0) value.attach(self.io, vm.pkg_pid);
			vm.cgroup = value;
		}

		const pidfile = try std.fs.path.join(self.allocator, &.{ vm.dir, "qemu.pid" });
		const pid_text = try std.fmt.allocPrint(self.allocator, "{d}\n", .{vm.pid});
		proc.writeFile(self.io, pidfile, pid_text) catch {};

		const socket = try std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" });
		if (!try waitFile(self.io, socket, 10000)) return error.QmpSocket;

		const client = try self.allocator.create(qmp.Qmp);
		try client.init(socket);

		vm.qmp = client;
		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
		self.writeMeta(vm);

		self.startPump(vm);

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
		const runs = std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs" }) catch return;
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

			const name = json.textAt(parsed.value, "name");
			const pid: i32 = @intCast(json.integer(json.field(parsed.value, "pid")));
			if (name.len == 0) {
				arena.deinit();
				continue;
			}

			const vm = self.allocator.create(Vm) catch {
				arena.deinit();
				continue;
			};

			const alive = pid > 0 and self.pidAlive(pid);
			const is_sandbox = std.mem.eql(u8, json.textAt(parsed.value, "backend"), "sandbox");
			const dir_path = std.fs.path.join(self.allocator, &.{ runs, entry.name }) catch {
				arena.deinit();
				continue;
			};

			vm.* = .{
				.name = self.allocator.dupe(u8, name) catch {
					arena.deinit();
					continue;
				},
				.dir = dir_path,
				.disk = std.fs.path.join(self.allocator, &.{ dir_path, "disk.qcow2" }) catch "",
				.agent = self.allocator.dupe(u8, json.textAt(parsed.value, "agent")) catch "",
				.controller = self.allocator.dupe(u8, "agent") catch "",
				.harness = self.allocator.dupe(u8, json.textAt(parsed.value, "harness")) catch "",
				.session = self.allocator.dupe(u8, json.textAt(parsed.value, "session")) catch "",
				.session_title = self.allocator.dupe(u8, json.textAt(parsed.value, "sessionTitle")) catch "",
				.cid = @intCast(@max(json.integer(json.field(parsed.value, "cid")), 3)),
				.cores = if (is_sandbox) @intCast(@max(json.integer(json.field(parsed.value, "cores")), 0)) else @intCast(@max(json.integer(json.field(parsed.value, "cores")), 1)),
				.mem_mb = if (is_sandbox) @intCast(@max(json.integer(json.field(parsed.value, "memMb")), 0)) else @intCast(@max(json.integer(json.field(parsed.value, "memMb")), 512)),
				.sandbox = is_sandbox,
				.socket = if (is_sandbox) self.sandboxSocket(name) catch &.{} else &.{},
				.init_pid = if (is_sandbox and alive) sandbox.initPid(self.io, self.allocator, pid) else 0,
				.gl = json.flag(parsed.value, "gl"),
				.nvidia = std.mem.eql(u8, json.textAt(parsed.value, "backend"), "nvidia"),
				.tier = if (alive) .hot else .off,
				.pid = if (alive) pid else 0,
				.audio_pid = blk: {
					const apid: i32 = @intCast(json.integer(json.field(parsed.value, "audioPid")));
					break :blk if (apid > 0 and self.pidAlive(apid)) apid else 0;
				},
				.created_ms = fmt.nowMs(self.io),
				.used_ms = fmt.nowMs(self.io),
				.destroy_ms = if (json.field(parsed.value, "destroyMs")) |value| @max(json.integer(value), 0) else idleDestroyDefault(),
			};

			const thumb_path = std.fs.path.join(self.allocator, &.{ vm.dir, "thumb.jpg" }) catch "";
			if (thumb_path.len > 0) {
				if (std.Io.Dir.cwd().statFile(self.io, thumb_path, .{})) |stat| {
					vm.thumb = true;
					vm.thumb_ms = @intCast(@divTrunc(stat.mtime.nanoseconds, std.time.ns_per_ms));
				} else |_| {}
			}

			if (alive and is_sandbox) vm.cgroup = cgroup.Cgroup.open(self.allocator, vm.name);

			if (alive and !is_sandbox) {
				const socket = std.fs.path.join(self.allocator, &.{ vm.dir, "qmp.sock" }) catch "";
				const client = self.allocator.create(qmp.Qmp) catch null;

				if (client) |value| {
					value.init(socket) catch {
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
		const path = std.fs.path.join(self.allocator, &.{ vm.dir, "vm.json" }) catch return;
		const repo = proc.repo(self.io, self.allocator);

		var base_mem: ?[]u8 = null;
		var dirty: []const u8 = "false";
		var packages_mem: ?[]u8 = null;

		if (exec.run(self.io, self.allocator, &.{ "git", "-C", repo, "rev-parse", "HEAD" })) |result| {
			base_mem = self.allocator.dupe(u8, std.mem.trim(u8, result.out, " \r\n")) catch null;
			result.deinit(self.allocator);
		} else |_| {}

		if (exec.run(self.io, self.allocator, &.{ "git", "-C", repo, "status", "--porcelain" })) |result| {
			if (std.mem.trim(u8, result.out, " \r\n").len > 0) dirty = "true";
			result.deinit(self.allocator);
		} else |_| {}

		if (exec.run(self.io, self.allocator, &.{ "sh", "-c", "pacman -Qqen | sha256sum | cut -d' ' -f1" })) |result| {
			packages_mem = self.allocator.dupe(u8, std.mem.trim(u8, result.out, " \r\n")) catch null;
			result.deinit(self.allocator);
		} else |_| {}

		const body = std.fmt.allocPrint(self.allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"cores\":{d},\"memMb\":{d},\"gl\":{s},\"backend\":\"{s}\",\"pid\":{d},\"audioPid\":{d},\"agent\":\"{s}\",\"harness\":\"{s}\",\"session\":\"{s}\",\"sessionTitle\":\"{s}\",\"base\":\"{s}\",\"dirty\":{s},\"packages\":\"{s}\",\"destroyMs\":{d}}}", .{
			vm.name,
			vm.cid,
			vm.cores,
			vm.mem_mb,
			if (vm.gl) "true" else "false",
			backendOf(vm),
			vm.pid,
			vm.audio_pid,
			vm.agent,
			vm.harness,
			vm.session,
			vm.session_title,
			base_mem orelse "",
			dirty,
			packages_mem orelse "",
			vm.destroy_ms,
		}) catch return;

		proc.writeFile(self.io, path, body) catch {};

		if (base_mem) |value| self.allocator.free(value);
		if (packages_mem) |value| self.allocator.free(value);
	}

	fn haltVm(self: *Vms, vm: *Vm) void {
		self.stopSandbox(vm);
		self.stopBridge(vm);
		_ = audio.passthrough(self.io, self.allocator, false);
		if (vm.qmp) |client| {
			_ = client.execute(null, "quit", null) catch {};
			client.close();
			vm.qmp = null;
		}

		self.stopNvidia(vm);
		if (vm.pid > 0) kill(vm.pid);
		if (vm.vfs_pid > 0) kill(vm.vfs_pid);
		self.stopWall(vm);
		self.stopState(vm);
		self.stopPump(vm);
		self.stopNet(vm);
		self.stopPkg(vm);

		if (vm.qemu_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.qemu_child = null;
		}

		if (vm.vfs_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.vfs_child = null;
		}

		vm.pid = 0;
		vm.vfs_pid = 0;
		vm.wall_pid = 0;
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
			"export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); " ++
			"out=$(hyprctl monitors | sed -n 's/^Monitor \\([^ ]*\\) .*/\\1/p' | head -1); mode={d}x{d}@279.96; scale={s}; " ++
			"if [ -d /mnt/nvidia/lib ]; then mode=2560x1440@240; scale=1.6667; fi; " ++
			"hyprctl dispatch \"function() hl.monitor({{output=\\\"$out\\\",mode=\\\"$mode\\\",position=\\\"auto\\\",scale=\\\"$scale\\\"}}) end\"", .{ width, height, scale }) catch return;

		_ = self.guestExec(cid, &.{ "sh", "-lc", command }, allocator) catch return;
	}

	fn agentBoot(self: *Vms, cid: u32, name: []const u8) void {
		defer self.allocator.free(name);

		var attempt: usize = 0;
		while (attempt < 45) : (attempt += 1) {
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();
			if (self.guestExec(cid, &.{ "sh", "-lc", "pgrep -x Hyprland >/dev/null" }, arena.allocator())) |result| {
				if (result.code == 0) break;
			} else |_| {}
			sleep.ms(2000);
		}
		var human = false;
		self.mutex.lockUncancelable(self.io);
		if (self.findLocked(name)) |vm| human = std.mem.eql(u8, vm.controller, "human");
		self.mutex.unlock(self.io);

		if (human) self.setGuestMode(cid, 2560, 1440, "1.6667") else self.setGuestMode(cid, 1536, 864, "1");
		self.applyDesktop(cid);
	}

	fn stopWall(self: *Vms, vm: *Vm) void {
		if (vm.wall_pid > 0) kill(vm.wall_pid);
		if (vm.wall_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.wall_child = null;
		}
		vm.wall_pid = 0;
	}

	fn startPump(self: *Vms, vm: *Vm) void {
		if (vm.nvidia or vm.pump_pid > 0) return;

		const repo = proc.repo(self.io, self.allocator);
		const display_qmp = std.fs.path.join(self.allocator, &.{ vm.dir, "display.qmp" }) catch return;
		const pump_path = std.fmt.allocPrint(self.allocator, "{s}/build/bin/yudae-pump", .{repo}) catch return;
		const pump_args = [_][]const u8{ "setsid", pump_path, "--qmp", display_qmp, "--width", "1536", "--height", "864" };

		if (exec.spawn(self.io, .{ .argv = &pump_args, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore })) |pump| {
			vm.pump_pid = pump.id orelse 0;
			vm.pump_child = pump;
		} else |_| {}
	}

	fn stopPump(self: *Vms, vm: *Vm) void {
		if (vm.pump_pid > 0) kill(vm.pump_pid);
		if (vm.pump_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.pump_child = null;
		}
		vm.pump_pid = 0;
	}

	fn cleanupVm(self: *Vms, vm: *Vm) void {
		self.stopSandbox(vm);
		self.stopBridge(vm);
		_ = audio.passthrough(self.io, self.allocator, false);
		if (vm.qmp) |client| {
			_ = client.execute(null, "quit", null) catch {};
			client.close();
			vm.qmp = null;
		}

		self.stopNvidia(vm);
		if (vm.pid > 0) kill(vm.pid);
		if (vm.vfs_pid > 0) kill(vm.vfs_pid);
		self.stopWall(vm);
		self.stopState(vm);
		self.stopPump(vm);
		self.stopNet(vm);
		self.stopPkg(vm);

		if (vm.qemu_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.qemu_child = null;
		}

		if (vm.vfs_child) |*child| {
			_ = child.wait(self.io) catch {};
			vm.vfs_child = null;
		}

		if (vm.cgroup) |group| group.destroy(self.io);

		vm.cgroup = null;
		vm.pid = 0;
		vm.vfs_pid = 0;
		vm.wall_pid = 0;
		vm.tier = .off;
	}

	fn destroyVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		return self.removeVm(json.textAt(args, "name"), allocator);
	}

	fn removeVm(self: *Vms, name: []const u8, allocator: Allocator) ![]u8 {
		self.op.lockUncancelable(self.io);
		defer self.op.unlock(self.io);

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		self.mutex.unlock(self.io);

		self.captureThumb(vm);
		self.haltVm(vm);
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"tier\":\"off\"}}", .{vm.name});
	}

	fn sleepVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};

		if (vm.qmp) |client| {
			pauseGuest(vm, client);
			var buffer: [128]u8 = undefined;
			const body = std.fmt.bufPrint(&buffer, "{{\"value\":{d}}}", .{balloonBytes(vm.mem_mb)}) catch {
				self.mutex.unlock(self.io);
				return error.OutOfMemory;
			};
			_ = client.execute(null, "balloon", body) catch {};
		}

		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, true, "Hyprland");

		vm.tier = .warm;
		vm.used_ms = fmt.nowMs(self.io);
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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};

		if (vm.qmp) |client| {
			pauseGuest(vm, client);
			var buffer: [128]u8 = undefined;
			const body = std.fmt.bufPrint(&buffer, "{{\"value\":{d}}}", .{balloonBytes(vm.mem_mb)}) catch {
				self.mutex.unlock(self.io);
				return error.OutOfMemory;
			};
			_ = client.execute(null, "balloon", body) catch {};
		}

		if (vm.cgroup) |group| {
			if (vm.sandbox) group.freeze(self.io, self.allocator, true, "Hyprland");
			group.park(self.io, self.allocator);
		}

		vm.tier = .parked;
		vm.used_ms = fmt.nowMs(self.io);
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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		const off = vm.tier == .off;
		if (off) {
			self.mutex.unlock(self.io);
			return self.startVm(args, allocator);
		}

		const slept = vm.tier != .hot;
		if (vm.qmp) |client| {
			_ = client.execute(null, "balloon", "{\"value\":0}") catch {};
			_ = client.execute(null, "cont", null) catch {};
		}
		if (vm.sandbox) if (vm.cgroup) |group| group.freeze(self.io, self.allocator, false, "Hyprland");

		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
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
		const environment = if (vm.sandbox) guest_environment else "/home/user/dotfiles/vm/guest/yudae-wl ";

		var attempts: usize = 0;
		var stalls: usize = 0;
		var text: []const u8 = "";

		while (attempts < 40) : (attempts += 1) {
			const monitors = self.guestExec(vm.cid, &.{ "sh", "-lc", try std.fmt.allocPrint(allocator, "{s}hyprctl monitors -j", .{environment}) }, allocator) catch null;
			var factor: ?f64 = null;
			if (monitors) |value| {
				if (value.code == 0) {
					if (json.parse(allocator, value.out)) |parsed| {
						const first = json.list(parsed.value);
						if (first.len > 0) {
							const screen_width = json.numberAt(first[0], "width");
							const scale = json.numberAt(first[0], "scale");
							if (scale > 0) factor = screen_width / @round(screen_width / scale);
						}
					} else |_| {}
				}
			}

			if (factor) |value| {
				const command = try std.fmt.allocPrint(allocator, "set -o pipefail; {s}timeout 3 grim -s {d} - 2>/dev/null | base64 -w0", .{ environment, value });
				const result = self.guestExec(vm.cid, &.{ "sh", "-lc", command }, allocator) catch null;
				if (result) |shot| {
					if (shot.code == 124) {
						stalls += 1;
						if (stalls >= 3) return error.ScreenshotStalled;
					}
					if (shot.code == 0) {
						const trimmed = std.mem.trim(u8, shot.out, " \r\n");
						if (trimmed.len > 0) {
							text = trimmed;
							break;
						}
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

		if (bytes.len < 8 or !std.mem.eql(u8, bytes[1..4], "PNG")) return error.ScreenshotFailed;
		try proc.writeFile(self.io, path, bytes);
	}

	fn screenOf(self: *Vms, name: []const u8) [2]u32 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return .{ 0, 0 };
		return .{ vm.screen_w, vm.screen_h };
	}

	fn rememberScreen(self: *Vms, name: []const u8, path: []const u8, allocator: Allocator) void {
		const bytes = proc.readFile(self.io, allocator, path) catch return;
		if (bytes.len < 24 or !std.mem.eql(u8, bytes[1..4], "PNG")) return;

		const width = std.mem.readInt(u32, bytes[16..20], .big);
		const height = std.mem.readInt(u32, bytes[20..24], .big);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return;
		vm.screen_w = width;
		vm.screen_h = height;
	}

	fn guestThumb(self: *Vms, vm: *Vm, path: []const u8, allocator: Allocator) !void {
		const command =
			"export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); " ++
			"grim -t jpeg -q 80 /tmp/yudae-thumb.jpg >/dev/null 2>&1; base64 -w0 /tmp/yudae-thumb.jpg";

		var text: []const u8 = "";
		var attempts: usize = 0;
		while (attempts < 20) : (attempts += 1) {
			const result = self.guestExec(vm.cid, &.{ "sh", "-lc", command }, allocator) catch null;
			if (result) |value| {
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
		if (vm.tier == .off or vm.cid == 0) return;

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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		self.mutex.unlock(self.io);

		const path = if (json.textAt(args, "path").len > 0)
			try allocator.dupe(u8, json.textAt(args, "path"))
		else
			try std.fmt.allocPrint(allocator, "{s}/shot-{d}.png", .{ vm.dir, fmt.nowMs(self.io) });

		if (vm.gl or vm.nvidia or vm.sandbox) {
			if (self.guestScreenshot(vm, path, allocator)) |_| {
				self.rememberScreen(name, path, allocator);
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
		var attempts: usize = 0;

		while (attempts < 40) : (attempts += 1) {
			if (vsock.exec(self.io, allocator, self.targetOf(cid), argv)) |result| return result else |err| {
				if (err != error.ConnectFailed and err != error.SocketFailed) return err;
			}
			sleep.ms(50);
		}

		return error.ConnectFailed;
	}

	fn guestState(self: *Vms, cid: u32, allocator: Allocator) ![]u8 {
		var attempts: usize = 0;

		while (attempts < 40) : (attempts += 1) {
			if (vsock.state(self.io, allocator, self.targetOf(cid))) |body| return body else |err| {
				if (err != error.ConnectFailed and err != error.SocketFailed) return err;
			}
			sleep.ms(50);
		}

		return error.ConnectFailed;
	}

	fn pushVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		const path = json.textAt(args, "path");
		const to = if (json.textAt(args, "to").len > 0) json.textAt(args, "to") else path;

		if (!safePath(to)) return error.BadPath;

		const body = try proc.readFileLimit(self.io, allocator, path, max_transfer);

		const encoder = std.base64.standard.Encoder;
		var offset: usize = 0;
		while (offset < body.len or offset == 0) : (offset += push_piece) {
			const piece = body[offset..@min(body.len, offset + push_piece)];
			const encoded = try allocator.alloc(u8, encoder.calcSize(piece.len));
			defer allocator.free(encoded);
			_ = encoder.encode(encoded, piece);

			const command = try std.fmt.allocPrint(allocator, "printf %s '{s}' | base64 -d {s} '{s}'", .{ encoded, if (offset == 0) ">" else ">>", to });
			defer allocator.free(command);
			const result = try self.guestExec(cid, &.{ "sh", "-lc", command }, allocator);
			if (result.code != 0) return error.PushFailed;
			if (body.len == 0) break;
		}

		return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, body.len });
	}

	fn pullVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const cid = self.cidOf(name) orelse return error.NotFound;
		const path = json.textAt(args, "path");
		const raw_to = json.textAt(args, "to");
		if (std.mem.indexOf(u8, raw_to, "..") != null) return error.BadPath;
		const to = if (raw_to.len > 0 and raw_to[0] != '/') try std.fs.path.join(allocator, &.{ proc.repo(self.io, self.allocator), raw_to }) else raw_to;

		if (!safePath(path) or !safePath(to)) return error.BadPath;

		const sized = try self.guestExec(cid, &.{ "sh", "-lc", try std.fmt.allocPrint(allocator, "stat -c %s '{s}'", .{path}) }, allocator);
		if (sized.code != 0) return error.PullFailed;
		const size = std.fmt.parseInt(usize, std.mem.trim(u8, sized.out, " \r\n"), 10) catch return error.PullFailed;
		if (size > max_transfer) return error.TooLarge;

		try std.Io.Dir.cwd().createDirPath(self.io, std.fs.path.dirname(to) orelse ".");
		var file = try std.Io.Dir.cwd().createFile(self.io, to, .{ .truncate = true });
		defer file.close(self.io);

		const decoder = std.base64.standard.Decoder;
		var offset: usize = 0;
		while (offset < size) : (offset += pull_piece) {
			const command = try std.fmt.allocPrint(allocator, "dd if='{s}' iflag=skip_bytes,count_bytes skip={d} count={d} status=none | base64 -w0", .{ path, offset, pull_piece });
			defer allocator.free(command);
			const result = try self.guestExec(cid, &.{ "sh", "-lc", command }, allocator);
			if (result.code != 0) return error.PullFailed;

			const text = std.mem.trim(u8, result.out, " \r\n");
			const bytes = try allocator.alloc(u8, try decoder.calcSizeForSlice(text));
			defer allocator.free(bytes);
			try decoder.decode(bytes, text);
			try file.writeStreamingAll(self.io, bytes);
		}

		return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, size });
	}

	/// `record start` runs wf-recorder at 60 fps inside the guest or sandbox; `record stop [to]`
	/// ends it, pulls the video and writes `<video>.trace` (time, mean luma, mean change from the
	/// previous frame), and returns frames, fps, the luma range, flashes and stalls.
	fn recordVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const action = json.textAt(args, "action");
		const guest_file = "/tmp/yudae-rec.mp4";

		if (std.mem.eql(u8, action, "start")) {
			const command = guest_environment ++ "pkill -INT -f 'wf-recorder.*yudae-rec' ; rm -f " ++ guest_file ++ "; " ++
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

		const repo = proc.repo(self.io, allocator);
		const to = if (json.textAt(args, "to").len > 0)
			try allocator.dupe(u8, json.textAt(args, "to"))
		else
			try std.fmt.allocPrint(allocator, "{s}/vm/runs/shots/{s}/rec-{d}.mp4", .{ repo, name, fmt.nowMs(self.io) });

		var pull: std.Io.Writer.Allocating = .init(allocator);
		try pull.writer.writeAll("{\"name\":");
		try std.json.Stringify.encodeJsonString(name, .{}, &pull.writer);
		try pull.writer.writeAll(",\"path\":\"" ++ guest_file ++ "\",\"to\":");
		try std.json.Stringify.encodeJsonString(to, .{}, &pull.writer);
		try pull.writer.writeAll("}");
		_ = try self.call("pull", (try json.parse(allocator, pull.written())).value, allocator);

		const absolute = if (std.fs.path.isAbsolute(to)) to else try std.fs.path.join(allocator, &.{ repo, to });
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
			"export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); " ++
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
		const scenario = json.textAt(args, "scenario");
		if (scenario.len == 0) return error.MissingArgs;

		const repo = proc.repo(self.io, self.allocator);
		const path = try std.fs.path.join(allocator, &.{ repo, "vm", "scenarios", try std.fmt.allocPrint(allocator, "{s}.json", .{scenario}) });
		const body = proc.readFile(self.io, allocator, path) catch return error.ScenarioMissing;

		var arena = std.heap.ArenaAllocator.init(allocator);
		defer arena.deinit();
		const parsed = json.parse(arena.allocator(), body) catch return error.ScenarioBad;

		const name = if (json.textAt(args, "name").len > 0) json.textAt(args, "name") else scenario;
		const context = json.field(parsed.value, "context") orelse json.Value{ .null = {} };

		var create_args: std.Io.Writer.Allocating = .init(allocator);
		const writer = &create_args.writer;
		try writer.writeAll("{\"name\":");
		try std.json.Stringify.encodeJsonString(name, .{}, writer);
		try writer.writeAll(",\"cores\":");
		try writer.print("{d}", .{json.integer(json.field(context, "cores"))});
		try writer.writeAll(",\"mem\":");
		try writer.print("{d}", .{json.integer(json.field(context, "mem"))});
		try writer.writeAll(",\"gl\":");
		try writer.writeAll(if (json.flag(context, "gl")) "true" else "false");
		const backend = if (json.textAt(args, "backend").len > 0) json.textAt(args, "backend") else json.textAt(context, "backend");
		if (backend.len > 0) {
			try writer.writeAll(",\"backend\":");
			try std.json.Stringify.encodeJsonString(backend, .{}, writer);
		}
		const from = if (json.textAt(args, "from").len > 0) json.textAt(args, "from") else json.textAt(context, "from");
		if (from.len > 0) {
			try writer.writeAll(",\"from\":");
			try std.json.Stringify.encodeJsonString(from, .{}, writer);
		}
		try writer.writeAll("}");

		const created = try self.createVm((try json.parse(allocator, create_args.written())).value, allocator);
		_ = created;

		var results: std.Io.Writer.Allocating = .init(allocator);
		const results_writer = &results.writer;
		try results_writer.writeAll("[");

		const shots = try std.fs.path.join(allocator, &.{ repo, "vm", "runs", "shots", name });
		var ok = true;
		var index: usize = 0;
		var failed: []const u8 = "null";

		for (json.listAt(parsed.value, "steps")) |step| {
			if (!ok) break;
			const action = json.textAt(step, "do");
			var result: []u8 = undefined;

			if (std.mem.eql(u8, action, "sleep")) {
				const ms = json.integer(json.field(step, "ms"));
				sleep.ms(@intCast(@max(ms, 0)));
				result = try allocator.dupe(u8, "{}");
			} else {
				var built: std.Io.Writer.Allocating = .init(allocator);
				const step_writer = &built.writer;
				try step_writer.writeAll("{\"name\":");
				try std.json.Stringify.encodeJsonString(name, .{}, step_writer);

				for ([_][]const u8{ "cmd", "text", "until", "path", "to", "action" }) |key| {
					if (json.field(step, key)) |value| {
						try step_writer.writeAll(",");
						try std.json.Stringify.encodeJsonString(key, .{}, step_writer);
						try step_writer.writeAll(":");
						try step_writer.print("{f}", .{std.json.fmt(value, .{})});
					}
				}

				for ([_][]const u8{ "x", "y", "toX", "toY", "steps", "button", "timeout" }) |key| {
					if (json.field(step, key)) |value| {
						try step_writer.writeAll(",");
						try std.json.Stringify.encodeJsonString(key, .{}, step_writer);
						try step_writer.writeAll(":");
						try step_writer.print("{f}", .{std.json.fmt(value, .{})});
					}
				}

				if (json.field(step, "keys")) |keys| {
					try step_writer.writeAll(",\"keys\":");
					try step_writer.print("{f}", .{std.json.fmt(keys, .{})});
				}

				if (std.mem.eql(u8, action, "screenshot") and json.textAt(step, "path").len == 0) {
					const shot_path = try std.fmt.allocPrint(allocator, "{s}/shot-{d}.png", .{ shots, fmt.nowMs(self.io) });
					try step_writer.writeAll(",\"path\":");
					try std.json.Stringify.encodeJsonString(shot_path, .{}, step_writer);
				}

				try step_writer.writeAll("}");

				result = self.call(action, (try json.parse(allocator, built.written())).value, allocator) catch |err| {
					ok = false;
					failed = try failure(allocator, index, step, @errorName(err), "null");
					break;
				};
			}

			if (json.field(step, "code")) |want| {
				const got = json.integer(json.field((try json.parse(allocator, result)).value, "code"));
				if (got != json.integer(want)) {
					ok = false;
					failed = try failure(allocator, index, step, "WrongCode", result);
				}
			}

			if (index > 0) try results_writer.writeAll(",");
			try results_writer.writeAll(result);
			index += 1;
		}

		try results_writer.writeAll("]");

		const keep = json.flag(args, "keep") or json.flag(context, "keep") or json.flag(parsed.value, "keep");
		const kept = !(ok and !keep);
		if (!kept) _ = self.removeVm(name, allocator) catch {};

		return std.fmt.allocPrint(allocator, "{{\"scenario\":\"{s}\",\"name\":\"{s}\",\"ok\":{s},\"kept\":{s},\"proof\":\"{s}\",\"failed\":{s},\"steps\":{s}}}", .{
			scenario,
			name,
			if (ok) "true" else "false",
			if (kept) "true" else "false",
			shots,
			failed,
			results.written(),
		});
	}

	fn humanHolds(self: *Vms, name: []const u8) bool {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return false;
		return std.mem.eql(u8, vm.controller, "human");
	}

	fn openApp(self: *Vms, allocator: Allocator) ![]u8 {
		const repo = proc.repo(self.io, self.allocator);
		const class = "com.yudae.vms";

		if (hypr.ctl(self.io, self.allocator, &.{ "clients", "-j" })) |result| {
			defer result.deinit(self.allocator);
			if (std.mem.indexOf(u8, result.out, class) != null) {
				const focus = std.fmt.allocPrint(allocator, "function() for _,w in ipairs(hl.get_windows()) do if w.class == \"{s}\" then hl.dispatch(hl.dsp.focus({{window=w}})) return end end end", .{class}) catch return allocator.dupe(u8, "{}");
				const reply = hypr.request(self.io, allocator, focus) catch null;
				if (reply) |body| allocator.free(body);
				return allocator.dupe(u8, "{}");
			}
		} else |_| {}

		const entry = std.fmt.allocPrint(self.allocator, "{s}/shell/app-vms.qml", .{repo}) catch return error.OutOfMemory;
		const argv = [_][]const u8{ "setsid", "quickshell", "-p", entry };
		_ = exec.spawn(self.io, .{ .argv = &argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.SpawnFailed;
		return allocator.dupe(u8, "{}");
	}

	fn selectVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (name.len == 0) return error.MissingArgs;

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		self.allocator.free(self.selected);
		self.selected = try self.allocator.dupe(u8, vm.name);
		self.mutex.unlock(self.io);

		self.hub.publish();
		return allocator.dupe(u8, "{}");
	}

	fn agentVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (name.len == 0) return error.MissingArgs;

		self.mutex.lockUncancelable(self.io);

		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		const harness = json.textAt(args, "harness");
		const session = json.textAt(args, "session");
		const now = fmt.nowMs(self.io);

		if (harness.len > 0) {
			self.allocator.free(vm.harness);
			vm.harness = try self.allocator.dupe(u8, harness);
		}
		if (session.len > 0) {
			self.allocator.free(vm.session);
			vm.session = try self.allocator.dupe(u8, session);

			if (self.opencode) |source| {
				const title = source.sessionTitle(self.allocator, session) catch null;
				if (title) |value| {
					self.allocator.free(vm.session_title);
					vm.session_title = value;
				}
			}
		}
		if (vm.agent_since_ms == 0) vm.agent_since_ms = now;
		vm.last_call_ms = now;
		vm.used_ms = now;
		self.mutex.unlock(self.io);

		self.hub.publish();

		return allocator.dupe(u8, "{}");
	}

	fn viewVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		vm.controller = try self.allocator.dupe(u8, "human");
		vm.used_ms = fmt.nowMs(self.io);
		self.allocator.free(self.selected);
		self.selected = try self.allocator.dupe(u8, vm.name);
		const cid = vm.cid;
		const off = vm.tier == .off;
		self.mutex.unlock(self.io);

		if (off) _ = try self.startVm(args, allocator);

		if (vm.nvidia) {
			_ = audio.passthrough(self.io, self.allocator, true);
			self.audio_since_ms = fmt.nowMs(self.io);
			self.hub.publish();
			return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"human\",\"backend\":\"nvidia\"}}", .{vm.name});
		}

		_ = audio.passthrough(self.io, self.allocator, true);
		self.audio_since_ms = fmt.nowMs(self.io);
		self.stopPump(vm);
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
		const repo = proc.repo(self.io, self.allocator);
		const entry = try std.fs.path.join(allocator, &.{ repo, "shell", try std.fmt.allocPrint(allocator, "app-{s}.qml", .{app}) });
		const shell_app = proc.exists(self.io, entry);

		const env =
			"export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(for d in $(ls -t /run/user/1000/hypr); do [ -S /run/user/1000/hypr/$d/.socket.sock ] && echo $d && break; done); ";

		const command = if (shell_app)
			try std.fmt.allocPrint(allocator, "{s}export QML_IMPORT_PATH=\"$HOME/.local/lib/yudae/qml:{s}/shell/native/qml\"; setsid quickshell -p {s} >/tmp/quickshell-{s}.log 2>&1 &", .{ env, repo, entry, app })
		else
			try std.fmt.allocPrint(allocator, "{s}setsid {s} >/tmp/{s}.log 2>&1 &", .{ env, app, app });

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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};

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
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		const dy = json.integer(json.field(args, "dy"));
		if (dy == 0) return error.MissingArgs;

		const x = json.numberAt(args, "x");
		const y = json.numberAt(args, "y");

		if (self.sandboxCid(name)) |cid| {
			const steps: i32 = @intCast(std.math.clamp(dy, -20, 20));
			var ops: std.ArrayList(sandbox.Op) = .empty;
			if (x > 0 or y > 0) try ops.append(allocator, .{ .kind = .move, .x = @intFromFloat(@round(x)), .y = @intFromFloat(@round(y)) });
			for (0..@abs(steps)) |_| try ops.appendSlice(allocator, &.{ .{ .kind = .scroll, .value = if (steps < 0) -1 else 1 }, .{ .kind = .wait, .value = 30 } });
			try self.sandboxPointer(cid, ops.items, allocator);
			return std.fmt.allocPrint(allocator, "{{\"scrolled\":{d}}}", .{@abs(steps)});
		}

		const client = self.qmpOf(name) orelse return error.NotRunning;
		if (x > 0 or y > 0) try pointer(self.io, client, allocator, x, y, self.screenOf(name));

		const up = dy < 0;
		var count: usize = @intCast(if (up) -dy else dy);
		if (count > 20) count = 20;

		for (0..count) |_| {
			try buttonEvent(client, allocator, if (up) "wheel-up" else "wheel-down", true);
			try buttonEvent(client, allocator, if (up) "wheel-up" else "wheel-down", false);
			sleep.ms(30);
		}

		return std.fmt.allocPrint(allocator, "{{\"scrolled\":{d}}}", .{count});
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

		const command = try std.fmt.allocPrint(allocator, "export XDG_RUNTIME_DIR=/run/user/1000; " ++
			"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
			"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); " ++
			"hyprctl dispatch 'hl.dsp.global(\"quickshell:{s}\")'", .{glyph});

		const result = try self.guestExec(cid, &.{ "sh", "-lc", command }, allocator);
		if (result.code != 0) return error.UiFailed;

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"action\":\"{s}\"}}", .{ name, action });
	}

	fn releaseVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		vm.controller = try self.allocator.dupe(u8, "agent");
		const cid = vm.cid;

		if (vm.nvidia) {
			self.allocator.free(self.selected);
			self.selected = try self.allocator.dupe(u8, "");
			_ = audio.passthrough(self.io, self.allocator, false);
				self.mutex.unlock(self.io);
			self.hub.publish();
			return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"agent\",\"backend\":\"nvidia\"}}", .{vm.name});
		}

		if (vm.tier == .warm or vm.tier == .parked) {
			if (vm.qmp) |client| {
				_ = client.execute(null, "balloon", "{\"value\":0}") catch {};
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
		self.startPump(vm);
		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"controller\":\"agent\"}}", .{vm.name});
	}

	fn keyVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		const keys = json.listAt(args, "keys");

		if (keys.len == 0) return error.MissingArgs;

		const asked = json.integer(json.field(args, "hold"));
		const hold = std.math.clamp(if (asked == 0) 30 else asked, 10, 10000);

		if (self.sandboxCid(name)) |cid| {
			const names = try allocator.alloc([]const u8, keys.len);
			for (keys, 0..) |item, index| names[index] = json.text(item);
			try self.sandboxRun(cid, try sandbox.keyArgv(allocator, names, hold), allocator);
			return allocator.dupe(u8, "{\"ok\":true}");
		}

		var body: std.Io.Writer.Allocating = .init(allocator);
		const writer = &body.writer;
		try writer.writeAll("{\"keys\":[");

		for (keys, 0..) |item, index| {
			if (index > 0) try writer.writeAll(",");

			const key = input.hardwareOf(json.text(item)) orelse blk: {
				break :blk try std.ascii.allocLowerString(allocator, json.text(item));
			};

			try writer.writeAll("{\"type\":\"qcode\",\"data\":");
			try std.json.Stringify.encodeJsonString(key, .{}, writer);
			try writer.writeAll("}");
		}

		try writer.print("],\"hold-time\":{d}}}", .{hold});

		const client = self.qmpOf(name) orelse return error.NotRunning;
		_ = client.execute(allocator, "send-key", body.written()) catch return error.KeyFailed;

		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn typeVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		const text = json.textAt(args, "text");

		if (self.sandboxCid(name)) |cid| {
			try self.sandboxRun(cid, &.{ "wtype", "--", text }, allocator);
			return std.fmt.allocPrint(allocator, "{{\"typed\":{d}}}", .{text.len});
		}

		const client = self.qmpOf(name) orelse return error.NotRunning;

		var count: usize = 0;

		for (text) |char| {
			const key = input.keyOf(char) orelse continue;

			var body: std.Io.Writer.Allocating = .init(allocator);
			const writer = &body.writer;
			try writer.writeAll("{\"keys\":[");

			if (key.shift) try writer.writeAll("{\"type\":\"qcode\",\"data\":\"shift\"},");

			try writer.writeAll("{\"type\":\"qcode\",\"data\":");
			try std.json.Stringify.encodeJsonString(key.code, .{}, writer);
			try writer.writeAll("}],\"hold-time\":15}");

			_ = client.execute(allocator, "send-key", body.written()) catch continue;
			count += 1;
			sleep.ms(8);
		}

		return std.fmt.allocPrint(allocator, "{{\"typed\":{d}}}", .{count});
	}

	fn clickVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		const x = json.numberAt(args, "x");
		const y = json.numberAt(args, "y");
		const button = if (std.mem.eql(u8, json.textAt(args, "button"), "right")) "right" else "left";

		if (self.sandboxCid(name)) |cid| {
			const code = sandbox.buttonCode(button);
			try self.sandboxPointer(cid, &.{
				.{ .kind = .move, .x = @intFromFloat(@round(x)), .y = @intFromFloat(@round(y)) },
				.{ .kind = .wait, .value = 40 },
				.{ .kind = .down, .value = code },
				.{ .kind = .wait, .value = 40 },
				.{ .kind = .up, .value = code },
			}, allocator);
			return allocator.dupe(u8, "{\"ok\":true}");
		}

		const client = self.qmpOf(name) orelse return error.NotRunning;

		try pointer(self.io, client, allocator, x, y, self.screenOf(name));
		try buttonEvent(client, allocator, button, true);
		sleep.ms(40);
		try buttonEvent(client, allocator, button, false);

		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn moveVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;

		if (self.sandboxCid(name)) |cid| {
			try self.sandboxPointer(cid, &.{.{ .kind = .move, .x = @intFromFloat(@round(json.numberAt(args, "x"))), .y = @intFromFloat(@round(json.numberAt(args, "y"))) }}, allocator);
			return allocator.dupe(u8, "{\"ok\":true}");
		}

		const client = self.qmpOf(name) orelse return error.NotRunning;

		try pointer(self.io, client, allocator, json.numberAt(args, "x"), json.numberAt(args, "y"), self.screenOf(name));

		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn dragVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		if (self.humanHolds(name) and !humanRequest(args)) return error.HumanControl;
		const from = [2]f64{ json.numberAt(args, "x"), json.numberAt(args, "y") };
		const to = [2]f64{ json.numberAt(args, "toX"), json.numberAt(args, "toY") };
		const steps: usize = @intCast(std.math.clamp(json.integer(json.field(args, "steps")), 0, 200));
		const button = if (std.mem.eql(u8, json.textAt(args, "button"), "right")) "right" else "left";

		if (self.sandboxCid(name)) |cid| {
			const code = sandbox.buttonCode(button);
			const count = if (steps > 0) steps else 16;
			var ops: std.ArrayList(sandbox.Op) = .empty;
			try ops.appendSlice(allocator, &.{
				.{ .kind = .move, .x = @intFromFloat(@round(from[0])), .y = @intFromFloat(@round(from[1])) },
				.{ .kind = .wait, .value = 40 },
				.{ .kind = .down, .value = code },
				.{ .kind = .wait, .value = 60 },
			});
			for (1..count + 1) |index| {
				const at = dragPoint(from, to, index, count);
				try ops.appendSlice(allocator, &.{ .{ .kind = .move, .x = @intFromFloat(@round(at[0])), .y = @intFromFloat(@round(at[1])) }, .{ .kind = .wait, .value = 16 } });
			}
			try ops.appendSlice(allocator, &.{ .{ .kind = .wait, .value = 60 }, .{ .kind = .up, .value = code } });
			try self.sandboxPointer(cid, ops.items, allocator);
			return allocator.dupe(u8, "{\"ok\":true}");
		}

		const client = self.qmpOf(name) orelse return error.NotRunning;
		const screen = self.screenOf(name);

		try pointer(self.io, client, allocator, from[0], from[1], screen);
		sleep.ms(40);
		try buttonEvent(client, allocator, button, true);
		sleep.ms(60);

		const count = if (steps > 0) steps else 16;
		for (1..count + 1) |index| {
			const at = dragPoint(from, to, index, count);
			try pointer(self.io, client, allocator, at[0], at[1], screen);
			sleep.ms(16);
		}

		sleep.ms(60);
		try buttonEvent(client, allocator, button, false);

		return allocator.dupe(u8, "{\"ok\":true}");
	}

	fn waitVm(self: *Vms, args: json.Value, allocator: Allocator) ![]u8 {
		const name = json.textAt(args, "name");
		const until = json.textAt(args, "until");
		const timeout = if (json.integer(json.field(args, "timeout")) > 0) json.integer(json.field(args, "timeout")) else 30000;
		const cid = self.cidOf(name) orelse return error.NotFound;
		const target = self.targetOf(cid);

		const start = fmt.nowMs(self.io);
		var waited: i64 = 0;

		while (fmt.nowMs(self.io) - start < timeout) {
			waited = fmt.nowMs(self.io) - start;

			if (std.mem.eql(u8, until, "guest")) {
				if (vsock.state(self.io, allocator, target)) |_| {
					return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{waited});
				} else |_| {}
			} else if (std.mem.startsWith(u8, until, "exec:")) {
				const command = until["exec:".len..];
				const result = vsock.exec(self.io, allocator, target, &.{ "sh", "-lc", command }) catch null;

				if (result) |value| {
					if (value.code == 0) return std.fmt.allocPrint(allocator, "{{\"waited\":{d},\"out\":\"ok\"}}", .{waited});
				}
			} else if (std.mem.startsWith(u8, until, "sleep:")) {
				const ms = std.fmt.parseInt(i64, until["sleep:".len..], 10) catch 0;
				sleep.ms(@intCast(@max(ms, 0)));
				return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{ms});
			} else {
				if (vsock.state(self.io, allocator, target)) |body| {
					if (std.mem.indexOf(u8, body, until) != null) return std.fmt.allocPrint(allocator, "{{\"waited\":{d}}}", .{waited});
				} else |_| {}
			}

			sleep.ms(100);
		}

		return error.Timeout;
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

		self.mutex.lockUncancelable(self.io);
		const source = self.findLocked(from) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		if (self.findLocked(name) != null) {
			self.mutex.unlock(self.io);
			return error.NameTaken;
		}

		const cores = source.cores;
		const mem = source.mem_mb;
		const gl = source.gl;
		const nvidia_backend = source.nvidia;
		const source_disk = try self.allocator.dupe(u8, source.disk);
		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);

		const dir = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs", name });
		try std.Io.Dir.cwd().createDirPath(self.io, dir);
		const target = try std.fs.path.join(self.allocator, &.{ dir, "disk.qcow2" });

		const result = try exec.run(self.io, allocator, &.{ "qemu-img", "convert", "-O", "qcow2", "-U", source_disk, target });
		defer result.deinit(allocator);

		if (result.code != 0) return error.ForkFailed;

		const vm = try self.allocator.create(Vm);
		vm.* = .{
			.name = try self.allocator.dupe(u8, name),
			.dir = dir,
			.disk = target,
			.agent = try self.allocator.dupe(u8, "agent"),
			.controller = try self.allocator.dupe(u8, "agent"),
			.harness = try self.allocator.dupe(u8, ""),
			.session = try self.allocator.dupe(u8, ""),
			.cid = cid,
			.cores = cores,
			.mem_mb = mem,
			.gl = gl,
			.nvidia = nvidia_backend,
			.tier = .off,
			.created_ms = fmt.nowMs(self.io),
			.used_ms = fmt.nowMs(self.io),
			.destroy_ms = idleDestroyDefault(),
		};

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
			if (vm.cid == cid and vm.sandbox) return .{ .path = vm.socket };
		}
		return .{ .cid = cid };
	}

	fn sandboxSocket(self: *Vms, name: []const u8) ![]u8 {
		const sandbox_dir = try sandbox.dir(self.allocator, proc.runtimeDir(self.io, self.allocator), name);
		defer self.allocator.free(sandbox_dir);
		return sandbox.socket(self.allocator, sandbox_dir);
	}

	fn createSandbox(self: *Vms, name: []const u8, cid: u32, args: json.Value, allocator: Allocator) ![]u8 {
		const vm = try self.allocator.create(Vm);
		vm.* = .{
			.name = try self.allocator.dupe(u8, name),
			.dir = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs", name }),
			.disk = try self.allocator.dupe(u8, ""),
			.agent = try self.allocator.dupe(u8, json.textAt(args, "agent")),
			.controller = try self.allocator.dupe(u8, "agent"),
			.harness = try self.allocator.dupe(u8, json.textAt(args, "harness")),
			.session = try self.allocator.dupe(u8, json.textAt(args, "session")),
			.cid = cid,
			.cores = @intCast(std.math.clamp(json.integer(json.field(args, "cores")), 0, 32)),
			.mem_mb = @intCast(std.math.clamp(json.integer(json.field(args, "mem")), 0, 65536)),
			.gl = false,
			.sandbox = true,
			.socket = try self.sandboxSocket(name),
			.created_ms = fmt.nowMs(self.io),
			.used_ms = fmt.nowMs(self.io),
			.destroy_ms = destroyIdleOf(args),
		};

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

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"cid\":{d},\"pid\":{d},\"backend\":\"sandbox\"}}", .{ vm.name, vm.cid, vm.pid });
	}

	fn bootSandbox(self: *Vms, vm: *Vm) !void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const runtime = proc.runtimeDir(self.io, allocator);
		const wayland = proc.env(self.io, allocator, "WAYLAND_DISPLAY") orelse return error.NoHostWayland;
		const sandbox_dir = try sandbox.dir(allocator, runtime, vm.name);

		std.Io.Dir.cwd().deleteTree(self.io, sandbox_dir) catch {};
		try std.Io.Dir.cwd().createDirPath(self.io, sandbox_dir);
		try std.Io.Dir.cwd().createDirPath(self.io, vm.dir);

		const repo = proc.repo(self.io, allocator);
		const bin = if (proc.exists(self.io, try std.fs.path.join(allocator, &.{ vm.dir, "dev" }))) try self.devBin(allocator, vm.dir, repo) else "";
		const argv = try sandbox.argv(allocator, .{
			.name = vm.name,
			.repo = repo,
			.home = proc.home(self.io, allocator),
			.runtime = runtime,
			.wayland = wayland,
			.dir = sandbox_dir,
			.state = vm.dir,
			.bin = bin,
			.path = proc.env(self.io, allocator, "PATH") orelse "/usr/local/bin:/usr/bin",
		});
		for ([_][]const u8{ "upper", "work" }) |kind| {
			for (sandbox.overlay_names) |overlay| try std.Io.Dir.cwd().createDirPath(self.io, try std.fs.path.join(allocator, &.{ vm.dir, kind, overlay }));
		}

		const group = cgroup.Cgroup.create(self.io, self.allocator, vm.name, vm.mem_mb, vm.cores) catch null;
		vm.cgroup = group;
		if (group) |value| value.freeze(self.io, allocator, false, "Hyprland");
		const spawn_argv = if (group) |value| try std.mem.concat(allocator, []const u8, &.{ &.{ "sh", "-c", "echo $$ > \"$0/cgroup.procs\" && exec \"$@\"", value.path }, argv }) else argv;

		hostRule(self.io, allocator, true);
		defer hostRule(self.io, allocator, false);

		const child = exec.spawn(self.io, .{ .argv = spawn_argv, .stdin = .ignore, .stdout = .ignore, .stderr = .ignore }) catch return error.SandboxSpawnFailed;
		vm.pid = child.id orelse 0;
		vm.qemu_child = child;

		var attempt: usize = 0;
		while (vm.init_pid == 0 and attempt < 100) : (attempt += 1) {
			vm.init_pid = sandbox.initPid(self.io, allocator, vm.pid);
			if (vm.init_pid == 0) sleep.ms(20);
		}
		if (vm.init_pid == 0) return error.SandboxSpawnFailed;

		attempt = 0;
		while (attempt < 200) : (attempt += 1) {
			if (sandboxWindow(self.io, allocator, vm.init_pid) != 0) break;
			sleep.ms(50);
		}

		vm.tier = .hot;
		vm.used_ms = fmt.nowMs(self.io);
		self.writeMeta(vm);
	}

	/// `--dev`: `<run dir>/bin/yudaemond` and `yudae` point at the repo's `build/bin/yudaemond`, first
	/// on the sandbox's PATH, so the sandbox runs the daemon as built, with its `build/lib` shim.
	fn devBin(self: *Vms, allocator: Allocator, run_dir: []const u8, repo: []const u8) ![]const u8 {
		const built = try std.fs.path.join(allocator, &.{ repo, "build", "bin", "yudaemond" });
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

		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name).?;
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
		const cid = self.nextCidLocked();
		self.mutex.unlock(self.io);

		const vm = try self.allocator.create(Vm);
		vm.* = .{
			.name = try self.allocator.dupe(u8, name),
			.dir = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs", name }),
			.disk = try self.allocator.dupe(u8, ""),
			.agent = try self.allocator.dupe(u8, "agent"),
			.controller = try self.allocator.dupe(u8, "agent"),
			.harness = try self.allocator.dupe(u8, ""),
			.session = try self.allocator.dupe(u8, ""),
			.cid = cid,
			.cores = 0,
			.mem_mb = 0,
			.gl = false,
			.sandbox = true,
			.socket = try self.sandboxSocket(name),
			.tier = .off,
			.created_ms = fmt.nowMs(self.io),
			.used_ms = fmt.nowMs(self.io),
			.destroy_ms = idleDestroyDefault(),
		};

		try self.copyUpper(source, vm.dir, allocator);
		self.writeMeta(vm);

		self.mutex.lockUncancelable(self.io);
		try self.list.append(self.allocator, vm);
		self.mutex.unlock(self.io);

		self.hub.publish();

		return std.fmt.allocPrint(allocator, "{{\"name\":\"{s}\",\"from\":\"{s}\",\"cid\":{d}}}", .{ name, from, cid });
	}

	fn stopSandbox(self: *Vms, vm: *Vm) void {
		if (!vm.sandbox) return;

		const init_pid = if (vm.init_pid > 0) vm.init_pid else sandbox.initPid(self.io, self.allocator, vm.pid);
		if (init_pid > 0) std.posix.kill(init_pid, std.posix.SIG.KILL) catch {};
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

	fn sandboxPointer(self: *Vms, cid: u32, ops: []const sandbox.Op, allocator: Allocator) !void {
		var exe_buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
		const exe = try allocator.dupe(u8, proc.selfExe(self.io, &exe_buffer));
		try self.sandboxRun(cid, try sandbox.pointerArgv(allocator, exe, ops), allocator);
	}

	/// The sandbox's nested Hyprland is one window on the host: view moves it
	/// onto the active workspace and focuses it, release hides it again.
	fn sandboxView(self: *Vms, name: []const u8, show: bool, allocator: Allocator) ![]u8 {
		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(name) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		vm.controller = try self.allocator.dupe(u8, if (show) "human" else "agent");
		vm.used_ms = fmt.nowMs(self.io);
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
		self.mutex.lockUncancelable(self.io);
		const vm = self.findLocked(json.textAt(args, "name")) orelse {
			self.mutex.unlock(self.io);
			return error.NotFound;
		};
		const init_pid = vm.init_pid;
		self.mutex.unlock(self.io);
		if (init_pid == 0) return error.NotRunning;

		const path = json.textAt(args, "path");
		const raw_to = json.textAt(args, "to");

		if (push) {
			const to = if (raw_to.len > 0) raw_to else path;
			if (!safePath(to)) return error.BadPath;
			const body = try proc.readFile(self.io, allocator, path);
			try proc.writeFile(self.io, try sandbox.hostPath(allocator, init_pid, to), body);
			return std.fmt.allocPrint(allocator, "{{\"path\":\"{s}\",\"bytes\":{d}}}", .{ to, body.len });
		}

		if (std.mem.indexOf(u8, raw_to, "..") != null) return error.BadPath;
		const to = if (raw_to.len > 0 and raw_to[0] != '/') try std.fs.path.join(allocator, &.{ proc.repo(self.io, self.allocator), raw_to }) else raw_to;
		if (!safePath(path) or !safePath(to)) return error.BadPath;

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
				vm.tier.text(),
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
		if (value <= 0) return @min(4096, self.limit.mem_mb);
		return @intCast(@min(@as(i64, self.limit.mem_mb), value));
	}

	fn coresOf(self: *Vms, args: json.Value) u32 {
		const value = json.integer(json.field(args, "cores"));
		if (value <= 0) return @min(self.limit.cores, 2);
		return @intCast(@min(@as(i64, self.limit.cores), value));
	}

	fn usedMemLocked(self: *Vms) u64 {
		var total: u64 = 0;
		for (self.list.items) |vm| {
			if (vm.tier != .off) total += vm.mem_mb;
		}
		return total;
	}

	fn glCountLocked(self: *Vms) u32 {
		var total: u32 = 0;
		for (self.list.items) |vm| {
			if (vm.tier != .off and vm.gl) total += 1;
		}
		return total;
	}

	fn usedCoresLocked(self: *Vms) u64 {
		var total: u64 = 0;
		for (self.list.items) |vm| {
			if (vm.tier != .off) total += vm.cores;
		}
		return total;
	}

	fn nextCidLocked(self: *Vms) u32 {
		var cid: u32 = 3;
		for (self.list.items) |vm| {
			if (vm.cid >= cid) cid = vm.cid + 1;
		}
		return cid;
	}

	fn findLocked(self: *Vms, name: []const u8) ?*Vm {
		for (self.list.items) |vm| {
			if (std.mem.eql(u8, vm.name, name)) return vm;
		}
		return null;
	}

	fn cidOf(self: *Vms, name: []const u8) ?u32 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		return vm.cid;
	}

	fn tierOf(self: *Vms, name: []const u8) tiers.Tier {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return .off;
		return vm.tier;
	}

	fn diskOf(self: *Vms, name: []const u8) ?[]const u8 {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		return vm.disk;
	}

	fn qmpOf(self: *Vms, name: []const u8) ?*qmp.Qmp {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const vm = self.findLocked(name) orelse return null;
		return vm.qmp;
	}

	fn cloneDisk(self: *Vms, name: []const u8, from: []const u8) ![]u8 {
		const source = self.diskOf(from) orelse return error.NotFound;
		const dir = try std.fs.path.join(self.allocator, &.{ proc.repo(self.io, self.allocator), "vm", "runs", name });
		try std.Io.Dir.cwd().createDirPath(self.io, dir);

		const target = try std.fs.path.join(self.allocator, &.{ dir, "disk.qcow2" });
		const result = try exec.run(self.io, self.allocator, &.{ "qemu-img", "create", "-f", "qcow2", "-F", "qcow2", "-b", source, target, "32G" });
		defer result.deinit(self.allocator);

		if (result.code != 0) return error.ForkFailed;
		return target;
	}
};

/// The host rule that hides a sandbox's window is on only while one boots,
/// so other nested Hyprland windows are never matched.
/// The first failing scenario step: its 1-based number, action, error, the step as written and,
/// for a wrong exit code, what the step returned.
fn failure(allocator: Allocator, index: usize, step: json.Value, err: []const u8, got: []const u8) ![]u8 {
	return std.fmt.allocPrint(allocator, "{{\"step\":{d},\"do\":{f},\"error\":\"{s}\",\"detail\":{f},\"got\":{s}}}", .{
		index + 1,
		std.json.fmt(json.textAt(step, "do"), .{}),
		err,
		std.json.fmt(step, .{}),
		got,
	});
}

const guest_environment =
	"export XDG_RUNTIME_DIR=/run/user/1000; " ++
	"export WAYLAND_DISPLAY=$(basename $(ls /run/user/1000/wayland-* 2>/dev/null | grep -v '\\.lock$' | head -1)); " ++
	"export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1); ";

fn execArgs(allocator: Allocator, name: []const u8, command: []const u8) !json.Value {
	var out: std.Io.Writer.Allocating = .init(allocator);
	try out.writer.writeAll("{\"name\":");
	try std.json.Stringify.encodeJsonString(name, .{}, &out.writer);
	try out.writer.writeAll(",\"cmd\":");
	try std.json.Stringify.encodeJsonString(command, .{}, &out.writer);
	try out.writer.writeAll("}");
	return (try json.parse(allocator, out.written())).value;
}

/// One guest exec reply holds at most 32 MiB of JSON, and one shell argument 128 KiB, so files
/// travel in pieces: 8 MiB out of the guest, 64 KiB into it.
const pull_piece = 8 * 1024 * 1024;
const push_piece = 64 * 1024;
const max_transfer = 2 * 1024 * 1024 * 1024;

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

fn balloonBytes(mem_mb: u32) u64 {
	return @as(u64, mem_mb) * 1024 * 1024 * 3 / 4;
}

test "the balloon target fits a four gigabyte guest" {
	try std.testing.expectEqual(@as(u64, 3221225472), balloonBytes(4096));
}

test "the idle destroy ignores the off switch and fires past the deadline" {
	try std.testing.expect(!idleDestroy(0, 0, 86400000));
	try std.testing.expect(!idleDestroy(1000, 5000, 5500));
	try std.testing.expect(idleDestroy(1000, 5000, 7000));
}

fn safePath(path: []const u8) bool {
	if (path.len == 0 or path.len > 256) return false;
	if (std.mem.indexOfScalar(u8, path, '\'') != null) return false;
	return path[0] == '/';
}

fn validName(name: []const u8) bool {
	if (name.len == 0 or name.len > 64) return false;

	for (name) |char| {
		if (std.ascii.isAlphanumeric(char)) continue;
		if (char == '-' or char == '_') continue;
		return false;
	}

	return true;
}

fn idleDestroyDefault() i64 {
	const raw = std.c.getenv("YUDAE_VM_IDLE_DESTROY_MS") orelse return 86400000;
	return @max(std.fmt.parseInt(i64, std.mem.span(raw), 10) catch 86400000, 0);
}

fn destroyIdleOf(args: json.Value) i64 {
	if (json.field(args, "destroyIdleMs")) |value| return @max(json.integer(value), 0);
	return idleDestroyDefault();
}

fn idleDestroy(destroy_ms: i64, used_ms: i64, now: i64) bool {
	return destroy_ms > 0 and now - used_ms > destroy_ms;
}

fn waitFile(io: Io, path: []const u8, timeout_ms: i64) !bool {
	const start = fmt.nowMs(io);

	while (fmt.nowMs(io) - start < timeout_ms) {
		if (proc.exists(io, path)) return true;
		sleep.ms(2);
	}

	return false;
}

fn qemuEnv(allocator: Allocator, argv: []const []const u8, pulse_sink: bool, alsa_config: []const u8) ![]const []const u8 {
	if (!pulse_sink and alsa_config.len == 0) return argv;
	const out = try allocator.alloc([]const u8, argv.len + 3);
	var at: usize = 0;
	out[at] = "/usr/bin/env";
	at += 1;
	if (pulse_sink) {
		out[at] = "PULSE_SINK=yudae-vm";
		at += 1;
	}
	if (alsa_config.len > 0) {
		out[at] = try std.fmt.allocPrint(allocator, "ALSA_CONFIG_PATH={s}", .{alsa_config});
		at += 1;
	}
	@memcpy(out[at .. at + argv.len], argv);
	return out[0 .. at + argv.len];
}

fn kill(pid: i32) void {
	std.posix.kill(pid, std.posix.SIG.TERM) catch return;
}

fn killGroup(pid: i32) void {
	std.posix.kill(-pid, std.posix.SIG.KILL) catch {
		std.posix.kill(pid, std.posix.SIG.KILL) catch {};
	};
}

fn pointer(io: Io, client: *qmp.Qmp, allocator: Allocator, x: f64, y: f64, screen: [2]u32) !void {
	_ = io;
	const width: f64 = @floatFromInt(if (screen[0] > 0) screen[0] else 2560);
	const height: f64 = @floatFromInt(if (screen[1] > 0) screen[1] else 1440);
	const px: i64 = @intFromFloat(@max(0, @min(32767, x / width * 32767.0)));
	const py: i64 = @intFromFloat(@max(0, @min(32767, y / height * 32767.0)));

	var body: std.Io.Writer.Allocating = .init(allocator);
	const writer = &body.writer;
	try writer.print("{{\"events\":[{{\"type\":\"abs\",\"data\":{{\"axis\":\"x\",\"value\":{d}}}}},{{\"type\":\"abs\",\"data\":{{\"axis\":\"y\",\"value\":{d}}}}}]}}", .{ px, py });

	_ = client.execute(allocator, "input-send-event", body.written()) catch return error.InputFailed;
}

fn dragPoint(from: [2]f64, to: [2]f64, index: usize, count: usize) [2]f64 {
	const t: f64 = @as(f64, @floatFromInt(index)) / @as(f64, @floatFromInt(@max(count, 1)));
	return .{ from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t };
}

test "a drag walks from the press point to the release point" {
	const first = dragPoint(.{ 10, 20 }, .{ 110, 220 }, 1, 4);
	try std.testing.expectEqual(@as(f64, 35), first[0]);
	try std.testing.expectEqual(@as(f64, 70), first[1]);
	const last = dragPoint(.{ 10, 20 }, .{ 110, 220 }, 4, 4);
	try std.testing.expectEqual(@as(f64, 110), last[0]);
	try std.testing.expectEqual(@as(f64, 220), last[1]);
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

test "the vm json carries the agent fields" {
	var vm: Vm = .{
		.name = @constCast("demo"),
		.dir = @constCast(""),
		.disk = @constCast(""),
		.agent = @constCast("agent-1"),
		.controller = @constCast("agent"),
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

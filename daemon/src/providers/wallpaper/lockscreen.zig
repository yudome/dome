const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const image = @import("../../lib/media/image.zig");
const sleep_watch = @import("../../lib/sys/sleep_watch.zig");
const Settings = @import("../../services/settings.zig").Settings;
const idle = @import("../../lib/desktop/idle.zig");
const wallmod = @import("../../lib/media/wallpaper.zig");
const wallpaper = @import("wallpaper.zig");
const stills = @import("stills.zig");
const exec = @import("../../lib/sys/exec.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const terminal = @import("../../engines/terminal/engine.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const preview_px = 2560;
const preview_quality = 90;

const EntryOut = struct {
	source: []const u8,
	video: bool,
	loop: ?bool = null,
	still: ?f64 = null,
	settleMs: ?i64 = null,
	curve: ?f64 = null,
	first: ?[]const u8 = null,
	rest: ?[]const u8 = null,
	grid: ?[]const u8 = null,
	live: ?bool = null,
};

const UserOut = struct { name: []const u8, home: []const u8 };
const SessionOut = struct { name: []const u8, exec: []const []const u8 };
const ProfileOut = struct { lock: EntryOut, greeter: EntryOut, users: []const UserOut, sessions: []const SessionOut };

/// Locks the shell on logind `Lock` and before sleep, and writes the wallpaper profile the lock
/// screen and the greeter both read from `/var/tmp/yudae-lockscreen/<machine-id>/profile.json`.
const verbs = [_][]const u8{ "suspend", "reboot", "poweroff" };

pub const Lockscreen = struct {
	pub const Awake = struct { ctx: *anyopaque, wanted: *const fn (*anyopaque) bool };
	const SleepWatch = sleep_watch.Watch(Lockscreen);

	allocator: Allocator,
	io: Io,
	hub: *Hub,
	wallpaper: ?*wallpaper.Wallpaper = null,
	stills: ?*stills.Stills = null,
	terminal: ?*terminal.Terminal = null,
	locked: std.atomic.Value(bool) = .init(false),
	by_idle: std.atomic.Value(bool) = .init(false),
	braced: std.atomic.Value(bool) = .init(false),
	lock_after: std.atomic.Value(u32) = .init(0),
	sleep_after: std.atomic.Value(u32) = .init(0),
	awake: ?Awake = null,
	reachable: ?Awake = null,
	mutex: std.Io.Mutex = .init,
	profile: []u8 = &.{},
	generation: std.atomic.Value(u64) = .init(0),
	switches: std.atomic.Value(u64) = .init(0),
	on_lock: ?stills.Hook = null,
	on_unlock: ?stills.Hook = null,
	sleep_watch: SleepWatch = undefined,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Lockscreen {
		const self = try allocator.create(Lockscreen);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub };
		return self;
	}

	pub const commands = [_]catalog.Command(Lockscreen){
		.{ .spec = .{ .name = "lock", .summary = "Lock the session", .args = &.{catalog.b("lock")}, .safety = .safe }, .run = cmdLock },
		.{ .spec = .{ .name = "unlock", .summary = "Unlock the session", .args = &.{catalog.b("unlock")}, .safety = .safe, .hidden = true }, .run = cmdUnlock },
		.{ .spec = .{ .name = "power", .summary = "Suspend, reboot or power off", .args = &.{catalog.e("power", &verbs)}, .safety = .confirm }, .run = cmdPower },
	};

	pub const calls = [_]catalog.Call(Lockscreen){
		.{ .spec = .{ .name = "turn", .summary = "Suspend, reboot or power off, and say when the system refuses", .args = &.{catalog.e("power", &verbs)}, .safety = .confirm, .hidden = true }, .run = callTurn },
	};

	pub fn provider(self: *Lockscreen) hubmod.Provider {
		return hubmod.Provider.of(Lockscreen, "lockscreen", self);
	}

	fn cmdLock(self: *Lockscreen, value: json.Value) void {
		if (json.flag(value, "lock")) self.lock();
	}

	fn cmdUnlock(self: *Lockscreen, value: json.Value) void {
		if (json.flag(value, "unlock")) self.unlock();
	}

	fn cmdPower(self: *Lockscreen, value: json.Value) void {
		const verb = json.textAt(value, "power");
		if (verb.len > 0) self.power(verb);
	}

	fn callTurn(self: *Lockscreen, value: json.Value, allocator: Allocator) anyerror![]u8 {
		const verb = json.textAt(value, "power");
		for (verbs) |name| if (std.mem.eql(u8, name, verb)) {
			try order(self.io, allocator, &.{ "systemctl", name });
			return allocator.dupe(u8, "{}");
		};
		return error.InvalidArguments;
	}

	fn order(io: Io, allocator: Allocator, argv: []const []const u8) !void {
		const result = try exec.run(io, allocator, argv);
		defer result.deinit(allocator);
		if (result.code != 0) return error.PowerRefused;
	}

	pub fn render(self: *Lockscreen, writer: *Writer) !void {
		try writer.print("{{\"locked\":{},\"idle\":{},\"profile\":", .{ self.locked.load(.monotonic), self.by_idle.load(.monotonic) });
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		try writer.writeAll(if (self.profile.len > 0) self.profile else "null");
		try writer.writeAll("}");
	}

	pub fn start(self: *Lockscreen) !void {
		var buffer: [512]u8 = undefined;
		if (self.marker(&buffer, "locked")) |flag| self.locked.store(proc.exists(self.io, flag), .monotonic);
		if (self.terminal) |engine| engine.lock(self.locked.load(.monotonic));
		self.loadProfile();
		self.sleep_watch = .{ .context = self, .before = beforeSleep, .after = afterSleep, .lock = onLock, .why = "lock the screen first" };
		const thread = try std.Thread.spawn(.{}, SleepWatch.run, .{&self.sleep_watch});
		thread.detach();
		const watch = try std.Thread.spawn(.{}, idle.run, .{ Lockscreen, self });
		watch.detach();
		self.refresh();
	}

	pub fn patience(self: *Lockscreen, slot: idle.Slot) u32 {
		if (self.awake) |awake| if (awake.wanted(awake.ctx)) return 0;
		const locked = self.locked.load(.monotonic);
		return switch (slot) {
			.lock => if (locked) 0 else self.lock_after.load(.monotonic),
			.sleep => if (locked) self.sleep_after.load(.monotonic) else 0,
		};
	}

	pub fn idled(self: *Lockscreen, slot: idle.Slot) void {
		if (self.patience(slot) == 0) return;
		switch (slot) {
			.lock => {
				self.by_idle.store(true, .monotonic);
				self.setLocked(true);
			},
			.sleep => if (self.isReachable()) self.dark() else self.power("suspend"),
		}
	}

	fn isReachable(self: *Lockscreen) bool {
		const remote = self.reachable orelse return false;
		return remote.wanted(remote.ctx);
	}

	/// The computer stays up for others, its monitors do not. Hyprland lights them again on a key or a mouse move.
	fn dark(self: *Lockscreen) void {
		const done = hypr.ctl(self.io, self.allocator, &.{ "dispatch", "hl.dsp.dpms({ action = \"off\" })" }) catch return;
		done.deinit(self.allocator);
	}

	pub fn lock(self: *Lockscreen) void {
		self.setLocked(true);
	}

	pub fn unlock(self: *Lockscreen) void {
		self.by_idle.store(false, .monotonic);
		self.setLocked(false);
	}

	/// The flag in `$XDG_RUNTIME_DIR` outlives a shell or daemon crash, so a restart locks again.
	fn setLocked(self: *Lockscreen, on: bool) void {
		var buffer: [512]u8 = undefined;
		if (self.marker(&buffer, "locked")) |flag| {
			if (on or self.braced.load(.acquire)) proc.writeFile(self.io, flag, "locked\n") catch {} else std.Io.Dir.cwd().deleteFile(self.io, flag) catch {};
		}
		if (self.terminal) |engine| engine.lock(on);
		if (self.locked.swap(on, .monotonic) == on) return;
		_ = self.switches.fetchAdd(1, .monotonic);
		if (if (on) self.on_lock else self.on_unlock) |hook| hook.run(hook.ctx);
		self.hub.publish();
	}

	/// Leaves the flag as if locked, so that a crash ends locked, without locking now.
	pub fn brace(self: *Lockscreen, on: bool) void {
		self.braced.store(on, .release);
		var buffer: [512]u8 = undefined;
		const flag = self.marker(&buffer, "locked") orelse return;
		if (on or self.locked.load(.monotonic)) proc.writeFile(self.io, flag, "locked\n") catch {} else std.Io.Dir.cwd().deleteFile(self.io, flag) catch {};
	}

	/// A terminal wallpaper settled or the lock changed: the greeter's grid snapshot follows.
	pub fn snapshotThunk(ctx: *anyopaque, _: []const u8) void {
		const self: *Lockscreen = @ptrCast(@alignCast(ctx));
		self.refresh();
	}

	fn marker(_: *Lockscreen, buffer: []u8, what: []const u8) ?[]const u8 {
		const runtime = std.mem.span(std.c.getenv("XDG_RUNTIME_DIR") orelse "/tmp");
		const instance = std.mem.span(std.c.getenv("HYPRLAND_INSTANCE_SIGNATURE") orelse "session");
		return std.fmt.bufPrint(buffer, "{s}/yudae-{s}-{s}", .{ runtime, what, instance }) catch null;
	}

	/// Only these verbs run, so a client cannot pass systemctl anything else.
	pub fn power(self: *Lockscreen, verb: []const u8) void {
		for (verbs) |name| {
			if (!std.mem.eql(u8, name, verb)) continue;
			const thread = std.Thread.spawn(.{}, powerThread, .{ self, name }) catch return;
			thread.detach();
			return;
		}
	}

	fn powerThread(self: *Lockscreen, verb: []const u8) void {
		const result = exec.run(self.io, self.allocator, &.{ "systemctl", verb }) catch return;
		result.deinit(self.allocator);
	}

	fn loadProfile(self: *Lockscreen) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const dir = paths.profileDir(self.io, a);
		const file = std.fmt.allocPrint(a, "{s}/profile.json", .{dir}) catch return;
		const body = proc.readFile(self.io, a, file) catch return;
		self.publishProfile(body);
	}

	fn publishProfile(self: *Lockscreen, body: []const u8) void {
		const owned = self.allocator.dupe(u8, body) catch return;
		self.mutex.lockUncancelable(self.io);
		const old = self.profile;
		self.profile = owned;
		self.mutex.unlock(self.io);
		self.allocator.free(old);
		self.hub.publish();
	}

	pub fn refreshThunk(ctx: *anyopaque) void {
		const self: *Lockscreen = @ptrCast(@alignCast(ctx));
		self.refresh();
	}

	/// Rewrites the profile off the caller's thread; a newer call supersedes an older one.
	pub fn refresh(self: *Lockscreen) void {
		const generation = self.generation.fetchAdd(1, .monotonic) + 1;
		const thread = std.Thread.spawn(.{}, write, .{ self, generation }) catch return;
		thread.detach();
	}

	fn onLock(self: *Lockscreen) void {
		self.lock();
	}

	fn beforeSleep(self: *Lockscreen) void {
		if (self.terminal) |engine| engine.suspendFor(true);
		self.lock();
		sleep.ms(700);
	}

	fn afterSleep(self: *Lockscreen) void {
		if (self.terminal) |engine| engine.suspendFor(false);
		if (self.locked.load(.monotonic)) {
			const thread = std.Thread.spawn(.{}, refocus, .{self}) catch return;
			thread.detach();
		}
	}

	/// Suspend leaves Hyprland's keyboard focus on a lock surface that no longer exists;
	/// a warp to where the cursor already is re-resolves it, like the click that fixes it by hand.
	fn refocus(self: *Lockscreen) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		for ([_]u64{ 1200, 3000 }) |delay| {
			sleep.ms(delay);
			if (!self.locked.load(.monotonic)) return;

			const answer = hypr.request(self.io, a, "cursorpos") catch continue;
			const pos = cursorPosition(answer) orelse continue;
			const lua = std.fmt.allocPrint(a, "hl.dispatch(hl.dsp.cursor.move({{x = {s}, y = {s}}}))", .{ pos[0], pos[1] }) catch return;
			const result = if (hypr.usingLua(self.io, a))
				hypr.ctl(self.io, a, &.{ "eval", lua }) catch continue
			else
				hypr.ctl(self.io, a, &.{ "dispatch", "movecursor", pos[0], pos[1] }) catch continue;
			result.deinit(a);
		}
	}

	fn cursorPosition(text: []const u8) ?[2][]const u8 {
		const comma = std.mem.findScalar(u8, text, ',') orelse return null;
		const x = std.mem.trim(u8, text[0..comma], " \r\n\t");
		const y = std.mem.trim(u8, text[comma + 1 ..], " \r\n\t");
		_ = std.fmt.parseInt(i32, x, 10) catch return null;
		_ = std.fmt.parseInt(i32, y, 10) catch return null;
		return .{ x, y };
	}

	fn write(self: *Lockscreen, generation: u64) void {
		sleep.ms(150);
		if (self.generation.load(.monotonic) != generation) return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		const cfg = Settings.load(self.io, a) orelse return;
		self.lock_after.store(minutes(cfg.num("lockAfterMinutes", 0)), .monotonic);
		self.sleep_after.store(minutes(cfg.num("lockSleepAfterMinutes", 0)), .monotonic);
		const plugin = if (self.wallpaper) |source| source.activePlugin(a) else null;
		const desktop = if (plugin != null) grid_source else if (self.wallpaper) |source| source.activePath(a) orelse "" else "";
		const home = proc.home(self.io, a);
		const lock_src = pick(a, home, cfg.text("lockWallpaper", a) orelse "desktop", desktop, desktop);
		const greeter_src = pick(a, home, cfg.text("greeterWallpaper", a) orelse "lock", desktop, lock_src);
		const loop = cfg.flag("wallpaperLockLoop", true);

		const dir = paths.profileDir(self.io, a);
		if (!writable(self.io, a, dir)) {
			std.debug.print("yudaemond: lockscreen profile has no writable folder\n", .{});
			return;
		}

		var keep: std.ArrayListUnmanaged([]const u8) = .empty;
		const lock_out = self.describe(a, dir, lock_src, false, loop, &keep) catch |err| return report(err);
		const greeter = self.describe(a, dir, greeter_src, true, false, &keep) catch |err| return report(err);
		const users = writeUsers(a, proc.readFileOr(self.io, a, "/etc/passwd")) catch return;
		const sessions = self.writeSessions(a) catch return;
		const body = encode(a, ProfileOut{ .lock = lock_out, .greeter = greeter, .users = users, .sessions = sessions }) catch return;

		if (self.generation.load(.monotonic) != generation) return;
		const file = std.fmt.allocPrint(a, "{s}/profile.json", .{dir}) catch return;
		proc.writeFileAtomic(self.io, self.allocator, file, body) catch return;
		self.prune(a, dir, keep.items);
		self.publishProfile(body);
		std.debug.print("yudaemond: lockscreen profile {s}\n", .{file});
	}

	fn describe(self: *Lockscreen, a: Allocator, dir: []const u8, src: []const u8, copy: bool, loop: bool, keep: *std.ArrayListUnmanaged([]const u8)) !EntryOut {
		if (std.mem.eql(u8, src, grid_source)) return self.describeGrid(a, dir, !copy, keep);
		const stat = std.Io.Dir.cwd().statFile(self.io, src, .{}) catch return .{ .source = "", .video = false };
		const video = image.isVideo(src);
		var entry: stills.Entry = .{};
		if (video) {
			if (self.stills) |store| {
				entry = store.get(src);
				if (!entry.analysed) store.scan(&.{src});
			}
		}
		const still = if (video) entry.still() else 0;

		var hasher = std.hash.Wyhash.init(0);
		hasher.update(src);
		hasher.update(std.mem.asBytes(&stat.mtime.nanoseconds));
		hasher.update(std.mem.asBytes(&stat.size));
		hasher.update(std.mem.asBytes(&still));
		const key = hasher.final();

		var media: []const u8 = src;
		if (copy) {
			const ext = std.fs.path.extension(src);
			const name = try std.fmt.allocPrint(a, "{x}-media{s}", .{ key, ext });
			media = try std.fmt.allocPrint(a, "{s}/{s}", .{ dir, name });
			try keep.append(a, name);
			if (!proc.exists(self.io, media)) {
				const part = try std.fmt.allocPrint(a, "{s}.part", .{media});
				std.Io.Dir.cwd().copyFile(src, std.Io.Dir.cwd(), part, self.io, .{}) catch return error.CopyFailed;
				std.Io.Dir.cwd().rename(part, std.Io.Dir.cwd(), media, self.io) catch return error.CopyFailed;
			}
		}

		var first: []const u8 = media;
		var rest: []const u8 = media;
		if (video) {
			first = try self.frame(a, dir, key, "first", src, 0, keep);
			rest = try self.frame(a, dir, key, "still", src, still, keep);
		}

		return .{ .source = media, .video = video, .loop = video and loop, .still = still, .settleMs = entry.settle_ms, .curve = entry.curve, .first = first, .rest = rest };
	}

	/// The terminal wallpaper's latest grid, copied next to the profile: the lock streams it live
	/// and uses the file until the stream connects; the greeter has no daemon and shows the file.
	fn describeGrid(self: *Lockscreen, a: Allocator, dir: []const u8, live: bool, keep: *std.ArrayListUnmanaged([]const u8)) !EntryOut {
		const engine = self.terminal orelse return .{ .source = "", .video = false };
		const name = "grid.bin";
		const path = try std.fmt.allocPrint(a, "{s}/{s}", .{ dir, name });
		try keep.append(a, name);
		if (engine.latest(a)) |bytes| proc.writeFileAtomic(self.io, a, path, bytes) catch {};
		return .{ .source = "", .video = false, .grid = if (proc.exists(self.io, path)) path else "", .live = live };
	}

	fn frame(self: *Lockscreen, a: Allocator, dir: []const u8, key: u64, what: []const u8, src: []const u8, t: f64, keep: *std.ArrayListUnmanaged([]const u8)) ![]const u8 {
		const name = try std.fmt.allocPrint(a, "{x}-{s}.jpg", .{ key, what });
		try keep.append(a, name);
		const dest = try std.fmt.allocPrintSentinel(a, "{s}/{s}", .{ dir, name }, 0);
		if (proc.exists(self.io, dest)) return dest;
		const source = try a.dupeSentinel(u8, src, 0);
		if (!wallmod.thumb(source, t, preview_px, preview_quality, dest)) return "";
		return dest;
	}

	/// Every wayland session entry in name order; the greeter puts its own Hyprland entry first.
	fn writeSessions(self: *Lockscreen, a: Allocator) ![]const SessionOut {
		var dirs = std.mem.tokenizeScalar(u8, paths.dataDirs(self.io, a), ':');
		var seen: std.StringHashMapUnmanaged([]const u8) = .empty;
		var names: std.ArrayListUnmanaged([]const u8) = .empty;
		while (dirs.next()) |data| {
			const dir = try std.fs.path.join(a, &.{ data, "wayland-sessions" });
			var folder = std.Io.Dir.cwd().openDir(self.io, dir, .{ .iterate = true }) catch continue;
			defer folder.close(self.io);
			var it = folder.iterate();
			while (it.next(self.io) catch null) |item| {
				if (!std.mem.endsWith(u8, item.name, ".desktop") or seen.contains(item.name)) continue;
				const name = try a.dupe(u8, item.name);
				try seen.put(a, name, dir);
				try names.append(a, name);
			}
		}
		sortmod.stable([]const u8, names.items, {}, lessText);
		var out: std.ArrayListUnmanaged(SessionOut) = .empty;
		for (names.items) |name| {
			const body = proc.readFile(self.io, a, try std.fs.path.join(a, &.{ seen.get(name).?, name })) catch continue;
			const session = desktopSession(body) orelse continue;
			const label = if (session.name.len > 0) session.name else name[0 .. name.len - ".desktop".len];
			try out.append(a, .{ .name = label, .exec = try execArgs(a, session.exec) });
		}
		return out.toOwnedSlice(a);
	}

	fn prune(self: *Lockscreen, a: Allocator, dir: []const u8, keep: []const []const u8) void {
		var folder = std.Io.Dir.cwd().openDir(self.io, dir, .{ .iterate = true }) catch return;
		defer folder.close(self.io);
		var it = folder.iterate();
		next: while (it.next(self.io) catch null) |item| {
			if (std.mem.eql(u8, item.name, "profile.json") or std.mem.eql(u8, item.name, "settings.json") or std.mem.startsWith(u8, item.name, ".")) continue;
			for (keep) |name| if (std.mem.eql(u8, name, item.name)) continue :next;
			const path = std.fmt.allocPrint(a, "{s}/{s}", .{ dir, item.name }) catch continue;
			std.Io.Dir.cwd().deleteFile(self.io, path) catch {};
		}
	}
};

const grid_source = "grid:";

fn encode(a: Allocator, value: anytype) ![]u8 {
	return std.fmt.allocPrint(a, "{f}", .{std.json.fmt(value, .{ .emit_null_optional_fields = false })});
}

const Session = struct { name: []const u8, exec: []const u8 };

/// The greeter lists people who can log in: a regular uid and a shell that is not a refusal.
fn writeUsers(a: Allocator, passwd: []const u8) ![]const UserOut {
	var users: std.ArrayListUnmanaged(UserOut) = .empty;
	var lines = std.mem.splitScalar(u8, passwd, '\n');
	while (lines.next()) |line| {
		var it = std.mem.splitScalar(u8, line, ':');
		const name = it.next() orelse continue;
		_ = it.next() orelse continue;
		const uid = std.fmt.parseInt(u32, it.next() orelse continue, 10) catch continue;
		_ = it.next() orelse continue;
		_ = it.next() orelse continue;
		const home = it.next() orelse continue;
		const shell = it.next() orelse continue;
		if (uid < 1000 or uid >= 65534) continue;
		if (std.mem.find(u8, shell, "nologin") != null or std.mem.endsWith(u8, shell, "false")) continue;
		try users.append(a, .{ .name = name, .home = home });
	}
	return users.toOwnedSlice(a);
}

/// The first `Name=` and `Exec=` of a desktop entry; `%f`-style field codes are dropped later.
fn desktopSession(body: []const u8) ?Session {
	var name: []const u8 = "";
	var command: []const u8 = "";
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \r\t");
		if (name.len == 0 and std.mem.startsWith(u8, line, "Name=")) name = line[5..];
		if (command.len == 0 and std.mem.startsWith(u8, line, "Exec=")) command = line[5..];
	}
	if (command.len == 0) return null;
	return .{ .name = name, .exec = command };
}

fn execArgs(a: Allocator, command: []const u8) ![]const []const u8 {
	var out: std.ArrayListUnmanaged([]const u8) = .empty;
	var parts = std.mem.tokenizeAny(u8, command, " \t");
	while (parts.next()) |part| {
		if (part[0] == '%') continue;
		try out.append(a, part);
	}
	return out.toOwnedSlice(a);
}

fn report(err: anyerror) void {
	std.debug.print("yudaemond: lockscreen profile failed: {s}\n", .{@errorName(err)});
}

/// A read-only repo (a VM's share) sends the profile to `fallback_dir`, which the greeter reads too.
fn writable(io: Io, a: Allocator, dir: []const u8) bool {
	std.Io.Dir.cwd().createDirPath(io, dir) catch return false;
	const probe = std.fmt.allocPrint(a, "{s}/.probe", .{dir}) catch return false;
	proc.writeFile(io, probe, "") catch return false;
	std.Io.Dir.cwd().deleteFile(io, probe) catch {};
	return true;
}

/// The repo is shared with VMs, so each machine keeps its own profile folder.
/// `desktop` and an empty value mean the desktop wallpaper, `lock` the lock's own; `~/` is home.
fn pick(a: Allocator, home: []const u8, choice: []const u8, desktop: []const u8, lock: []const u8) []const u8 {
	if (choice.len == 0 or std.mem.eql(u8, choice, "desktop")) return desktop;
	if (std.mem.eql(u8, choice, "lock")) return lock;
	if (std.mem.startsWith(u8, choice, "~/")) return std.fmt.allocPrint(a, "{s}/{s}", .{ home, choice[2..] }) catch choice;
	return choice;
}

test "a terminal wallpaper gives the lock a live grid and the greeter its snapshot" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var buffer: [std.Io.Dir.max_path_bytes]u8 = undefined;
	const dir = buffer[0..try tmp.dir.realPath(io, &buffer)];

	const engine = try terminal.Terminal.create(allocator, io);
	defer {
		allocator.free(engine.frame);
		engine.plugin_arena.deinit();
		engine.spawn_arena.deinit();
		allocator.destroy(engine);
	}
	engine.frame = try allocator.dupe(u8, "YGRD frame");

	var hub: hubmod.Hub = .{ .allocator = allocator, .io = io };
	var lock: Lockscreen = .{ .allocator = allocator, .io = io, .hub = &hub, .terminal = engine };
	var keep: std.ArrayListUnmanaged([]const u8) = .empty;

	const entry = try lock.describe(a, dir, grid_source, false, true, &keep);
	const file = try std.fmt.allocPrint(a, "{s}/grid.bin", .{dir});
	try std.testing.expectEqualStrings(try std.fmt.allocPrint(a, "{{\"source\":\"\",\"video\":false,\"grid\":\"{s}\",\"live\":true}}", .{file}), try encode(a, entry));
	try std.testing.expectEqualStrings("YGRD frame", try proc.readFile(io, a, file));

	const greeter = try lock.describe(a, dir, grid_source, true, false, &keep);
	try std.testing.expect(std.mem.endsWith(u8, try encode(a, greeter), "\"live\":false}"));
	try std.testing.expectEqualStrings("grid.bin", keep.items[0]);
}

fn minutes(count: f64) u32 {
	if (!(count > 0)) return 0;
	return @trunc(@min(count, 60 * 24 * 7) * std.time.ms_per_min);
}

test "minutes of patience become milliseconds, and nothing turns it off" {
	try std.testing.expectEqual(@as(u32, 600_000), minutes(10));
	try std.testing.expectEqual(@as(u32, 3_000), minutes(0.05));
	try std.testing.expectEqual(@as(u32, 0), minutes(0));
	try std.testing.expectEqual(@as(u32, 0), minutes(-1));
	try std.testing.expectEqual(@as(u32, 604_800_000), minutes(1e9));
}

test "cursorpos gives two coordinates" {
	const pos = Lockscreen.cursorPosition("1536, -20\n").?;
	try std.testing.expectEqualStrings("1536", pos[0]);
	try std.testing.expectEqualStrings("-20", pos[1]);
	try std.testing.expect(Lockscreen.cursorPosition("no comma") == null);
	try std.testing.expect(Lockscreen.cursorPosition("a, b") == null);
}

test "the lock and greeter wallpaper choices resolve to a path" {
	const a = std.testing.allocator;
	try std.testing.expectEqualStrings("/d.png", pick(a, "/h", "desktop", "/d.png", "/l.mp4"));
	try std.testing.expectEqualStrings("/d.png", pick(a, "/h", "", "/d.png", "/l.mp4"));
	try std.testing.expectEqualStrings("/l.mp4", pick(a, "/h", "lock", "/d.png", "/l.mp4"));
	try std.testing.expectEqualStrings("/x.webm", pick(a, "/h", "/x.webm", "/d.png", "/l.mp4"));
	const expanded = pick(a, "/h", "~/v.mp4", "/d.png", "/l.mp4");
	defer a.free(expanded);
	try std.testing.expectEqualStrings("/h/v.mp4", expanded);
}

fn lessText(_: void, a: []const u8, b: []const u8) bool {
	return std.mem.lessThan(u8, a, b);
}

test "the greeter lists regular users with a login shell" {
	const passwd =
		\\root:x:0:0::/root:/bin/bash
		\\nobody:x:65534:65534::/:/usr/bin/nologin
		\\ana:x:1000:1000::/home/ana:/bin/zsh
		\\svc:x:1001:1001::/srv:/usr/bin/nologin
		\\off:x:1002:1002::/home/off:/bin/false
		\\bo:x:1003:1003::/home/bo:/bin/bash
		\\broken:x
	;
	const users = try writeUsers(std.testing.allocator, passwd);
	defer std.testing.allocator.free(users);
	const out = try encode(std.testing.allocator, users);
	defer std.testing.allocator.free(out);
	try std.testing.expectEqualStrings("[{\"name\":\"ana\",\"home\":\"/home/ana\"},{\"name\":\"bo\",\"home\":\"/home/bo\"}]", out);
}

test "a wayland session entry gives its name and argv without field codes" {
	const session = desktopSession("[Desktop Entry]\nName=Sway\nExec=sway --unsupported-gpu %U\nName=Other\n").?;
	try std.testing.expectEqualStrings("Sway", session.name);
	const argv = try execArgs(std.testing.allocator, session.exec);
	defer std.testing.allocator.free(argv);
	var out: Writer.Allocating = .init(std.testing.allocator);
	defer out.deinit();
	try out.writer.print("{f}", .{std.json.fmt(argv, .{})});
	try std.testing.expectEqualStrings("[\"sway\",\"--unsupported-gpu\"]", out.written());
	try std.testing.expect(desktopSession("Name=x\n") == null);
}

test "a refused power action is an error" {
	const a = std.testing.allocator;
	try Lockscreen.order(std.testing.io, a, &.{"true"});
	try std.testing.expectError(error.PowerRefused, Lockscreen.order(std.testing.io, a, &.{"false"}));
}

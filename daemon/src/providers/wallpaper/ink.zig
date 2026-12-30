const std = @import("std");
const sortmod = @import("../../lib/sort.zig");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const sock = @import("../../lib/sys/sock.zig");
const looper = @import("../../services/loop.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const watch = @import("../../lib/sys/watch.zig");
const Settings = @import("../../services/settings.zig").Settings;
const Hook = @import("../../services/settings.zig").Hook;
const colormod = @import("../../lib/text/color.zig");
const imagemod = @import("../../lib/media/image.zig");
const strmod = @import("../../lib/text/str.zig");
const wallmod = @import("../../lib/media/wallpaper.zig");
const termmod = @import("../../engines/terminal/engine.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const guest_state = "/run/yudae-state";
const black_ink = "#000000";
const white_ink = "#ffffff";
const State = struct {
	bare: bool,
	band: i64,
};

pub const Rest = struct {
	still: f64 = 0,
	settle_ms: i64 = 1200,
	curve: f64 = 3,
};

pub const Library = struct {
	ctx: *anyopaque,
	active: *const fn (ctx: *anyopaque, allocator: Allocator) ?[]u8,
	list: *const fn (ctx: *anyopaque, allocator: Allocator) anyerror![][]const u8,
	still_path: *const fn (io: Io, allocator: Allocator, id: []const u8) anyerror![]u8,
};

pub const Rests = struct {
	ctx: *anyopaque,
	get: *const fn (ctx: *anyopaque, path: []const u8) Rest,
	set_active: *const fn (ctx: *anyopaque, path: []const u8) void,
	set_rest: *const fn (ctx: *anyopaque, path: []const u8, seconds: f64) void,
	scan: *const fn (ctx: *anyopaque, paths: []const []const u8) void,
};

const Paper = struct {
	output: []const u8 = "",
	path: []const u8,
	video: bool = false,
	loop: bool = false,
	still: f64 = 0,
	settleMs: i64 = 0,
	curve: f64 = 0,
	volume: f64 = 0,
	fade: bool = false,
	paused: bool = false,
	rev: u64 = 0,
	away: bool = false,
};

pub const Ink = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	bare: bool = false,
	band: i64 = 0,
	inks: std.StringHashMapUnmanaged([]u8) = .empty,
	wallpaper: ?Library = null,
	stills: ?Rests = null,
	changed: ?Hook = null,
	paused: bool = false,
	scene_on: bool = false,
	papers: std.ArrayListUnmanaged(Paper) = .empty,
	measured: std.atomic.Value(u64) = .init(0),
	wanted: u64 = 0,
	measuring: bool = false,
	revision: u64 = 0,
	engine: ?*termmod.Terminal = null,
	guest: bool = false,
	shared: std.atomic.Value(u64) = .init(0),

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Ink {
		const self = try allocator.create(Ink);
		self.* = .{
			.allocator = allocator,
			.io = io,
			.hub = hub,
		};

		return self;
	}

	const specs = struct {
		const filmstrip = catalog.Spec{ .name = "filmstrip", .summary = "Extract filmstrip frames from a video wallpaper", .args = &.{catalog.s("path")}, .safety = .safe };
		const preview = catalog.Spec{ .name = "preview", .summary = "Render a preview frame from a video wallpaper", .args = &.{ catalog.s("path"), catalog.n("t") }, .safety = .safe };
		const frame = catalog.Spec{ .name = "frame", .summary = "Save a still frame from a video wallpaper", .args = &.{ catalog.s("path"), catalog.n("t") }, .safety = .safe };
	};

	pub const commands = [_]catalog.Command(Ink){
		.{ .spec = .{ .name = "band", .summary = "Set the bar ink band height", .args = &.{catalog.i("band")}, .safety = .safe }, .run = cmdBand },
		.{ .spec = .{ .name = "bare", .summary = "Toggle bare bar ink sampling", .args = &.{catalog.b("bare")}, .safety = .safe }, .run = cmdBare },
	};

	pub const calls = [_]catalog.Call(Ink){
		.{ .spec = specs.filmstrip, .run = callFilmstrip },
		.{ .spec = specs.preview, .run = callPreview },
		.{ .spec = specs.frame, .run = callFrame },
	};

	pub fn provider(self: *Ink) hubmod.Provider {
		return hubmod.Provider.of(Ink, "ink", self);
	}

	fn cmdBand(self: *Ink, value: json.Value) void {
		const band = json.integer(json.field(value, "band"));
		const bare = if (json.field(value, "bare") != null) json.flag(value, "bare") else null;
		self.set(band, bare);
	}

	fn cmdBare(self: *Ink, value: json.Value) void {
		const band = json.integer(json.field(value, "band"));
		const bare = if (json.field(value, "bare") != null) json.flag(value, "bare") else null;
		self.set(band, bare);
	}

	fn callFilmstrip(self: *Ink, args: json.Value, alloc: Allocator) ![]u8 {
		return self.verb("filmstrip", args, alloc);
	}

	fn callPreview(self: *Ink, args: json.Value, alloc: Allocator) ![]u8 {
		return self.verb("preview", args, alloc);
	}

	fn callFrame(self: *Ink, args: json.Value, alloc: Allocator) ![]u8 {
		return self.verb("frame", args, alloc);
	}


	pub fn attach(self: *Ink, source: Library) void {
		self.wallpaper = source;
	}

	pub fn start(self: *Ink) !void {
		self.load();

		const watcher = try std.Thread.spawn(.{}, pauseLoop, .{self});
		watcher.detach();

		self.guest = inGuest(self.io, self.allocator);
		if (self.guest) {
			const follower = try std.Thread.spawn(.{}, followLoop, .{self});
			follower.detach();
			return;
		}

		const source = self.wallpaper orelse return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const path = source.active(source.ctx, arena.allocator()) orelse return;
		self.show(arena.allocator(), path, "", false);
	}

	pub fn restill(ctx: *anyopaque) void {
		const self: *Ink = @ptrCast(@alignCast(ctx));
		const store = self.stills orelse return;

		var changed = false;
		self.mutex.lockUncancelable(self.io);
		for (self.papers.items) |*paper| {
			if (paper.video and retime(paper, store.get(store.ctx, paper.path))) changed = true;
		}
		self.mutex.unlock(self.io);
		if (!changed) return;

		self.hub.publish();
		self.measureSoon();
	}

	pub fn set(self: *Ink, band: i64, bare: ?bool) void {
		self.mutex.lockUncancelable(self.io);
		const changed = band > 0 and self.band != band;
		if (band > 0) self.band = band;
		if (bare) |flag| self.bare = flag;
		self.mutex.unlock(self.io);

		self.persist();
		self.hub.publish();

		if (band > 0) if (self.engine) |engine| engine.band_px.store(band, .monotonic);
		if (changed) self.measureSoon();
	}

	pub fn apply(self: *Ink, path: []const u8, band: i64, transition: []const u8, fade: bool, output: []const u8) void {
		if (path.len == 0) return;

		self.mutex.lockUncancelable(self.io);
		if (band > 0) self.band = band;
		self.mutex.unlock(self.io);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const id = if (transition.len > 0) transition else configured(self.io, allocator);
		self.show(allocator, path, output, fade and !std.mem.eql(u8, id, "none"));
	}

	fn show(self: *Ink, allocator: Allocator, path: []const u8, output: []const u8, fade: bool) void {
		if (self.stills) |store| store.set_active(store.ctx, path);
		const video = imagemod.isVideo(path);
		const plan: Video = if (video) videoPlan(self.io, allocator, path, self.stills) else .{};
		const owned = self.allocator.dupe(u8, path) catch return;
		const screen = self.allocator.dupe(u8, output) catch return self.allocator.free(owned);
		const next: Paper = .{ .output = screen, .path = owned, .video = video, .loop = plan.loop, .still = plan.still, .settleMs = plan.settle_ms, .curve = plan.curve, .volume = if (video and plan.audio) plan.volume else 0, .fade = fade };

		self.mutex.lockUncancelable(self.io);
		var index: usize = 0;
		while (index < self.papers.items.len) {
			const old = self.papers.items[index];
			if (output.len == 0 or std.mem.eql(u8, old.output, output)) {
				self.drop(self.papers.orderedRemove(index));
			} else index += 1;
		}
		self.revision += 1;
		var hung = next;
		hung.rev = self.revision;
		self.papers.append(self.allocator, hung) catch self.drop(hung);
		self.mutex.unlock(self.io);

		self.hub.publish();
		self.measureSoon();
		self.share();
		if (self.changed) |hook| hook.run(hook.ctx);
	}

	fn drop(self: *Ink, paper: Paper) void {
		self.allocator.free(paper.output);
		self.allocator.free(paper.path);
	}

	fn takeDown(self: *Ink) void {
		self.mutex.lockUncancelable(self.io);
		for (self.papers.items) |paper| self.drop(paper);
		self.papers.clearRetainingCapacity();
		self.mutex.unlock(self.io);
		self.hub.publish();
	}

	fn measureSoon(self: *Ink) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.wanted = self.measured.fetchAdd(1, .monotonic) + 1;
		if (self.measuring) return;
		const thread = std.Thread.spawn(.{}, measureLoop, .{self}) catch return;
		thread.detach();
		self.measuring = true;
	}

	fn measureLoop(self: *Ink) void {
		var done: u64 = 0;
		while (true) {
			self.mutex.lockUncancelable(self.io);
			const generation = self.wanted;
			if (generation == done) self.measuring = false;
			self.mutex.unlock(self.io);
			if (generation == done) return;
			self.measure(generation);
			done = generation;
		}
	}

	fn measure(self: *Ink, generation: u64) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const raw = hypr.request(self.io, a, "j/monitors") catch return;
		const monitors = json.parse(a, raw) catch return;

		for (json.list(monitors.value)) |monitor| {
			const name = json.textAt(monitor, "name");
			if (name.len == 0) continue;

			self.mutex.lockUncancelable(self.io);
			const found = paperFor(self.papers.items, name);
			const path = if (found) |paper| a.dupeSentinel(u8, paper.path, 0) catch null else null;
			const at = if (found) |paper| paper.still else 0;
			const band = self.band;
			self.mutex.unlock(self.io);

			const turned = @mod(json.integer(json.field(monitor, "transform")), 2) == 1;
			const wide = json.integer(json.field(monitor, "width"));
			const high = json.integer(json.field(monitor, "height"));
			const luma = wallmod.barLuma(self.allocator, path orelse continue, at, @intCast(std.math.clamp(if (turned) high else wide, 0, 16384)), @intCast(std.math.clamp(if (turned) wide else high, 0, 16384)), @intCast(std.math.clamp(band, 0, 4096)), @intFromFloat(std.math.clamp(@round(json.numberAt(monitor, "scale") * 120), 0, 4096))) orelse continue;
			if (self.measured.load(.monotonic) != generation) return;
			self.paint(name, if (wallmod.isBlack(luma)) black_ink else white_ink);
			self.share();
		}
	}

	/// The wallpaper list changed: analyse any video that has no still frame pick yet.
	pub fn rescanned(ctx: *anyopaque) void {
		const self: *Ink = @ptrCast(@alignCast(ctx));
		const source = self.wallpaper orelse return;
		const store = self.stills orelse return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const list = source.list(source.ctx, arena.allocator()) catch return;
		store.scan(store.ctx, list);
	}

	/// `filmstrip {path}` writes keyframe thumbnails once per file version; `preview {path, t}`
	/// writes the exact frame at `t`; `frame {path, t}` saves the still frame.
	pub fn call(self: *Ink, method: []const u8, args: json.Value, alloc: Allocator) ![]u8 {
		return catalog.dispatchCall(Ink, self, Ink.calls, method, args, alloc);
	}

	fn verb(self: *Ink, method: []const u8, args: json.Value, alloc: Allocator) ![]u8 {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		const path = json.textAt(args, "path");
		if (path.len == 0 or !imagemod.isVideo(path)) return error.NotAVideo;
		const stat = std.Io.Dir.cwd().statFile(self.io, path, .{}) catch return error.Missing;
		const key = std.hash.Wyhash.hash(@intCast(stat.mtime.nanoseconds & 0x7fffffffffffffff), path);
		const dir = paths.cacheFile(self.io, a, "wallpaper");
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch {};
		const source = try a.dupeSentinel(u8, path, 0);

		var out: Writer.Allocating = .init(alloc);
		if (std.mem.eql(u8, method, "filmstrip")) {
			const prefix = try std.fmt.allocPrintSentinel(a, "{s}/{x}-k", .{ dir, key }, 0);
			var times: [32]f64 = undefined;
			const strip = wallmod.filmstrip(source, 240, prefix, &times) orelse return error.DecodeFailed;
			const still = if (self.stills) |store| store.get(store.ctx, path).still else 0;
			try out.writer.print("{{\"fps\":{d},\"duration\":{d},\"still\":{d},\"frames\":[", .{ strip.fps, strip.duration, still });
			for (times[0..strip.count], 0..) |t, index| {
				if (index > 0) try out.writer.writeAll(",");
				try out.writer.print("{{\"t\":{d},\"thumb\":", .{t});
				try json.write(&out.writer, try std.fmt.allocPrint(a, "{s}{d:0>2}.jpg", .{ prefix[0..prefix.len], index }));
				try out.writer.writeAll("}");
			}
			try out.writer.writeAll("]}");
			return out.toOwnedSlice();
		}

		if (std.mem.eql(u8, method, "preview")) {
			const t = @max(0, json.numberAt(args, "t"));
			const ms: u64 = @intFromFloat(t * 1000);
			const dest = try std.fmt.allocPrintSentinel(a, "{s}/{x}-p{d}.jpg", .{ dir, key, ms }, 0);
			if (!proc.exists(self.io, dest) and !wallmod.thumb(source, t, 1280, 85, dest)) return error.DecodeFailed;
			try out.writer.writeAll("{\"thumb\":");
			try json.write(&out.writer, dest);
			try out.writer.print(",\"t\":{d}}}", .{t});
			return out.toOwnedSlice();
		}

		if (std.mem.eql(u8, method, "frame")) {
			const t = json.numberAt(args, "t");
			if (t < 0) return error.BadTime;
			self.saveStill(path, t);
			return std.fmt.allocPrint(alloc, "{{\"t\":{d}}}", .{t});
		}

		return error.UnknownMethod;
	}

	/// Saves `t` as the still frame of `path` (the active wallpaper when empty) and shows it.
	pub fn saveStill(self: *Ink, path: []const u8, t: f64) void {
		if (t < 0) return;
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const target = if (path.len > 0) path else if (self.wallpaper) |source| source.active(source.ctx, arena.allocator()) orelse return else return;
		if (self.stills) |store| store.set_rest(store.ctx, target, t);
		if (self.changed) |hook| hook.run(hook.ctx);

		restill(self);
	}

	fn pauseLoop(self: *Ink) void {
		self.checkPause();
		var runner = looper.Loop{ .interval_ms = 2000 };
		runner.run(Ink, self, beat);
	}

	fn beat(self: *Ink) looper.Next {
		self.listenPause();
		return .ok;
	}

	fn listenPause(self: *Ink) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const path = hypr.monitorPath(self.io, arena.allocator()) orelse return;

		var buffer: [8192]u8 = undefined;
		var connection = sock.Connection.connect(path, &buffer) catch return;
		defer connection.close();

		while (connection.readLine() catch return) |line| {
			if (std.mem.startsWith(u8, line, "monitorremoved>>")) self.unplugged(line["monitorremoved>>".len..], true);
			if (std.mem.startsWith(u8, line, "monitoradded>>")) self.unplugged(line["monitoradded>>".len..], false);
			if (!pauseEvent(line)) continue;
			self.checkPause();
		}
	}

	/// Video wallpapers stop drawing, decoding and playing sound while windows cover them.
	fn checkPause(self: *Ink) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const cfg = Settings.load(self.io, allocator) orelse return;
		const mode = std.meta.stringToEnum(PauseMode, cfg.text("wallpaperPause", allocator) orelse "fullscreen") orelse .fullscreen;

		var paused = false;
		if (mode != .never) {
			const monitors = hypr.request(self.io, allocator, "j/monitors") catch return;
			const workspaces = hypr.request(self.io, allocator, "j/workspaces") catch return;
			paused = shouldPause(allocator, mode, monitors, workspaces);
		}

		if (self.engine) |engine| engine.hide(paused);
		if (paused == self.paused) return;
		self.paused = paused;
		self.hub.publish();
	}

	/// A terminal wallpaper is active: videos stop under it, and its saved still is drawn there.
	pub fn scene(self: *Ink, on: bool) void {
		self.scene_on = on;
		if (on) self.takeDown();
		if (!on) return;
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const lib = self.wallpaper orelse return;
		const path = lib.still_path(self.io, arena.allocator(), "x") catch return;
		std.Io.Dir.cwd().createDirPath(self.io, std.fs.path.dirname(path) orelse return) catch {};
	}

	/// Draws plugin `id`'s saved still under the live grid; nothing when there is none yet.
	pub fn sceneStill(self: *Ink, id: []const u8) void {
		if (!self.scene_on) return;
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		const lib = self.wallpaper orelse return;
		const path = lib.still_path(self.io, a, id) catch return;
		if (!proc.exists(self.io, path)) return;
		self.show(a, path, "", false);
	}

	/// A terminal wallpaper's rows under the bar crossed the ink line.
	pub fn sceneInk(ctx: *anyopaque, luma: f64) void {
		const self: *Ink = @ptrCast(@alignCast(ctx));
		if (!self.scene_on) return;
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const names = outputs(self.io, arena.allocator()) orelse return;
		const pick = if (wallmod.isBlack(luma)) black_ink else white_ink;
		for (names) |name| self.paint(name, pick);
	}

	/// A wallpaper plugin's fixed ink, as the nearest bar ink on every known output.
	pub fn paintAll(self: *Ink, colour: []const u8) void {
		const rgb = colormod.parse(colour) orelse return;
		const luma = (0.2126 * @as(f64, @floatFromInt(rgb[0])) + 0.7152 * @as(f64, @floatFromInt(rgb[1])) + 0.0722 * @as(f64, @floatFromInt(rgb[2]))) / 255.0;
		const pick = if (luma < 0.5) black_ink else white_ink;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const names = outputs(self.io, arena.allocator()) orelse return;
		for (names) |name| self.paint(name, pick);
	}

	/// Host only: writes the shown wallpaper, its still image and the per-output ink for VMs to
	/// follow. Runs off the render thread; a newer change supersedes an older write.
	fn share(self: *Ink) void {
		if (self.guest) return;
		const generation = self.shared.fetchAdd(1, .monotonic) + 1;
		const thread = std.Thread.spawn(.{}, writeShare, .{ self, generation }) catch return;
		thread.detach();
	}

	fn writeShare(self: *Ink, generation: u64) void {
		sleep.ms(100);
		if (self.shared.load(.monotonic) != generation) return;

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		const source = self.wallpaper orelse return;
		const path = source.active(source.ctx, a) orelse return;
		const dir = std.fmt.allocPrint(a, "{s}/yudae-state", .{proc.runtimeDir(self.io, a)}) catch return;
		std.Io.Dir.cwd().createDirPath(self.io, dir) catch return;

		var image: []const u8 = path;
		if (imagemod.isVideo(path)) {
			const still = if (self.stills) |store| store.get(store.ctx, path).still else 0;
			const src = a.dupeSentinel(u8, path, 0) catch return;
			const dest = std.fmt.allocPrintSentinel(a, "{s}/still.jpg", .{dir}, 0) catch return;
			if (!wallmod.thumb(src, still, 3840, 92, dest)) return;
			image = "still.jpg";
		}

		var buffer: Writer.Allocating = .init(a);
		buffer.writer.writeAll("{\"image\":") catch return;
		json.write(&buffer.writer, image) catch return;
		buffer.writer.writeAll(",\"path\":") catch return;
		json.write(&buffer.writer, path) catch return;
		buffer.writer.print(",\"serial\":{d},", .{generation}) catch return;
		self.mutex.lockUncancelable(self.io);
		writeInks(&buffer.writer, a, &self.inks) catch {
			self.mutex.unlock(self.io);
			return;
		};
		self.mutex.unlock(self.io);
		buffer.writer.writeAll("}") catch return;

		const file = std.fmt.allocPrint(a, "{s}/state.json", .{dir}) catch return;
		proc.writeFileAtomic(self.io, self.allocator, file, buffer.written()) catch return;
	}

	const Follower = struct {
		ink: *Ink,
		last: i128 = -1,
		watcher: ?watch.Watcher = null,
		fallback: bool = true,

		fn wait(ctx: *anyopaque, ms: u64) void {
			const self: *Follower = @ptrCast(@alignCast(ctx));
			if (self.watcher) |*w| {
				if (w.wait(@intCast(ms))) w.drain();
			} else sleep.ms(ms);
		}
	};

	/// Guest only: shows what the host shares, with no transition, no video and no measuring. An
	/// explicit `wallpaper.apply` in the guest still draws, so agents can test the renderer there.
	fn followLoop(self: *Ink) void {
		var follower = Follower{ .ink = self };
		defer if (follower.watcher) |*w| w.close();
		var runner = looper.Loop{ .interval_ms = 2000, .waiter = .{ .ctx = &follower, .wait = Follower.wait } };
		runner.run(Follower, &follower, followStep);
	}

	fn followStep(state: *Follower) looper.Next {
		const self = state.ink;
		const file = guest_state ++ "/state.json";

		if (state.fallback and !proc.exists(self.io, file)) {
			state.fallback = false;
			var arena = std.heap.ArenaAllocator.init(self.allocator);
			defer arena.deinit();
			if (self.wallpaper) |source| {
				if (source.active(source.ctx, arena.allocator())) |path| self.show(arena.allocator(), path, "", false);
			}
		}

		if (state.watcher == null and proc.exists(self.io, guest_state)) {
			var w = watch.Watcher.init() catch null;
			if (w) |*value| {
				if (value.add(guest_state)) |_| state.watcher = value.* else |_| value.close();
			}
		}

		if (std.Io.Dir.cwd().statFile(self.io, file, .{})) |stat| {
			if (stat.mtime.nanoseconds != state.last) {
				state.last = stat.mtime.nanoseconds;
				self.follow(file);
			}
		} else |_| {}

		return .ok;
	}

	fn follow(self: *Ink, file: []const u8) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();

		const raw = proc.readFile(self.io, a, file) catch return;
		const parsed = json.parse(a, raw) catch return;
		const image = json.textAt(parsed.value, "image");
		if (image.len == 0) return;
		const shown = if (std.fs.path.isAbsolute(image)) image else std.fmt.allocPrint(a, "{s}/{s}", .{ guest_state, image }) catch return;

		self.show(a, shown, "", false);
		_ = self.measured.fetchAdd(1, .monotonic);

		const host = hostInk(parsed.value) orelse return;
		const live = outputs(self.io, a) orelse return;
		for (live) |name| self.paint(name, host);
	}

	fn paint(self: *Ink, output: []const u8, colour: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const changed = put(self.allocator, &self.inks, output, colour);
		self.mutex.unlock(self.io);

		if (!changed) return;

		std.debug.print("yudaemond: ink {s} {s}\n", .{ output, colour });
		self.persist();
		self.hub.publish();
	}

	fn unplugged(self: *Ink, output: []const u8, gone: bool) void {
		self.mutex.lockUncancelable(self.io);
		for (self.papers.items) |*paper| {
			if (std.mem.eql(u8, paper.output, output)) paper.away = gone;
		}
		self.mutex.unlock(self.io);

		if (gone) self.forget(output) else self.measureSoon();
		self.hub.publish();
	}

	fn forget(self: *Ink, output: []const u8) void {
		self.mutex.lockUncancelable(self.io);
		const removed = self.inks.fetchRemove(output);
		self.mutex.unlock(self.io);

		const entry = removed orelse return;
		self.allocator.free(entry.key);
		self.allocator.free(entry.value);

		self.persist();
		self.hub.publish();
	}

	fn persist(self: *Ink) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const path = paths.cacheFile(self.io, self.allocator, "bar-ink.json");

		var buffer: Writer.Allocating = .init(allocator);
		self.render(&buffer.writer) catch return;
		proc.writeFileAtomic(self.io, self.allocator, path, buffer.written()) catch return;
	}

	fn load(self: *Ink) void {
		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();

		const allocator = arena.allocator();
		const path = paths.cacheFile(self.io, self.allocator, "bar-ink.json");

		const raw = proc.readFile(self.io, allocator, path) catch return;
		const parsed = json.parse(allocator, raw) catch return;
		const state = stateOf(parsed.value);
		const live = outputs(self.io, allocator);

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		self.bare = state.bare;
		self.band = state.band;

		const inks = json.field(parsed.value, "inks") orelse return;
		if (inks != .object) return;

		var it = inks.object.iterator();
		while (it.next()) |entry| {
			const colour = json.text(entry.value_ptr.*);
			if (!std.mem.eql(u8, colour, black_ink) and !std.mem.eql(u8, colour, white_ink)) continue;
			_ = put(self.allocator, &self.inks, entry.key_ptr.*, colour);
		}

		if (live) |names| _ = prune(self.allocator, &self.inks, names);
	}

	pub fn render(self: *Ink, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		try writer.print("{{\"bare\":{s},\"band\":{d},", .{
			if (self.bare) "true" else "false",
			self.band,
		});

		try writeInks(writer, self.allocator, &self.inks);
		try writePapers(writer, self.papers.items, self.paused);
		try writer.writeAll("}");
	}
};

fn paperFor(papers: []const Paper, output: []const u8) ?Paper {
	var fallback: ?Paper = null;
	for (papers) |paper| {
		if (std.mem.eql(u8, paper.output, output)) return paper;
		if (paper.output.len == 0) fallback = paper;
	}
	return fallback;
}

fn writePapers(writer: *Writer, papers: []const Paper, paused: bool) !void {
	try writer.writeAll(",\"papers\":[");
	var first = true;
	for (papers) |paper| {
		if (paper.away) continue;
		var shown = paper;
		shown.paused = paused;
		if (!first) try writer.writeAll(",");
		first = false;
		try writer.print("{f}", .{std.json.fmt(shown, .{})});
	}
	try writer.writeAll("]");
}

fn inGuest(io: Io, allocator: Allocator) bool {
	const vendor = proc.readFile(io, allocator, "/sys/class/dmi/id/sys_vendor") catch return false;
	defer allocator.free(vendor);
	return std.mem.indexOf(u8, vendor, "QEMU") != null;
}

/// The host's ink for the guest: every guest output takes the verdict of the host's first output.
fn hostInk(root: json.Value) ?[]const u8 {
	const inks = json.field(root, "inks") orelse return null;
	if (inks != .object) return null;
	var names: std.ArrayListUnmanaged([]const u8) = .empty;
	var buffer: [16][]const u8 = undefined;
	names = .initBuffer(&buffer);
	var it = inks.object.iterator();
	while (it.next()) |entry| names.appendBounded(entry.key_ptr.*) catch break;
	if (names.items.len == 0) return null;
	sortmod.stable([]const u8, names.items, {}, lessThan);
	const colour = json.text(inks.object.get(names.items[0]).?);
	if (std.mem.eql(u8, colour, black_ink)) return black_ink;
	if (std.mem.eql(u8, colour, white_ink)) return white_ink;
	return null;
}

pub const PauseMode = enum { fullscreen, @"any-window", never };

fn pauseEvent(line: []const u8) bool {
	const events = [_][]const u8{ "fullscreen>>", "openwindow>>", "closewindow>>", "movewindow", "workspace", "focusedmon", "activespecial", "changefloatingmode>>", "minimized>>" };
	for (events) |event| {
		if (std.mem.startsWith(u8, line, event)) return true;
	}
	return false;
}

/// True when a workspace on screen covers the wallpaper: one with a fullscreen window, or in
/// `any-window` mode one with any window at all.
fn shouldPause(allocator: Allocator, mode: PauseMode, monitors_raw: []const u8, workspaces_raw: []const u8) bool {
	if (mode == .never) return false;

	const monitors = json.parse(allocator, monitors_raw) catch return false;
	const workspaces = json.parse(allocator, workspaces_raw) catch return false;

	for (json.list(monitors.value)) |monitor| {
		if (json.flag(monitor, "disabled")) continue;

		const shown = [_]i64{
			json.integer(json.field(json.field(monitor, "activeWorkspace") orelse continue, "id")),
			if (json.field(monitor, "specialWorkspace")) |special| json.integer(json.field(special, "id")) else 0,
		};

		for (json.list(workspaces.value)) |workspace| {
			const id = json.integer(json.field(workspace, "id"));
			if (id == 0 or (id != shown[0] and id != shown[1])) continue;

			if (json.flag(workspace, "hasfullscreen")) return true;
			if (mode == .@"any-window" and json.integer(json.field(workspace, "windows")) > 0) return true;
		}
	}

	return false;
}

fn configured(io: Io, allocator: Allocator) []const u8 {
	const cfg = Settings.load(io, allocator) orelse return "fade";
	const settings = paths.stateFile(io, allocator, "settings.lua");
	const body = proc.readFile(io, allocator, settings) catch "";

	if (strmod.luaString(body, "wallpaperTransition")) |id| return id;

	return cfg.text("wallpaperTransition", allocator) orelse "fade";
}

pub const Video = struct {
	loop: bool = false,
	audio: bool = false,
	volume: f32 = 0,
	still: f64 = 0,
	settle_ms: c_int = 1200,
	curve: f32 = 3,
};

fn videoPlan(io: Io, allocator: Allocator, path: []const u8, store: ?Rests) Video {
	const cfg = Settings.load(io, allocator) orelse return .{};
	const entry: Rest = if (store) |found| found.get(found.ctx, path) else .{};
	return .{
		.loop = cfg.flag("wallpaperVideoLoop", false),
		.audio = cfg.flag("wallpaperAudio", false),
		.volume = @floatCast(std.math.clamp(cfg.num("wallpaperVolume", 0.6), 0, 1)),
		.still = entry.still,
		.settle_ms = @intCast(entry.settle_ms),
		.curve = @floatCast(entry.curve),
	};
}

fn retime(paper: *Paper, rest: Rest) bool {
	const curve: f64 = rest.curve;
	if (paper.loop or (paper.still == rest.still and paper.settleMs == rest.settle_ms and paper.curve == curve)) return false;
	paper.still = rest.still;
	paper.settleMs = rest.settle_ms;
	paper.curve = curve;
	return true;
}

fn put(allocator: Allocator, inks: *std.StringHashMapUnmanaged([]u8), output: []const u8, colour: []const u8) bool {
	if (inks.getPtr(output)) |slot| {
		if (std.mem.eql(u8, slot.*, colour)) return false;
		const copy = allocator.dupe(u8, colour) catch return false;
		allocator.free(slot.*);
		slot.* = copy;
		return true;
	}

	const key = allocator.dupe(u8, output) catch return false;
	const value = allocator.dupe(u8, colour) catch {
		allocator.free(key);
		return false;
	};
	inks.put(allocator, key, value) catch {
		allocator.free(key);
		allocator.free(value);
		return false;
	};
	return true;
}

fn writeInks(writer: *Writer, allocator: Allocator, inks: *const std.StringHashMapUnmanaged([]u8)) !void {
	var keys: std.ArrayListUnmanaged([]const u8) = .empty;
	defer keys.deinit(allocator);

	var it = inks.iterator();
	while (it.next()) |entry| try keys.append(allocator, entry.key_ptr.*);

	sortmod.stable([]const u8, keys.items, {}, lessThan);

	try writer.writeAll("\"inks\":{");
	for (keys.items, 0..) |key, index| {
		if (index > 0) try writer.writeAll(",");
		try json.write(writer, key);
		try writer.writeAll(":");
		try json.write(writer, inks.get(key).?);
	}

	try writer.writeAll("},\"verdicts\":{");
	for (keys.items, 0..) |key, index| {
		if (index > 0) try writer.writeAll(",");
		try json.write(writer, key);
		try writer.writeAll(":");
		try json.write(writer, if (std.mem.eql(u8, inks.get(key).?, black_ink)) "black" else "white");
	}
	try writer.writeAll("}");
}

fn stateOf(root: json.Value) State {
	return .{
		.bare = json.flag(root, "bare"),
		.band = json.integer(json.field(root, "band")),
	};
}

/// The outputs Hyprland is driving now. Null when the answer is unknown, because a failed query
/// must not be read as "every output is gone" and wipe the cache.
fn outputs(io: Io, allocator: Allocator) ?[][]const u8 {
	const raw = hypr.request(io, allocator, "j/monitors") catch return null;

	return monitorNames(allocator, raw);
}

fn monitorNames(allocator: Allocator, raw: []const u8) ?[][]const u8 {
	const parsed = json.parse(allocator, raw) catch return null;

	var names: std.ArrayListUnmanaged([]const u8) = .empty;

	for (json.list(parsed.value)) |monitor| {
		const name = json.textAt(monitor, "name");
		if (name.len == 0) continue;

		names.append(allocator, name) catch return null;
	}

	if (names.items.len == 0) return null;

	return names.items;
}

fn prune(allocator: Allocator, inks: *std.StringHashMapUnmanaged([]u8), live: []const []const u8) usize {
	var gone: std.ArrayListUnmanaged([]const u8) = .empty;
	defer gone.deinit(allocator);

	var it = inks.keyIterator();
	while (it.next()) |key| {
		for (live) |name| {
			if (std.mem.eql(u8, name, key.*)) break;
		} else gone.append(allocator, key.*) catch return 0;
	}

	for (gone.items) |key| {
		if (inks.fetchRemove(key)) |entry| {
			allocator.free(entry.key);
			allocator.free(entry.value);
		}
	}

	return gone.items.len;
}

fn lessThan(_: void, a: []const u8, b: []const u8) bool {
	return std.mem.lessThan(u8, a, b);
}

test "the stored state keeps the band and the bare flag" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const parsed = try json.parse(arena.allocator(), "{\"bare\":true,\"band\":33}");
	const state = stateOf(parsed.value);

	try std.testing.expect(state.bare);
	try std.testing.expectEqual(@as(i64, 33), state.band);

	const empty = try json.parse(arena.allocator(), "{}");
	try std.testing.expect(!stateOf(empty.value).bare);
}

test "each output keeps its own ink and the snapshot keeps the shell contract" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const allocator = arena.allocator();

	var inks: std.StringHashMapUnmanaged([]u8) = .empty;
	try std.testing.expect(put(allocator, &inks, "DP-2", white_ink));
	try std.testing.expect(put(allocator, &inks, "DP-1", black_ink));
	try std.testing.expect(!put(allocator, &inks, "DP-1", black_ink));
	try std.testing.expect(put(allocator, &inks, "DP-1", white_ink));

	var buffer: Writer.Allocating = .init(allocator);
	try writeInks(&buffer.writer, allocator, &inks);
	try std.testing.expectEqualStrings("\"inks\":{\"DP-1\":\"#ffffff\",\"DP-2\":\"#ffffff\"},\"verdicts\":{\"DP-1\":\"white\",\"DP-2\":\"white\"}", buffer.written());
}

test "the live outputs come from the hypr monitor list" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const raw = "[{\"name\":\"DP-2\",\"focused\":true},{\"name\":\"eDP-1\",\"focused\":false}]";
	const names = monitorNames(arena.allocator(), raw).?;

	try std.testing.expectEqual(@as(usize, 2), names.len);
	try std.testing.expectEqualStrings("DP-2", names[0]);

	try std.testing.expect(monitorNames(arena.allocator(), "[]") == null);
	try std.testing.expect(monitorNames(arena.allocator(), "not json") == null);
}

test "a stale output is pruned and a live one kept" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();

	const allocator = arena.allocator();

	var inks: std.StringHashMapUnmanaged([]u8) = .empty;
	defer inks.deinit(allocator);

	try inks.put(allocator, try allocator.dupe(u8, "WAYLAND-9"), try allocator.dupe(u8, black_ink));
	try inks.put(allocator, try allocator.dupe(u8, "DP-2"), try allocator.dupe(u8, white_ink));

	const live = [_][]const u8{ "DP-2", "eDP-1" };

	try std.testing.expectEqual(@as(usize, 1), prune(allocator, &inks, &live));
	try std.testing.expect(inks.get("WAYLAND-9") == null);
	try std.testing.expectEqualStrings(white_ink, inks.get("DP-2").?);
}

test "the transition is read from the settings state" {
	try std.testing.expectEqualStrings("wipe", strmod.luaString("wallpaperTransition = \"wipe\",", "wallpaperTransition").?);
	try std.testing.expect(strmod.luaString("other = 1", "wallpaperTransition") == null);
}

test "a fullscreen window on a shown workspace pauses the video, a hidden one does not" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();

	const monitors = "[{\"name\":\"DP-1\",\"activeWorkspace\":{\"id\":1},\"specialWorkspace\":{\"id\":0}}]";
	const tiled = "[{\"id\":1,\"windows\":2,\"hasfullscreen\":false},{\"id\":2,\"windows\":1,\"hasfullscreen\":true}]";
	const full = "[{\"id\":1,\"windows\":1,\"hasfullscreen\":true}]";
	const empty = "[{\"id\":1,\"windows\":0,\"hasfullscreen\":false}]";

	try std.testing.expect(!shouldPause(a, .fullscreen, monitors, tiled));
	try std.testing.expect(shouldPause(a, .fullscreen, monitors, full));
	try std.testing.expect(shouldPause(a, .@"any-window", monitors, tiled));
	try std.testing.expect(!shouldPause(a, .@"any-window", monitors, empty));
	try std.testing.expect(!shouldPause(a, .never, monitors, full));

	const special = "[{\"name\":\"DP-1\",\"activeWorkspace\":{\"id\":1},\"specialWorkspace\":{\"id\":-98}}]";
	const scratch = "[{\"id\":1,\"windows\":0,\"hasfullscreen\":false},{\"id\":-98,\"windows\":1,\"hasfullscreen\":false}]";
	try std.testing.expect(shouldPause(a, .@"any-window", special, scratch));
	try std.testing.expect(pauseEvent("fullscreen>>1"));
	try std.testing.expect(!pauseEvent("activelayout>>kb,us"));
}

test "the guest takes the host's first output ink" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const parsed = try json.parse(arena.allocator(), "{\"image\":\"still.jpg\",\"inks\":{\"HDMI-A-1\":\"#ffffff\",\"DP-1\":\"#000000\"}}");
	try std.testing.expectEqualStrings(black_ink, hostInk(parsed.value).?);
	const none = try json.parse(arena.allocator(), "{\"image\":\"a.png\"}");
	try std.testing.expect(hostInk(none.value) == null);
}

test "the shell is told what to draw on each output" {
	var buffer: Writer.Allocating = .init(std.testing.allocator);
	defer buffer.deinit();

	try writePapers(&buffer.writer, &.{}, false);
	try writePapers(&buffer.writer, &.{.{ .path = "/a.png" }}, true);
	try std.testing.expectEqualStrings(",\"papers\":[],\"papers\":[{\"output\":\"\",\"path\":\"/a.png\",\"video\":false,\"loop\":false,\"still\":0,\"settleMs\":0,\"curve\":0,\"volume\":0,\"fade\":false,\"paused\":true,\"rev\":0,\"away\":false}]", buffer.written());

	const two = [_]Paper{ .{ .path = "/all" }, .{ .output = "DP-1", .path = "/one" } };
	try std.testing.expectEqualStrings("/one", paperFor(&two, "DP-1").?.path);
	try std.testing.expectEqualStrings("/all", paperFor(&two, "DP-2").?.path);
	try std.testing.expect(paperFor(two[1..], "DP-2") == null);
}

test "a new still pick moves only a video that settles" {
	var paper: Paper = .{ .output = "", .path = "a.mp4", .video = true };
	try std.testing.expect(retime(&paper, .{ .still = 2, .settle_ms = 900, .curve = 3 }));
	try std.testing.expect(!retime(&paper, .{ .still = 2, .settle_ms = 900, .curve = 3 }));
	paper.loop = true;
	try std.testing.expect(!retime(&paper, .{ .still = 4, .settle_ms = 900, .curve = 3 }));
}

test "an unplugged output's wallpaper is kept but not published" {
	var buffer: Writer.Allocating = .init(std.testing.allocator);
	defer buffer.deinit();
	try writePapers(&buffer.writer, &.{ .{ .output = "DP-1", .path = "/gone.mp4", .away = true }, .{ .path = "/a.png" } }, false);
	try std.testing.expect(std.mem.indexOf(u8, buffer.written(), "gone") == null);
	try std.testing.expect(std.mem.indexOf(u8, buffer.written(), "[{") != null);
}

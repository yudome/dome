const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const capture = @import("../../lib/desktop/capture.zig");
const glyphs = @import("../../lib/desktop/glyphs.zig");
const hypr = @import("../../lib/desktop/hypr.zig");
const windowname = @import("../../lib/desktop/windowname.zig");
const shotlayer = @import("../../lib/desktop/shotlayer.zig");
const png = @import("../../lib/media/png.zig");
const clipboard = @import("../../lib/sys/clipboard.zig");
const exec = @import("../../lib/sys/exec.zig");
const hook = @import("../../lib/sys/hook.zig");
const proc = @import("../../lib/sys/proc.zig");
const sound = @import("../../lib/sys/sound.zig");
const color = @import("../../lib/text/color.zig");
const json = @import("../../lib/text/json.zig");
const str = @import("../../lib/text/str.zig");
const localtime = @import("../../lib/text/localtime.zig");
const looper = @import("../../services/loop.zig");
const Settings = @import("../../services/settings.zig").Settings;

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

const capture_timeout_ms: u32 = 5000;
const max_wait_ms = 2000;
const kept_frames = 8;
const select_timeout_ms: c_int = 120_000;

const fallback_ink_dim: color.Rgb = .{ 0x10, 0x10, 0x10 };
const fallback_ink_edge: color.Rgb = .{ 0xff, 0xff, 0xff };
const fallback_ink_label: color.Rgb = .{ 0x1f, 0x1f, 0x1f };
const fallback_ink_text: color.Rgb = .{ 0xff, 0xff, 0xff };
const fallback_dim_alpha: i64 = 153;
const overlay_font_px: i64 = 20;

const Shot = enum(u8) { none = 0, full = 1, region = 2, ocr = 3 };

const OcrText = struct {
	text: []u8,
	failed: bool,
};

fn ocrText(allocator: Allocator, code: u8, raw: []const u8) !OcrText {
	if (code != 0) return .{ .text = try allocator.alloc(u8, 0), .failed = true };
	const trimmed = std.mem.trim(u8, raw, " \t\r\n");
	return .{ .text = try allocator.dupe(u8, trimmed), .failed = false };
}

fn ocrSound(content: []const u8, ok: []const u8, fail: []const u8) []const u8 {
	return if (content.len > 0) ok else fail;
}

const Command = struct {
	dismiss: bool = false,
	open: bool = false,
	shot: Shot = .none,
};

fn parseCommand(value: json.Value) Command {
	const shot_text = json.textAt(value, "shot");
	return .{
		.dismiss = json.flag(value, "dismiss"),
		.open = json.flag(value, "open"),
		.shot = if (std.mem.eql(u8, shot_text, "full")) .full else if (std.mem.eql(u8, shot_text, "region")) .region else if (std.mem.eql(u8, shot_text, "ocr")) .ocr else .none,
	};
}

const Latest = struct {
	path: []u8,
	width: usize,
	height: usize,
	saved: bool,
	monitor: []u8,
};

const Config = struct {
	after: []u8,
	thumb_ms: i64,
	thumb_corner: []u8,
	thumb_size: i64,
	save: bool,
	copy: bool,
	cursor: bool,
	delay_ms: i64,
	dir: []u8,
	pattern: []u8,
	window_mode: bool,
	ink_dim: color.Rgb,
	ink_edge: color.Rgb,
	ink_label: color.Rgb,
	ink_text: color.Rgb,
	dim_alpha: i64,
	ocr_lang: []u8,
	ocr_sound: []u8,
	ocr_fail_sound: []u8,

	fn deinit(self: Config, allocator: Allocator) void {
		allocator.free(self.after);
		allocator.free(self.thumb_corner);
		allocator.free(self.dir);
		allocator.free(self.pattern);
		allocator.free(self.ocr_lang);
		allocator.free(self.ocr_sound);
		allocator.free(self.ocr_fail_sound);
	}
};

const LatestOut = struct {
	path: []const u8,
	width: usize,
	height: usize,
	saved: bool,
	monitor: []const u8,
};

const ThumbOut = struct {
	ms: i64,
	corner: []const u8,
	size: i64,
};

const OcrOut = struct {
	busy: bool,
	text: []const u8,
};

const Out = struct {
	latest: ?LatestOut,
	after: []const u8,
	thumb: ThumbOut,
	ocr: OcrOut,
};

const Monitor = struct {
	name: []const u8,
	x: i32,
	y: i32,
	width: i32,
	height: i32,
	scale120: i32,
	focused: bool,
};

pub const Notes = struct {
	ctx: *anyopaque,
	show: *const fn (ctx: *anyopaque, image: []const u8, body: []const u8, ms: i32, click: hook.Hook) void,
};

pub const Screenshot = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	notes: ?Notes = null,
	mutex: Io.Mutex = .init,
	frames: std.atomic.Value(u32) = .init(0),
	runner: looper.Loop = .{ .interval_ms = 0 },
	pending: std.atomic.Value(u8) = .init(0),
	latest: ?Latest = null,
	after: []u8 = &.{},
	thumb_ms: i64 = 6000,
	thumb_corner: []u8 = &.{},
	thumb_size: i64 = 220,
	ocr_busy: bool = false,
	ocr_text: []u8 = &.{},
	ocr_lang: []u8 = &.{},
	ocr_sound: []u8 = &.{},
	ocr_fail_sound: []u8 = &.{},
	font_path: []u8 = &.{},
	window_mode: bool = true,
	ink_dim: color.Rgb = fallback_ink_dim,
	ink_edge: color.Rgb = fallback_ink_edge,
	ink_label: color.Rgb = fallback_ink_label,
	ink_text: color.Rgb = fallback_ink_text,
	dim_alpha: i64 = fallback_dim_alpha,

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*Screenshot {
		const self = try allocator.create(Screenshot);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub };
		return self;
	}

	pub const calls = [_]catalog.Call(Screenshot){
		.{ .spec = .{ .name = "frame", .summary = "Capture one window for local perception", .args = &.{ catalog.opt(catalog.s("window")), catalog.opt(catalog.s("since")), catalog.opt(catalog.n("wait")) }, .safety = .safe, .reads = true }, .run = callFrame },
	};

	pub const commands = [_]catalog.Command(Screenshot){
		.{ .spec = .{ .name = "open", .summary = "Open the latest screenshot", .args = &.{catalog.b("open")}, .safety = .safe }, .run = cmdOpen },
		.{ .spec = .{ .name = "dismiss", .summary = "Dismiss the screenshot preview", .args = &.{catalog.b("dismiss")}, .safety = .safe }, .run = cmdDismiss },
		.{ .spec = .{ .name = "shot", .summary = "Take a full, region or OCR screenshot", .args = &.{catalog.e("shot", &.{ "full", "region", "ocr" })}, .safety = .confirm }, .run = cmdShot },
	};

	pub fn provider(self: *Screenshot) hubmod.Provider {
		return hubmod.Provider.of(Screenshot, "screenshot", self);
	}

	pub fn start(self: *Screenshot) !void {
		const thread = try std.Thread.spawn(.{}, loop, .{self});
		thread.detach();
	}

	pub fn attachNotes(self: *Screenshot, notes: Notes) void {
		self.notes = notes;
	}

	fn cmdOpen(self: *Screenshot, value: json.Value) void {
		if (json.flag(value, "open")) self.openLatest();
	}

	fn cmdDismiss(self: *Screenshot, value: json.Value) void {
		if (json.flag(value, "dismiss")) self.clear();
	}

	fn cmdShot(self: *Screenshot, value: json.Value) void {
		const shot_text = json.textAt(value, "shot");
		if (std.mem.eql(u8, shot_text, "full")) self.enqueue(.full) else if (std.mem.eql(u8, shot_text, "region")) self.enqueue(.region) else if (std.mem.eql(u8, shot_text, "ocr")) self.enqueue(.ocr);
	}

	fn enqueue(self: *Screenshot, shot: Shot) void {
		self.pending.store(@backingInt(shot), .release);
		self.runner.wake();
	}

	fn loop(self: *Screenshot) void {
		self.reload();
		self.runner.runQueue(Screenshot, self, work);
	}

	fn work(self: *Screenshot) void {
		switch (@as(Shot, @fromBackingInt(@intCast(self.pending.swap(0, .acq_rel))))) {
			.none => {},
			.full => self.shoot(),
			.region => self.region(false),
			.ocr => self.region(true),
		}
	}

	pub fn reloadThunk(ctx: *anyopaque) void {
		const self: *Screenshot = @ptrCast(@alignCast(ctx));
		self.reload();
	}

	fn reload(self: *Screenshot) void {
		const config = loadConfig(self.io, self.allocator);
		defer config.deinit(self.allocator);

		self.applyConfig(config);
		self.hub.publish();
	}

	fn applyConfig(self: *Screenshot, config: Config) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		str.setStr(self.allocator, &self.after, config.after) catch {};
		self.thumb_ms = config.thumb_ms;
		str.setStr(self.allocator, &self.thumb_corner, config.thumb_corner) catch {};
		self.thumb_size = config.thumb_size;
		self.window_mode = config.window_mode;
		self.ink_dim = config.ink_dim;
		self.ink_edge = config.ink_edge;
		self.ink_label = config.ink_label;
		self.ink_text = config.ink_text;
		self.dim_alpha = config.dim_alpha;
		str.setStr(self.allocator, &self.ocr_lang, config.ocr_lang) catch {};
		str.setStr(self.allocator, &self.ocr_sound, config.ocr_sound) catch {};
		str.setStr(self.allocator, &self.ocr_fail_sound, config.ocr_fail_sound) catch {};

		if (self.font_path.len == 0) {
			const resolved = glyphs.resolve(self.io, self.allocator, "") catch null;
			if (resolved) |path| self.font_path = path;
		}
	}

	fn shoot(self: *Screenshot) void {
		const config = loadConfig(self.io, self.allocator);
		defer config.deinit(self.allocator);

		self.applyConfig(config);

		if (config.delay_ms > 0) self.io.sleep(.fromMilliseconds(@intCast(@min(config.delay_ms, 60_000))), .awake) catch {};

		const name = focusedOutput(self.io, self.allocator) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return;
		};
		defer self.allocator.free(name);

		const image = capture.output(self.allocator, name, config.cursor, capture_timeout_ms) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return;
		};
		defer image.deinit(self.allocator);

		self.finish(config, image.pixels, image.width, image.height, name);
	}

	fn callFrame(self: *Screenshot, args: json.Value, allocator: Allocator) anyerror![]u8 {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const a = arena.allocator();
		if (hypr.locked(self.io, a)) return error.Locked;
		const client = try pickWindow(try hypr.clients(self.io, a), json.textAt(args, "window"));
		const id = json.textAt(client, "stableId");
		const image = try capture.toplevel(a, id, json.textAt(client, "title"), json.textAt(client, "class"), .{
			.since = std.fmt.parseInt(u64, json.textAt(args, "since"), 16) catch 0,
			.wait_ms = @intFromFloat(std.math.clamp(json.numberAt(args, "wait"), 0, max_wait_ms)),
		}, capture_timeout_ms);
		if (hypr.locked(self.io, a)) return error.Locked;
		const folder = try std.fmt.allocPrint(a, "{s}/yudae-frames", .{proc.runtimeDir(self.io, a)});
		const cwd = std.Io.Dir.cwd();
		cwd.createDir(self.io, folder, @enumFromInt(0o700)) catch |err| if (err != error.PathAlreadyExists) return err;
		const frame = self.frames.fetchAdd(1, .monotonic) + 1;
		const path = try std.fmt.allocPrint(a, "{s}/{d}.rgba", .{ folder, frame % kept_frames });
		cwd.deleteFile(self.io, path) catch {};
		{
			const file = try cwd.createFile(self.io, path, .{ .exclusive = true, .permissions = @enumFromInt(0o600) });
			defer file.close(self.io);
			try file.writeStreamingAll(self.io, image.pixels);
		}
		return std.fmt.allocPrint(allocator, "{f}", .{std.json.fmt(.{
			.path = path, .width = image.width, .height = image.height, .frame = frame, .mark = try std.fmt.allocPrint(a, "{x}", .{image.mark}),
			.pid = json.integer(json.field(client, "pid")),
			.window = hypr.Client.of(client) orelse return error.TargetGone,
		}, .{})});
	}

	fn region(self: *Screenshot, ocr: bool) void {
		const config = loadConfig(self.io, self.allocator);
		defer config.deinit(self.allocator);

		self.applyConfig(config);

		var arena = std.heap.ArenaAllocator.init(self.allocator);
		defer arena.deinit();
		const allocator = arena.allocator();

		const monitors = loadMonitors(self.io, allocator) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return;
		};
		if (monitors.len == 0) {
			std.debug.print("screenshot: no monitor\n", .{});
			return;
		}

		const overlay = self.overlayParams(allocator) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return;
		};

		const outputs = allocator.alloc(shotlayer.Output, monitors.len) catch return;
		for (monitors, 0..) |monitor, index| {
			const name = allocator.dupeSentinel(u8, monitor.name, 0) catch return;
			outputs[index] = .{
				.name = name.ptr,
				.logical_w = monitor.width,
				.logical_h = monitor.height,
				.scale120 = monitor.scale120,
			};
		}

		const windows = loadWindows(self.io, allocator, monitors) catch &[_]shotlayer.Window{};
		const font_path = allocator.dupeSentinel(u8, overlay.font, 0) catch return;

		const request = shotlayer.Request{
			.outputs = outputs.ptr,
			.n_outputs = @intCast(outputs.len),
			.windows = if (windows.len > 0) windows.ptr else null,
			.n_windows = @intCast(windows.len),
			.window_mode = @intFromBool(overlay.window_mode),
			.font_px = @intCast(overlay.font_px),
			.font_path = font_path.ptr,
			.dim = ink(overlay.dim),
			.edge = ink(overlay.edge),
			.label = ink(overlay.label),
			.text = ink(overlay.text),
			.dim_alpha = @intCast(overlay.dim_alpha),
			.timeout_ms = select_timeout_ms,
		};

		const maybe = shotlayer.select(self.allocator, &request) catch return;
		const shot = maybe orelse return;
		defer shot.deinit(self.allocator);

		if (shot.window) |index| {
			if (index < windows.len) {
				const window = windows[index];
				const captured = capture.toplevel(self.allocator, std.mem.sliceTo(window.identifier, 0), std.mem.sliceTo(window.title, 0), std.mem.sliceTo(window.app_id, 0), .{}, capture_timeout_ms) catch null;
				if (captured) |image| {
					defer image.deinit(self.allocator);
					self.completeRegion(ocr, config, image.pixels, image.width, image.height, shot.output);
					return;
				}
				std.debug.print("screenshot: toplevel capture failed, using frozen crop\n", .{});
			}
		}

		self.completeRegion(ocr, config, shot.pixels, shot.width, shot.height, shot.output);
	}

	fn completeRegion(self: *Screenshot, ocr: bool, config: Config, pixels: []const u8, width: usize, height: usize, monitor: []const u8) void {
		if (ocr) {
			const copy = self.allocator.dupe(u8, pixels) catch return;
			self.startOcr(copy, width, height);
			return;
		}

		self.finish(config, pixels, width, height, monitor);
	}

	const Overlay = struct {
		font: []u8,
		font_px: i64,
		window_mode: bool,
		dim: color.Rgb,
		edge: color.Rgb,
		label: color.Rgb,
		text: color.Rgb,
		dim_alpha: i64,
	};

	fn overlayParams(self: *Screenshot, allocator: Allocator) !Overlay {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		return .{
			.font = try allocator.dupe(u8, self.font_path),
			.font_px = overlay_font_px,
			.window_mode = self.window_mode,
			.dim = self.ink_dim,
			.edge = self.ink_edge,
			.label = self.ink_label,
			.text = self.ink_text,
			.dim_alpha = self.dim_alpha,
		};
	}

	const Emit = struct {
		copy: bool,
		save: bool,
		notify: bool,
	};

	fn finish(self: *Screenshot, config: Config, pixels: []const u8, width: usize, height: usize, monitor: []const u8) void {
		_ = self.emit(config, pixels, width, height, monitor, .{
			.copy = config.copy,
			.save = config.save,
			.notify = std.mem.eql(u8, config.after, "notification"),
		});
	}

	fn emit(self: *Screenshot, config: Config, pixels: []const u8, width: usize, height: usize, monitor: []const u8, options: Emit) bool {
		const encoded = png.encodeRgba(self.allocator, width, height, width * 4, 4, pixels) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return false;
		};
		defer self.allocator.free(encoded);

		if (options.copy) clipboard.copyImage(self.io, encoded);

		const path = if (options.save) savePath(self.io, self.allocator, config.dir, config.pattern) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return false;
		} else tempPath(self.io, self.allocator) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return false;
		};
		defer self.allocator.free(path);

		proc.writeFileAtomic(self.io, self.allocator, path, encoded) catch |err| {
			std.debug.print("screenshot: {s}\n", .{@errorName(err)});
			return false;
		};

		self.publish(path, width, height, options.save, monitor);

		if (options.notify) self.notify(path);
		return true;
	}

	fn publish(self: *Screenshot, path: []const u8, width: usize, height: usize, saved: bool, monitor: []const u8) void {
		const copy = self.allocator.dupe(u8, path) catch return;
		const monitor_copy = self.allocator.dupe(u8, monitor) catch {
			self.allocator.free(copy);
			return;
		};

		self.mutex.lockUncancelable(self.io);
		discardTemp(self.io, self.latest);
		if (self.latest) |old| {
			self.allocator.free(old.path);
			self.allocator.free(old.monitor);
		}
		self.latest = .{ .path = copy, .width = width, .height = height, .saved = saved, .monitor = monitor_copy };
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	fn clear(self: *Screenshot) void {
		self.mutex.lockUncancelable(self.io);
		if (self.latest) |latest| {
			discardTemp(self.io, latest);
			self.allocator.free(latest.path);
			self.allocator.free(latest.monitor);
			self.latest = null;
		}
		self.mutex.unlock(self.io);

		self.hub.publish();
	}

	pub fn openThunk(ctx: *anyopaque) void {
		const self: *Screenshot = @ptrCast(@alignCast(ctx));
		self.openLatest();
	}

	fn openLatest(self: *Screenshot) void {
		self.mutex.lockUncancelable(self.io);
		const path = if (self.latest) |latest| self.allocator.dupe(u8, latest.path) catch null else null;
		self.mutex.unlock(self.io);

		const value = path orelse return;
		defer self.allocator.free(value);

		exec.detach(self.io, &.{ "xdg-open", value }) catch {};
	}

	const OcrJob = struct {
		owner: *Screenshot,
		pixels: []u8,
		width: usize,
		height: usize,
		lang: []u8,
	};

	fn startOcr(self: *Screenshot, pixels: []u8, width: usize, height: usize) void {
		self.mutex.lockUncancelable(self.io);
		if (self.ocr_busy or width == 0 or height == 0) {
			self.mutex.unlock(self.io);
			self.allocator.free(pixels);
			return;
		}
		const lang = self.allocator.dupe(u8, if (self.ocr_lang.len > 0) self.ocr_lang else "eng") catch {
			self.mutex.unlock(self.io);
			self.allocator.free(pixels);
			return;
		};
		self.ocr_busy = true;
		self.allocator.free(self.ocr_text);
		self.ocr_text = &.{};
		self.mutex.unlock(self.io);
		self.hub.publish();

		const job = OcrJob{ .owner = self, .pixels = pixels, .width = width, .height = height, .lang = lang };
		const thread = std.Thread.spawn(.{}, ocrWorker, .{job}) catch {
			self.allocator.free(pixels);
			self.allocator.free(lang);
			const empty = self.allocator.alloc(u8, 0) catch {
				self.mutex.lockUncancelable(self.io);
				self.ocr_busy = false;
				self.mutex.unlock(self.io);
				self.hub.publish();
				return;
			};
			self.finishOcr(empty);
			return;
		};
		thread.detach();
	}

	fn ocrWorker(job: OcrJob) void {
		const self = job.owner;
		defer self.allocator.free(job.pixels);
		defer self.allocator.free(job.lang);

		var output: []u8 = self.allocator.alloc(u8, 0) catch return;
		var failed = true;
		defer self.finishOcr(output);

		const encoded = png.encodeRgba(self.allocator, job.width, job.height, job.width * 4, 4, job.pixels) catch |err| {
			std.debug.print("screenshot: ocr encode {s}\n", .{@errorName(err)});
			return;
		};
		defer self.allocator.free(encoded);

		const path = std.fmt.allocPrint(self.allocator, "{s}/yudae-ocr-{d}.png", .{ proc.runtimeDir(self.io, self.allocator), std.Io.Clock.real.now(self.io).toMilliseconds() }) catch return;
		defer self.allocator.free(path);
		defer std.Io.Dir.cwd().deleteFile(self.io, path) catch {};

		proc.writeFileAtomic(self.io, self.allocator, path, encoded) catch |err| {
			std.debug.print("screenshot: ocr write {s}\n", .{@errorName(err)});
			return;
		};

		const result = exec.runWith(self.io, self.allocator, &.{ "timeout", "20", "tesseract", path, "-", "-l", job.lang, "--psm", "6" }, .{ .limit = 4 * 1024 * 1024 }) catch |err| {
			std.debug.print("screenshot: ocr exec {s}\n", .{@errorName(err)});
			return;
		};
		defer result.deinit(self.allocator);

		const parsed = ocrText(self.allocator, result.code, result.out) catch |err| {
			std.debug.print("screenshot: ocr text {s}\n", .{@errorName(err)});
			return;
		};
		self.allocator.free(output);
		output = parsed.text;
		failed = parsed.failed;
		if (failed) std.debug.print("screenshot: ocr tesseract failed ({d})\n", .{result.code});
		if (!failed and output.len > 0) clipboard.copy(self.io, output);
	}

	fn finishOcr(self: *Screenshot, content: []u8) void {
		self.mutex.lockUncancelable(self.io);
		self.allocator.free(self.ocr_text);
		self.ocr_text = content;
		self.ocr_busy = false;
		const chosen = ocrSound(self.ocr_text, self.ocr_sound, self.ocr_fail_sound);
		const picked = if (chosen.len > 0) self.allocator.dupe(u8, chosen) catch null else null;
		self.mutex.unlock(self.io);

		self.hub.publish();

		const path = picked orelse return;
		defer self.allocator.free(path);
		sound.play(self.io, path);
	}

	fn notify(self: *Screenshot, path: []const u8) void {
		const notes = self.notes orelse return;

		self.mutex.lockUncancelable(self.io);
		const ms: i32 = @intCast(std.math.clamp(self.thumb_ms, 0, std.math.maxInt(i32)));
		self.mutex.unlock(self.io);

		notes.show(notes.ctx, path, "Click to open", ms, .{ .ctx = self, .run = openThunk });
	}

	pub fn render(self: *Screenshot, writer: *Writer) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		const out = Out{
			.latest = if (self.latest) |latest| .{ .path = latest.path, .width = latest.width, .height = latest.height, .saved = latest.saved, .monitor = latest.monitor } else null,
			.after = self.after,
			.thumb = .{ .ms = self.thumb_ms, .corner = self.thumb_corner, .size = self.thumb_size },
			.ocr = .{ .busy = self.ocr_busy, .text = self.ocr_text },
		};

		try writer.print("{f}", .{std.json.fmt(out, .{})});
	}
};

fn ink(rgb: color.Rgb) shotlayer.Ink {
	return .{ .r = rgb[0], .g = rgb[1], .b = rgb[2] };
}

fn scrimAlpha(value: f64) i64 {
	if (!(value > 0)) return 0;
	if (value >= 1) return 255;

	return @intFromFloat(@round(value * 255.0));
}

fn text(cfg: Settings, key: []const u8, allocator: Allocator, fallback: []const u8) []u8 {
	return cfg.text(key, allocator) orelse allocator.dupe(u8, fallback) catch &.{};
}

fn loadConfig(io: Io, allocator: Allocator) Config {
	const cfg = Settings.load(io, allocator) orelse return .{
		.after = allocator.dupe(u8, "thumbnail") catch &.{},
		.thumb_ms = 6000,
		.thumb_corner = allocator.dupe(u8, "bottomRight") catch &.{},
		.thumb_size = 220,
		.save = true,
		.copy = true,
		.cursor = false,
		.delay_ms = 0,
		.dir = allocator.dupe(u8, "~/Desktop") catch &.{},
		.pattern = allocator.dupe(u8, "Screenshot %Y-%m-%d at %H.%M.%S") catch &.{},
		.window_mode = true,
		.ink_dim = fallback_ink_dim,
		.ink_edge = fallback_ink_edge,
		.ink_label = fallback_ink_label,
		.ink_text = fallback_ink_text,
		.dim_alpha = fallback_dim_alpha,
		.ocr_lang = allocator.dupe(u8, "eng") catch &.{},
		.ocr_sound = allocator.dupe(u8, "/usr/share/sounds/freedesktop/stereo/complete.oga") catch &.{},
		.ocr_fail_sound = allocator.dupe(u8, "/usr/share/sounds/freedesktop/stereo/dialog-error.oga") catch &.{},
	};
	defer cfg.deinit();

	return .{
		.after = text(cfg, "screenshotAfter", allocator, "thumbnail"),
		.thumb_ms = cfg.int("screenshotThumbMs", 6000),
		.thumb_corner = text(cfg, "screenshotThumbCorner", allocator, "bottomRight"),
		.thumb_size = cfg.int("screenshotThumbSize", 220),
		.save = cfg.flag("screenshotSave", true),
		.copy = cfg.flag("screenshotCopy", true),
		.cursor = cfg.flag("screenshotCursor", false),
		.delay_ms = cfg.int("screenshotDelayMs", 0),
		.dir = text(cfg, "screenshotDir", allocator, "~/Desktop"),
		.pattern = text(cfg, "screenshotName", allocator, "Screenshot %Y-%m-%d at %H.%M.%S"),
		.window_mode = cfg.flag("screenshotWindowMode", true),
		.ink_dim = cfg.ink("screenshotInkDim", cfg.ink("surface", fallback_ink_dim)),
		.ink_edge = cfg.ink("screenshotInkSelection", cfg.ink("foreground", fallback_ink_edge)),
		.ink_label = cfg.ink("screenshotInkLabel", cfg.ink("surfaceRaised", fallback_ink_label)),
		.ink_text = cfg.ink("screenshotInkText", cfg.ink("foreground", fallback_ink_text)),
		.dim_alpha = scrimAlpha(cfg.num("appScrim", 0.6)),
		.ocr_lang = text(cfg, "screenshotOcrLang", allocator, "eng"),
		.ocr_sound = text(cfg, "screenshotOcrSound", allocator, "/usr/share/sounds/freedesktop/stereo/complete.oga"),
		.ocr_fail_sound = text(cfg, "screenshotOcrFailSound", allocator, "/usr/share/sounds/freedesktop/stereo/dialog-error.oga"),
	};
}

fn homePath(io: Io, allocator: Allocator, path: []const u8) ![]u8 {
	if (std.mem.eql(u8, path, "~")) return allocator.dupe(u8, proc.home(io, allocator));
	if (std.mem.startsWith(u8, path, "~/")) return std.fmt.allocPrint(allocator, "{s}/{s}", .{ proc.home(io, allocator), path[2..] });

	return allocator.dupe(u8, path);
}

fn shotName(io: Io, allocator: Allocator, pattern: []const u8) ![]u8 {
	const offset = localtime.offsetMs(io, allocator) orelse 0;
	return localtime.strftime(allocator, std.Io.Clock.real.now(io).toMilliseconds(), offset, pattern);
}

fn savePath(io: Io, allocator: Allocator, dir: []const u8, pattern: []const u8) ![]u8 {
	const home = try homePath(io, allocator, dir);
	defer allocator.free(home);

	const name = try shotName(io, allocator, pattern);
	defer allocator.free(name);

	return std.fmt.allocPrint(allocator, "{s}/{s}.png", .{ home, name });
}

fn tempPath(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudae-shot-{d}.png", .{ proc.runtimeDir(io, allocator), std.Io.Clock.real.now(io).toMilliseconds() });
}

fn discardTemp(io: Io, latest: ?Latest) void {
	const old = latest orelse return;
	if (old.saved) return;
	std.Io.Dir.cwd().deleteFile(io, old.path) catch {};
}

fn loadMonitors(io: Io, allocator: Allocator) ![]Monitor {
	const body = try hypr.request(io, allocator, "j/monitors");
	const parsed = try json.parse(allocator, body);

	var found: std.ArrayList(Monitor) = .empty;

	for (json.list(parsed.value)) |monitor| {
		if (json.flag(monitor, "disabled")) continue;

		const name = json.textAt(monitor, "name");
		if (name.len == 0) continue;

		const width: i32 = @intCast(json.integer(json.field(monitor, "width")));
		const height: i32 = @intCast(json.integer(json.field(monitor, "height")));
		if (width <= 0 or height <= 0) continue;

		const scale: f64 = json.numberAt(monitor, "scale");
		const scale120: i32 = if (scale > 0) @intFromFloat(std.math.clamp(@round(scale * 120.0), 30, 960)) else 120;
		const logical_w: i32 = if (scale > 0) @intFromFloat(std.math.clamp(@round(@as(f64, @floatFromInt(width)) / scale), 1, @as(f64, @floatFromInt(width)))) else width;
		const logical_h: i32 = if (scale > 0) @intFromFloat(std.math.clamp(@round(@as(f64, @floatFromInt(height)) / scale), 1, @as(f64, @floatFromInt(height)))) else height;

		try found.append(allocator, .{
			.name = try allocator.dupe(u8, name),
			.x = @intCast(json.integer(json.field(monitor, "x"))),
			.y = @intCast(json.integer(json.field(monitor, "y"))),
			.width = logical_w,
			.height = logical_h,
			.scale120 = scale120,
			.focused = json.flag(monitor, "focused"),
		});
	}

	return found.toOwnedSlice(allocator);
}

fn loadWindows(io: Io, allocator: Allocator, monitors: []const Monitor) ![]shotlayer.Window {
	const body = try hypr.request(io, allocator, "j/clients");
	const parsed = try json.parse(allocator, body);

	var found: std.ArrayList(shotlayer.Window) = .empty;

	for (json.list(parsed.value)) |client| {
		if (!json.flag(client, "mapped") or json.flag(client, "hidden")) continue;

		const index = json.integer(json.field(client, "monitor"));
		if (index < 0 or index >= monitors.len) continue;

		const at = json.listAt(client, "at");
		const size = json.listAt(client, "size");
		if (at.len < 2 or size.len < 2) continue;

		const width = json.integer(size[0]);
		const height = json.integer(size[1]);
		if (width <= 0 or height <= 0) continue;

		const workspace = json.textDeep(client, &.{ "workspace", "name" });
		if (std.mem.startsWith(u8, workspace, "special:")) continue;

		const monitor = monitors[@intCast(index)];
		const identifier = try allocator.dupeSentinel(u8, json.textAt(client, "stableId"), 0);
		const title = try allocator.dupeSentinel(u8, json.textAt(client, "title"), 0);
		const app_id = try allocator.dupeSentinel(u8, json.textAt(client, "class"), 0);
		try found.append(allocator, .{
			.identifier = identifier.ptr,
			.title = title.ptr,
			.app_id = app_id.ptr,
			.output = @intCast(index),
			.x = @intCast(json.integer(at[0]) - monitor.x),
			.y = @intCast(json.integer(at[1]) - monitor.y),
			.w = @intCast(width),
			.h = @intCast(height),
		});
	}

	return found.toOwnedSlice(allocator);
}

fn pickWindow(list: []const json.Value, wanted: []const u8) !json.Value {
	if (wanted.len > 0) return windowname.find(list, wanted);
	for (list) |client| if (json.flag(client, "mapped") and json.integer(json.field(client, "focusHistoryID")) == 0) return client;
	return error.TargetGone;
}

fn focusedOutput(io: Io, allocator: Allocator) ![]u8 {
	var arena = std.heap.ArenaAllocator.init(allocator);
	defer arena.deinit();

	const monitors = try loadMonitors(io, arena.allocator());

	var fallback: ?[]const u8 = null;
	for (monitors) |monitor| {
		if (monitor.focused) return allocator.dupe(u8, monitor.name);
		if (fallback == null) fallback = monitor.name;
	}

	return allocator.dupe(u8, fallback orelse return error.NoMonitor);
}

test "the snapshot carries the documented screenshot keys" {
	const out = Out{
		.latest = .{ .path = "/run/user/1000/yudae-shot-1.png", .width = 1920, .height = 1080, .saved = false, .monitor = "eDP-1" },
		.after = "thumbnail",
		.thumb = .{ .ms = 6000, .corner = "bottomRight", .size = 220 },
		.ocr = .{ .busy = false, .text = "" },
	};

	var buffer: [512]u8 = undefined;
	var writer: std.Io.Writer = .fixed(&buffer);
	try writer.print("{f}", .{std.json.fmt(out, .{})});

	try std.testing.expectEqualStrings(
		"{\"latest\":{\"path\":\"/run/user/1000/yudae-shot-1.png\",\"width\":1920,\"height\":1080,\"saved\":false,\"monitor\":\"eDP-1\"},\"after\":\"thumbnail\",\"thumb\":{\"ms\":6000,\"corner\":\"bottomRight\",\"size\":220},\"ocr\":{\"busy\":false,\"text\":\"\"}}",
		writer.buffered(),
	);
}

test "a replaced temporary shot is deleted and a saved one is kept" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const temp = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/temp.png", .{tmp.sub_path});
	defer allocator.free(temp);
	const saved = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/saved.png", .{tmp.sub_path});
	defer allocator.free(saved);

	for ([_][]const u8{ temp, saved }) |path| {
		var file = try std.Io.Dir.cwd().createFile(io, path, .{});
		file.close(io);
	}

	discardTemp(io, .{ .path = temp, .width = 1, .height = 1, .saved = false, .monitor = "" });
	discardTemp(io, .{ .path = saved, .width = 1, .height = 1, .saved = true, .monitor = "" });

	try std.testing.expectError(error.FileNotFound, std.Io.Dir.cwd().statFile(io, temp, .{}));
	_ = try std.Io.Dir.cwd().statFile(io, saved, .{});
}

test "dismiss drops the latest shot and deletes its temporary file" {
	const io = std.testing.io;
	const allocator = std.testing.allocator;

	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();

	const path = try std.fmt.allocPrint(allocator, ".zig-cache/tmp/{s}/temp.png", .{tmp.sub_path});

	var file = try std.Io.Dir.cwd().createFile(io, path, .{});
	file.close(io);

	var hub_arena = std.heap.ArenaAllocator.init(allocator);
	defer hub_arena.deinit();

	var hub: hubmod.Hub = .{ .allocator = hub_arena.allocator(), .io = io };
	var shot: Screenshot = .{ .allocator = allocator, .io = io, .hub = &hub };
	shot.latest = .{ .path = path, .width = 1, .height = 1, .saved = false, .monitor = try allocator.dupe(u8, "eDP-1") };

	shot.clear();

	try std.testing.expect(shot.latest == null);
	try std.testing.expectError(error.FileNotFound, std.Io.Dir.cwd().statFile(io, path, .{}));

	shot.clear();
}

test "commands route open, dismiss and shots" {
	const allocator = std.testing.allocator;
	var open = try json.parse(allocator, "{\"open\":true}");
	defer open.deinit();
	const first = parseCommand(open.value);
	try std.testing.expect(first.open);
	try std.testing.expect(!first.dismiss);
	try std.testing.expectEqual(Shot.none, first.shot);

	var shot = try json.parse(allocator, "{\"shot\":\"ocr\",\"dismiss\":true}");
	defer shot.deinit();
	const second = parseCommand(shot.value);
	try std.testing.expect(second.dismiss);
	try std.testing.expectEqual(Shot.ocr, second.shot);
	try std.testing.expect(!second.open);
}

test "ocr text is trimmed and a failed command is empty" {
	const allocator = std.testing.allocator;
	const clean = try ocrText(allocator, 0, "  OCR TEST 4217 \r\n\n");
	defer allocator.free(clean.text);
	try std.testing.expect(!clean.failed);
	try std.testing.expectEqualStrings("OCR TEST 4217", clean.text);

	const failed = try ocrText(allocator, 127, "timeout: tesseract: No such file\n");
	defer allocator.free(failed.text);
	try std.testing.expect(failed.failed);
	try std.testing.expectEqualStrings("", failed.text);
}

test "ocr picks the success sound only when it found text" {
	const ok = "/sounds/ok.oga";
	const fail = "/sounds/fail.oga";

	try std.testing.expectEqualStrings(ok, ocrSound("OCR TEST 4217", ok, fail));
	try std.testing.expectEqualStrings(fail, ocrSound("", ok, fail));
	try std.testing.expectEqualStrings("", ocrSound("OCR TEST 4217", "", fail));
	try std.testing.expectEqualStrings("", ocrSound("", ok, ""));
}

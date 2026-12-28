const std = @import("std");
const json = @import("../../lib/text/json.zig");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");
const sleep = @import("../../lib/sys/sleep.zig");
const grid = @import("grid.zig");

const linux = std.os.linux;
const Allocator = std.mem.Allocator;
const Io = std.Io;

const plain_color: u32 = 0xffffffff;
const kept_lines = 10_000;
const frame_ms = 16;
const most_ahead = 3;
const most_paste = 1 << 20;
const most_line = 8 << 20;

const Glyph = extern struct { text: [60]u8, len: u32, front: u32, back: u32, style: u16, width: u16 };
const View = extern struct { x: c_int, y: c_int, shown: c_int, at: u64, total: u64, title: ?[*]const u8, title_len: usize };

const Term = opaque {};
extern fn tm_spawn(argv: [*:null]const ?[*:0]const u8, envp: [*:null]const ?[*:0]const u8, cwd: [*:0]const u8, cols: c_int, rows: c_int, pid: *i32) c_int;
extern fn tm_winsize(fd: c_int, cols: c_int, rows: c_int) c_int;
extern fn tm_new(cols: c_int, rows: c_int, fd: c_int) ?*Term;
extern fn tm_free(term: *Term) void;
extern fn tm_resize(term: *Term, cols: c_int, rows: c_int) void;
extern fn tm_feed(term: *Term, bytes: [*]const u8, len: usize) void;
extern fn tm_keep(term: *Term, lines: usize) void;
extern fn tm_look(term: *Term, all: c_int, view: *View) c_int;
extern fn tm_line(term: *Term, out: [*]Glyph) c_int;
extern fn tm_seen(term: *Term) void;
extern fn tm_scroll(term: *Term, rows: c_long) void;
extern fn tm_press(term: *Term, key: c_int, plain: u32, mods: c_int, text: ?[*]const u8, text_len: usize, out: [*]u8, room: usize) usize;
extern fn tm_mouse(term: *Term) c_int;
extern fn tm_alternate(term: *Term) c_int;
extern fn tm_click(term: *Term, action: c_int, button: c_int, held: c_int, x: c_int, y: c_int, mods: c_int, out: [*]u8, room: usize) usize;
extern fn tm_mark(term: *Term, x: c_int, y: c_int, clicks: c_int) c_int;
extern fn tm_extend(term: *Term, x: c_int, y: c_int) c_int;
extern fn tm_unmark(term: *Term) void;
extern fn tm_copy(term: *Term, out: *[*]u8, len: *usize) c_int;
extern fn tm_copied(text: [*]u8, len: usize) void;
extern fn tm_paste(term: *Term, text: [*]u8, len: usize, out: [*]u8, room: usize) usize;

const named = std.StaticStringMap(c_int).initComptime(.{
	.{ "Backspace", 53 }, .{ "Enter", 58 },     .{ "Space", 63 },      .{ "Tab", 64 },       .{ "Delete", 68 },
	.{ "End", 69 },       .{ "Home", 71 },      .{ "Insert", 72 },     .{ "PageDown", 73 },  .{ "PageUp", 74 },
	.{ "ArrowDown", 75 }, .{ "ArrowLeft", 76 }, .{ "ArrowRight", 77 }, .{ "ArrowUp", 78 },   .{ "Escape", 120 },
	.{ "F1", 121 },       .{ "F2", 122 },       .{ "F3", 123 },        .{ "F4", 124 },       .{ "F5", 125 },
	.{ "F6", 126 },       .{ "F7", 127 },       .{ "F8", 128 },        .{ "F9", 129 },       .{ "F10", 130 },
	.{ "F11", 131 },      .{ "F12", 132 },
});

const Press = struct { key: c_int, plain: u32 };

fn pressed(name: []const u8) ?Press {
	if (named.get(name)) |key| return .{ .key = key, .plain = 0 };
	if ((std.unicode.utf8CountCodepoints(name) catch return null) != 1) return null;
	const point = std.unicode.utf8Decode(name) catch return null;
	const key: c_int = switch (point) {
		'a'...'z' => @intCast(20 + point - 'a'),
		'0'...'9' => @intCast(6 + point - '0'),
		'`' => 1,
		'\\' => 2,
		'[' => 3,
		']' => 4,
		',' => 5,
		'=' => 16,
		'-' => 46,
		'.' => 47,
		'\'' => 48,
		';' => 49,
		'/' => 50,
		else => 0,
	};
	return .{ .key = key, .plain = point };
}

fn sized(value: json.Value, key: []const u8) ?[2]u16 {
	const pair = json.listAt(value, key);
	if (pair.len != 2) return null;
	return .{ @intCast(std.math.clamp(json.integer(pair[0]), 2, grid.max_cols)), @intCast(std.math.clamp(json.integer(pair[1]), 1, grid.max_rows)) };
}

const Shell = struct {
	allocator: Allocator,
	term: *Term,
	fd: i32,
	size: [2]u16,
	glyphs: []Glyph,
	typed: std.ArrayListUnmanaged(u8) = .empty,
	number: i64 = 0,
	done: i64 = 0,
	above: bool = false,
	watched: bool = true,
	stale: bool = true,
	all: bool = true,
	marked: bool = false,
	copy: bool = false,
	held: bool = false,

	fn init(allocator: Allocator, fd: i32, size: [2]u16) !Shell {
		const term = tm_new(size[0], size[1], fd) orelse return error.TerminalFailed;
		errdefer tm_free(term);
		tm_keep(term, kept_lines);
		return .{ .allocator = allocator, .term = term, .fd = fd, .size = size, .glyphs = try allocator.alloc(Glyph, grid.max_cols) };
	}

	fn deinit(self: *Shell) void {
		self.typed.deinit(self.allocator);
		self.allocator.free(self.glyphs);
		tm_free(self.term);
	}

	fn hear(self: *Shell, value: json.Value) !void {
		if (json.field(value, "done") != null) {
			self.done = std.math.clamp(json.integer(json.field(value, "done")), self.done, self.number);
		} else if (json.field(value, "watch") != null) {
			self.watched = json.flag(value, "watch");
			self.done, self.all, self.stale = .{ self.number, true, true };
		} else if (sized(value, "size")) |size| {
			if (std.meta.eql(size, self.size)) return;
			self.size = size;
			tm_resize(self.term, size[0], size[1]);
			_ = tm_winsize(self.fd, size[0], size[1]);
			self.all, self.stale = .{ true, true };
		} else if (json.field(value, "scroll") != null) {
			tm_scroll(self.term, @intCast(std.math.clamp(json.integer(json.field(value, "scroll")), -kept_lines, kept_lines)));
			self.above, self.stale = .{ true, true };
		} else if (json.field(value, "mouse") != null) {
			try self.point(json.field(value, "mouse").?);
		} else if (json.field(value, "copy") != null) {
			self.copy = true;
		} else if (json.field(value, "text") != null) {
			const text = json.textAt(value, "text");
			for (text) |byte| if (byte < 0x20 or byte == 0x7f) return;
			try self.send(text);
		} else if (json.field(value, "press") != null) {
			const press = pressed(json.textAt(value, "press")) orelse return;
			const text = json.textAt(value, "as");
			var out: [128]u8 = undefined;
			const len = tm_press(self.term, press.key, press.plain, @intCast(json.integer(json.field(value, "mods")) & 0xf), text.ptr, text.len, &out, out.len);
			try self.send(out[0..len]);
		} else if (json.field(value, "paste") != null) {
			const text = json.textAt(value, "paste");
			if (text.len == 0 or text.len > most_paste) return;
			const own = try self.allocator.dupe(u8, text);
			defer self.allocator.free(own);
			const out = try self.allocator.alloc(u8, own.len + 64);
			defer self.allocator.free(out);
			try self.send(out[0..tm_paste(self.term, own.ptr, own.len, out.ptr, out.len)]);
		}
	}

	fn unmark(self: *Shell) void {
		if (!self.marked) return;
		tm_unmark(self.term);
		self.marked, self.all, self.stale = .{ false, true, true };
	}

	/// The program gets the mouse when it asked for it, unless Shift is held. Otherwise it marks text and scrolls.
	fn point(self: *Shell, value: json.Value) !void {
		const at = json.listAt(value, "at");
		if (at.len != 2) return;
		const x: c_int = @intCast(std.math.clamp(json.integer(at[0]), 0, self.size[0] - 1));
		const y: c_int = @intCast(std.math.clamp(json.integer(at[1]), 0, self.size[1] - 1));
		const mods: c_int = @intCast(json.integer(json.field(value, "mods")) & 0xf);
		const button: c_int = @intCast(std.math.clamp(json.integer(json.field(value, "button")), 1, 3));
		const what = std.meta.stringToEnum(enum { down, move, up, wheel }, json.textAt(value, "do")) orelse return;
		const theirs = tm_mouse(self.term) != 0 and mods & 1 == 0;
		var out: [64]u8 = undefined;
		if (what == .wheel) {
			const rows = std.math.clamp(json.integer(json.field(value, "rows")), -kept_lines, kept_lines);
			if (!theirs and tm_alternate(self.term) == 0) {
				tm_scroll(self.term, @intCast(rows));
				self.above, self.stale = .{ true, true };
				return;
			}
			for (0..@intCast(@min(@abs(rows), self.size[1]))) |_| {
				const len = if (theirs) tm_click(self.term, 0, if (rows < 0) 4 else 5, 0, x, y, mods, &out, out.len) else tm_press(self.term, if (rows < 0) named.get("ArrowUp").? else named.get("ArrowDown").?, 0, 0, null, 0, &out, out.len);
				try self.typed.appendSlice(self.allocator, out[0..len]);
			}
		} else if (theirs or self.held) {
			self.held = what != .up;
			const len = tm_click(self.term, switch (what) {
				.down => 0,
				.up => 1,
				else => 2,
			}, button, @intFromBool(self.held), x, y, mods, &out, out.len);
			if (what == .down) self.unmark();
			try self.typed.appendSlice(self.allocator, out[0..len]);
		} else if (button == 1 and what != .up) {
			const clicks: c_int = @intCast(std.math.clamp(json.integer(json.field(value, "clicks")), 1, 3));
			if (what == .down) self.unmark();
			const done = if (what == .down) tm_mark(self.term, x, y, clicks) else tm_extend(self.term, x, y);
			if (done == 0) self.marked, self.all, self.stale = .{ true, true, true };
		}
	}

	fn copied(self: *Shell, w: *Io.Writer) !void {
		self.copy = false;
		var text: [*]u8 = undefined;
		var len: usize = 0;
		if (tm_copy(self.term, &text, &len) != 0) return;
		defer tm_copied(text, len);
		if (len == 0 or len > most_paste or !std.unicode.utf8ValidateSlice(text[0..len])) return;
		try w.writeAll("{\"copied\":");
		try json.encodeText(w, text[0..len]);
		try w.writeAll("}\n");
	}

	fn send(self: *Shell, bytes: []const u8) !void {
		if (bytes.len == 0) return;
		self.unmark();
		if (self.above) {
			tm_scroll(self.term, 0);
			self.above, self.stale = .{ false, true };
		}
		try self.typed.appendSlice(self.allocator, bytes);
	}

	fn push(self: *Shell) void {
		while (self.typed.items.len > 0) {
			const n = linux.write(self.fd, self.typed.items.ptr, self.typed.items.len);
			if (sock.failed(n) or n == 0) return;
			self.typed.replaceRangeAssumeCapacity(0, n, &.{});
		}
	}

	fn feed(self: *Shell, bytes: []const u8) void {
		tm_feed(self.term, bytes.ptr, bytes.len);
		self.stale = true;
	}

	fn due(self: *const Shell) bool {
		return self.watched and self.stale and self.number - self.done < most_ahead;
	}

	fn frame(self: *Shell, w: *Io.Writer) !void {
		var view: View = undefined;
		if (tm_look(self.term, @intFromBool(self.all), &view) != 0) return error.TerminalFailed;
		self.number += 1;
		try w.print("{{\"frame\":{{\"n\":{d},\"all\":{},\"cols\":{d},\"rows\":{d},\"at\":{d},\"total\":{d},\"cursor\":[{d},{d},{}],\"title\":", .{ self.number, self.all, self.size[0], self.size[1], view.at, view.total, view.x, view.y, view.shown != 0 });
		try json.encodeText(w, if (view.title) |title| title[0..view.title_len] else "");
		try w.writeAll(",\"lines\":[");
		var first = true;
		while (true) {
			const y = tm_line(self.term, self.glyphs.ptr);
			if (y < 0) break;
			if (!first) try w.writeByte(',');
			first = false;
			try w.print("[{d},[", .{y});
			try line(w, self.glyphs[0..self.size[0]]);
			try w.writeAll("]]");
		}
		try w.writeAll("]}}\n");
		tm_seen(self.term);
		self.stale, self.all = .{ false, false };
	}
};

fn alike(a: Glyph, b: Glyph) bool {
	return a.front == b.front and a.back == b.back and a.style == b.style;
}

fn line(w: *Io.Writer, glyphs: []const Glyph) !void {
	var end = glyphs.len;
	while (end > 0 and glyphs[end - 1].len == 1 and glyphs[end - 1].text[0] == ' ' and glyphs[end - 1].width == 1 and glyphs[end - 1].back == plain_color and glyphs[end - 1].style == 0) end -= 1;
	var at: usize = 0;
	var text: [grid.max_cols * 60]u8 = undefined;
	while (at < end) {
		const from = glyphs[at];
		const start = at;
		var len: usize = 0;
		while (at < end and alike(from, glyphs[at])) : (at += 1) {
			const g = glyphs[at];
			if (g.width == 0) continue;
			if (g.width == 2 and at > start) break;
			@memcpy(text[len..][0..g.len], g.text[0..g.len]);
			len += g.len;
			if (g.width == 2) {
				at = @min(at + 2, end);
				break;
			}
		}
		if (len == 0) continue;
		if (start > 0) try w.writeByte(',');
		try w.print("[{d},{d},", .{ start, if (from.width == 2) 2 else at - start });
		try json.encodeText(w, text[0..len]);
		try w.print(",{d},{d},{d}]", .{ color(from.front), color(from.back), from.style });
	}
}

fn color(value: u32) i64 {
	return if (value == plain_color) -1 else value;
}

fn now(io: Io) i64 {
	return @intCast(@divTrunc(Io.Clock.now(.awake, io).nanoseconds, std.time.ns_per_ms));
}

pub fn main(io: Io, allocator: Allocator, args: []const []const u8) !void {
	var arena_state: std.heap.ArenaAllocator = .init(allocator);
	defer arena_state.deinit();
	const arena = arena_state.allocator();
	const wish = try json.parse(arena, if (args.len > 0) args[0] else "{}");
	const size = sized(wish.value, "size") orelse .{ 80, 24 };
	const program = try arena.dupeSentinel(u8, proc.envOr(io, arena, "SHELL", "/bin/bash"), 0);
	const argv: [:null]const ?[*:0]const u8 = &.{ program.ptr, "-l" };
	const envp = try proc.childEnviron(io, arena, &.{ "TERM", "COLORTERM", "COLUMNS", "LINES" }, &.{ "TERM=xterm-256color", "COLORTERM=truecolor" });
	var pid: i32 = 0;
	const fd = tm_spawn(argv.ptr, envp, (try arena.dupeSentinel(u8, proc.home(io, arena), 0)).ptr, size[0], size[1], &pid);
	if (fd < 0) return error.SpawnFailed;
	var shell = try Shell.init(allocator, fd, size);
	defer shell.deinit();
	defer over(pid, fd);
	try serve(io, allocator, &shell);
}

fn over(pid: i32, fd: i32) void {
	_ = linux.close(fd);
	_ = linux.kill(-pid, linux.SIG.HUP);
	var code: i32 = 0;
	for (0..100) |_| {
		if (linux.waitpid(pid, &code, linux.W.NOHANG) != 0) return;
		sleep.ms(10);
	}
	_ = linux.kill(-pid, linux.SIG.KILL);
	_ = linux.waitpid(pid, &code, 0);
}

fn serve(io: Io, allocator: Allocator, shell: *Shell) !void {
	var heard: std.ArrayListUnmanaged(u8) = .empty;
	defer heard.deinit(allocator);
	var out: Io.Writer.Allocating = .init(allocator);
	defer out.deinit();
	const buffer = try allocator.alloc(u8, 64 << 10);
	defer allocator.free(buffer);
	var last: i64 = 0;
	while (true) {
		const rest = last + frame_ms - now(io);
		if (shell.due() and rest <= 0) {
			out.clearRetainingCapacity();
			try shell.frame(&out.writer);
			try sock.writeAll(1, out.written());
			last = now(io);
		}
		if (shell.copy) {
			out.clearRetainingCapacity();
			try shell.copied(&out.writer);
			try sock.writeAll(1, out.written());
		}
		var fds = [_]linux.pollfd{
			.{ .fd = 0, .events = linux.POLL.IN, .revents = 0 },
			.{ .fd = shell.fd, .events = if (shell.typed.items.len > 0) linux.POLL.IN | linux.POLL.OUT else linux.POLL.IN, .revents = 0 },
		};
		_ = linux.poll(&fds, fds.len, if (shell.due()) @intCast(@max(1, last + frame_ms - now(io))) else -1);
		if (fds[0].revents != 0) {
			const n = linux.read(0, buffer.ptr, buffer.len);
			if (sock.failed(n) or n == 0) return;
			try heard.appendSlice(allocator, buffer[0..n]);
			if (heard.items.len > most_line) return error.TooLong;
			while (std.mem.indexOfScalar(u8, heard.items, '\n')) |end| {
				if (json.parse(allocator, heard.items[0..end])) |parsed| {
					defer parsed.deinit();
					try shell.hear(parsed.value);
				} else |_| {}
				heard.replaceRangeAssumeCapacity(0, end + 1, &.{});
			}
		}
		if (fds[1].revents & linux.POLL.OUT != 0) shell.push();
		if (fds[1].revents & (linux.POLL.IN | linux.POLL.HUP | linux.POLL.ERR) != 0) {
			const n = linux.read(shell.fd, buffer.ptr, buffer.len);
			if (!sock.failed(n) and n > 0) {
				shell.feed(buffer[0..n]);
			} else if (fds[1].revents & linux.POLL.HUP != 0) {
				return sock.writeAll(1, "{\"ended\":true}\n");
			}
		}
	}
}

fn say(shell: *Shell, allocator: Allocator, text: []const u8) !void {
	const parsed = try json.parse(allocator, text);
	defer parsed.deinit();
	try shell.hear(parsed.value);
}

fn drawn(shell: *Shell, allocator: Allocator) ![]const u8 {
	var out: Io.Writer.Allocating = .init(allocator);
	try shell.frame(&out.writer);
	shell.done = shell.number;
	return out.written();
}

fn has(text: []const u8, part: []const u8) !void {
	if (std.mem.indexOf(u8, text, part) != null) return;
	std.debug.print("{s} is not in {s}\n", .{ part, text });
	return error.Missing;
}

test "a frame holds colors, wide letters, the cursor and only what changed" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 20, 4 });
	defer shell.deinit();
	shell.feed("\x1b]0;box\x07hi \x1b[1;38;2;1;2;3mred\x1b[0m \u{4f60}x\r\ntwo");
	const first = try drawn(&shell, a);
	try has(first, "\"title\":\"box\"");
	try has(first, "[0,[[0,3,\"hi \",-1,-1,0],[3,3,\"red\",66051,-1,1],[6,1,\" \",-1,-1,0],[7,2,\"\u{4f60}\",-1,-1,0],[9,1,\"x\",-1,-1,0]]]");
	try has(first, "\"cursor\":[3,1,true]");
	shell.feed("!");
	const next = try drawn(&shell, a);
	try has(next, "\"lines\":[[1,[[0,4,\"two!\",-1,-1,0]]]]");
	try std.testing.expect(!shell.due());
	try say(&shell, a, "{\"watch\":true}");
	try has(try drawn(&shell, a), "\"hi \"");
}

test "keys follow the program's modes and a paste is marked" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 20, 4 });
	defer shell.deinit();
	try say(&shell, a, "{\"text\":\"\u{e9}\"}");
	try say(&shell, a, "{\"text\":\"\\u001b[A\"}");
	try say(&shell, a, "{\"press\":\"c\",\"mods\":2}");
	try say(&shell, a, "{\"press\":\"ArrowUp\"}");
	try say(&shell, a, "{\"press\":\"nothing\"}");
	shell.feed("\x1b[?1h\x1b[?2004h");
	try say(&shell, a, "{\"press\":\"ArrowUp\"}");
	try say(&shell, a, "{\"paste\":\"a\\nb\"}");
	try std.testing.expectEqualStrings("\u{e9}\x03\x1b[A\x1bOA\x1b[200~a\nb\x1b[201~", shell.typed.items);
}

test "earlier text is kept, and typing goes back to the end" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 20, 4 });
	defer shell.deinit();
	for (0..50) |n| shell.feed(try std.fmt.allocPrint(a, "row {d}\r\n", .{n}));
	_ = try drawn(&shell, a);
	try say(&shell, a, "{\"scroll\":-10000}");
	const top = try drawn(&shell, a);
	try has(top, "\"row 0\"");
	try has(top, "\"at\":0,\"total\":51");
	try say(&shell, a, "{\"text\":\"x\"}");
	try has(try drawn(&shell, a), "\"row 49\"");
	for (0..12_000) |n| shell.feed(try std.fmt.allocPrint(a, "row {d}\r\n", .{n}));
	try say(&shell, a, "{\"scroll\":-9000}");
	try has(try drawn(&shell, a), "\"row 2997\"");
	try say(&shell, a, "{\"size\":[9999,0]}");
	try std.testing.expectEqualDeep([2]u16{ grid.max_cols, 1 }, shell.size);
}

test "typing waits for the echo and only a few frames go ahead" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 20, 4 });
	defer shell.deinit();
	_ = try drawn(&shell, a);
	try say(&shell, a, "{\"text\":\"x\"}");
	try std.testing.expect(!shell.due());
	var out: Io.Writer.Allocating = .init(a);
	for (0..most_ahead) |_| {
		shell.feed("x");
		try std.testing.expect(shell.due());
		try shell.frame(&out.writer);
	}
	shell.feed("x");
	try std.testing.expect(!shell.due());
	try say(&shell, a, "{\"done\":99}");
	try std.testing.expect(shell.due());
}

fn copy(shell: *Shell, a: Allocator) ![]const u8 {
	var out: Io.Writer.Allocating = .init(a);
	try shell.copied(&out.writer);
	return out.written();
}

test "text is marked by letter, word and line, and copied as it was written" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 10, 4 });
	defer shell.deinit();
	shell.feed("one two\r\nlonger than ten");
	_ = try drawn(&shell, a);
	try std.testing.expectEqualStrings("", try copy(&shell, a));
	try say(&shell, a, "{\"mouse\":{\"do\":\"down\",\"at\":[4,0]}}");
	try std.testing.expectEqualStrings("", try copy(&shell, a));
	try say(&shell, a, "{\"mouse\":{\"do\":\"move\",\"at\":[5,1]}}");
	try std.testing.expectEqualStrings("{\"copied\":\"two\\nlonger\"}\n", try copy(&shell, a));
	try has(try drawn(&shell, a), "[4,6,\"two   \",-1,-1,16]");
	try say(&shell, a, "{\"mouse\":{\"do\":\"move\",\"at\":[0,0]}}");
	try std.testing.expectEqualStrings("{\"copied\":\"one t\"}\n", try copy(&shell, a));
	try say(&shell, a, "{\"mouse\":{\"do\":\"down\",\"at\":[5,0],\"clicks\":2}}");
	try std.testing.expectEqualStrings("{\"copied\":\"two\"}\n", try copy(&shell, a));
	try say(&shell, a, "{\"mouse\":{\"do\":\"down\",\"at\":[1,2],\"clicks\":3}}");
	try std.testing.expectEqualStrings("{\"copied\":\"longer than ten\"}\n", try copy(&shell, a));
	try say(&shell, a, "{\"text\":\"x\"}");
	try std.testing.expectEqualStrings("", try copy(&shell, a));
}

test "a program that asked for the mouse gets it, but not with Shift" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var shell = try Shell.init(a, -1, .{ 10, 4 });
	defer shell.deinit();
	shell.feed("\x1b[?1049h");
	try say(&shell, a, "{\"mouse\":{\"do\":\"wheel\",\"at\":[0,0],\"rows\":-2}}");
	try std.testing.expectEqualStrings("\x1b[A\x1b[A", shell.typed.items);
	shell.typed.clearRetainingCapacity();
	shell.feed("\x1b[?1002h\x1b[?1006h");
	for ([_][]const u8{ "down", "move", "up" }, 0..) |do, x| try say(&shell, a, try std.fmt.allocPrint(a, "{{\"mouse\":{{\"do\":\"{s}\",\"at\":[{d},1]}}}}", .{ do, x + 2 }));
	try say(&shell, a, "{\"mouse\":{\"do\":\"wheel\",\"at\":[0,0],\"rows\":1}}");
	try std.testing.expectEqualStrings("\x1b[<0;3;2M\x1b[<32;4;2M\x1b[<0;5;2m\x1b[<65;1;1M", shell.typed.items);
	try say(&shell, a, "{\"mouse\":{\"do\":\"down\",\"at\":[1,1],\"mods\":1}}");
	try std.testing.expect(shell.marked);
}

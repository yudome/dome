//! The login screen belongs to the greeter's user. After a log out `dome-seat` runs the same
//! worker there, and the one started here only passes its lines on. While one runs, the login
//! screen shows who is connected, and may cut everyone off through its own socket.
const std = @import("std");
const linux = std.os.linux;
const hypr = @import("../../lib/desktop/hypr.zig");
const json = @import("../../lib/text/json.zig");
const exec = @import("../../lib/sys/exec.zig");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");
const seat = @import("seat.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const user = "greeter";
const nameless = "Another computer is connected to this PC remotely";
const most_shown = 8;
const sign_only = "sign";
const workers = [_][]const u8{ "screen", "hands", sign_only };
const ending = " connected to this PC remotely";

pub const Ask = struct {
	what: []const u8,
	with: []const u8,
	sign: []const u8,

	pub fn read(value: json.Value) ?Ask {
		const wanted = json.textAt(value, "show");
		for (workers) |what| if (std.mem.eql(u8, what, wanted)) return .{ .what = what, .with = json.textAt(value, "with"), .sign = plain(json.textAt(value, "sign")) };
		return null;
	}
};

fn plain(text: []const u8) []const u8 {
	if (text.len == 0 or text.len > 200 or !std.unicode.utf8ValidateSlice(text)) return nameless;
	if (!std.mem.endsWith(u8, text, ending)) return nameless;
	for (text) |byte| if (byte < 0x20 or byte == 0x7f) return nameless;
	return text;
}

pub fn uid() ?u32 {
	return (std.c.getpwnam(user) orelse return null).uid;
}

/// The login screen runs from one user's own files, and only that user may see it from afar.
pub fn setUpBy(io: Io, name: []const u8) bool {
	var body: [8192]u8 = undefined;
	return names(Io.Dir.cwd().readFile(io, "/etc/greetd/config.toml", &body) catch return false, name);
}

fn names(config: []const u8, name: []const u8) bool {
	const mark = "QS_GREETER_USER=";
	const at = (std.mem.find(u8, config, mark) orelse return false) + mark.len;
	const rest = config[at..];
	return name.len > 0 and std.mem.eql(u8, name, rest[0 .. std.mem.findAny(u8, rest, " \"\n") orelse rest.len]);
}

/// Who watches the login screen. The sign stands before the first picture is taken and goes after the last.
pub const Watched = struct {
	io: Io,
	dir: []const u8 = "/run/dome",
	mutex: Io.Mutex = .init,
	lines: [most_shown]i32 = @splat(-1),
	barred: bool = false,

	fn enter(self: *Watched, line: i32, words: []const u8) !usize {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.barred) {
			self.barred = false;
			return error.Disconnected;
		}
		const free = std.mem.indexOfScalar(i32, &self.lines, -1) orelse return error.SeatIsBusy;
		var path: [512]u8 = undefined;
		try proc.writeFile(self.io, try std.fmt.bufPrint(&path, "{s}/sign", .{self.dir}), words);
		self.lines[free] = line;
		return free;
	}

	fn leave(self: *Watched, at: usize) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		self.lines[at] = -1;
		if (!std.mem.allEqual(i32, &self.lines, -1)) return;
		var path: [512]u8 = undefined;
		Io.Dir.deleteFileAbsolute(self.io, std.fmt.bufPrint(&path, "{s}/sign", .{self.dir}) catch return) catch {};
	}

	/// Somebody at the login screen pressed Disconnect. The next worker to ask hears it and tells `dome-remote`.
	fn bar(self: *Watched) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (std.mem.allEqual(i32, &self.lines, -1)) return;
		self.barred = true;
		for (self.lines) |line| if (line >= 0) {
			_ = linux.shutdown(line, linux.SHUT.RDWR);
		};
	}

	/// Only the greeter's user may open this socket, and opening it is the whole message.
	pub fn listen(self: *Watched) void {
		const known = std.c.getpwnam(user) orelse return;
		var path: [512]u8 = undefined;
		const at = std.fmt.bufPrintSentinel(&path, "{s}/greet.sock", .{self.dir}, 0) catch return;
		const door = sock.Server.init(at) catch return;
		if (sock.failed(linux.chmod(at, 0o600)) or sock.failed(linux.chown(at, known.uid, known.gid))) return;
		while (true) {
			const fd = door.accept() catch continue;
			_ = linux.close(fd);
			self.bar();
		}
	}
};

/// The newest compositor socket in `runtime` that answers.
fn display(io: Io, runtime: []const u8, buffer: *[32]u8) ?[]const u8 {
	var dir = Io.Dir.cwd().openDir(io, runtime, .{ .iterate = true }) catch return null;
	defer dir.close(io);
	var all = dir.iterate();
	var best: ?[]const u8 = null;
	var newest: i96 = std.math.minInt(i96);
	while (all.next(io) catch null) |entry| {
		if (!std.mem.startsWith(u8, entry.name, "wayland-") or std.mem.endsWith(u8, entry.name, ".lock") or entry.name.len > buffer.len) continue;
		const stat = dir.statFile(io, entry.name, .{}) catch continue;
		if (stat.mtime.nanoseconds < newest) continue;
		var path: [256]u8 = undefined;
		var none: [0]u8 = undefined;
		const line = sock.Connection.connect(std.fmt.bufPrint(&path, "{s}/{s}", .{ runtime, entry.name }) catch continue, &none) catch continue;
		line.close();
		newest = stat.mtime.nanoseconds;
		@memcpy(buffer[0..entry.name.len], entry.name);
		best = buffer[0..entry.name.len];
	}
	return best;
}

/// Runs one worker on the login screen, with `fd` as its input and output, until either side ends.
pub fn show(io: Io, watched: *Watched, ask: Ask, fd: i32) !void {
	if (std.mem.eql(u8, ask.what, sign_only)) {
		const place = try watched.enter(fd, ask.sign);
		defer watched.leave(place);
		try sock.writeAll(fd, "{\"shown\":true}\n");
		var byte: [64]u8 = undefined;
		while (true) {
			const n = linux.read(fd, &byte, byte.len);
			if (sock.failed(n) or n == 0) return;
		}
	}
	const known = std.c.getpwnam(user) orelse return error.NoGreeter;
	var texts: [3][300]u8 = undefined;
	const runtime = try std.fmt.bufPrint(&texts[0], "XDG_RUNTIME_DIR=/run/user/{d}", .{known.uid});
	var name: [32]u8 = undefined;
	const at = try std.fmt.bufPrint(&texts[1], "WAYLAND_DISPLAY={s}", .{display(io, runtime["XDG_RUNTIME_DIR=".len..], &name) orelse return error.NoGreeter});
	var own: [Io.Dir.max_path_bytes]u8 = undefined;
	const search = try std.fmt.allocPrint(std.heap.smp_allocator, "PATH={s}", .{proc.envOr(io, std.heap.smp_allocator, "PATH", "/usr/bin")});
	defer std.heap.smp_allocator.free(search);
	const argv = [_][]const u8{ "setpriv", "--reuid=" ++ user, "--regid=" ++ user, "--init-groups", "--no-new-privs", "env", "-i", search, "HOME=/tmp", runtime, at, proc.selfExe(io, &own), ask.what, ask.with };
	const place = try watched.enter(fd, ask.sign);
	defer watched.leave(place);
	try sock.writeAll(fd, "{\"shown\":true}\n");
	const file: Io.File = .{ .handle = fd, .flags = .{ .nonblocking = false } };
	var child = try std.process.spawn(io, .{ .argv = &argv, .stdin = .{ .file = file }, .stdout = .{ .file = file }, .stderr = .inherit });
	_ = try child.wait(io);
}

/// Whether the login screen's worker did the job. False means that this user's own desktop is there, or none at all.
pub fn stands(io: Io, allocator: Allocator, what: []const u8, args: []const []const u8) !bool {
	if (hypr.request(io, allocator, "version")) |said| {
		allocator.free(said);
		return false;
	} else |_| {}
	var arena: std.heap.ArenaAllocator = .init(allocator);
	defer arena.deinit();
	var ask: Io.Writer.Allocating = .init(arena.allocator());
	try ask.writer.print("{{\"show\":\"{s}\",\"with\":", .{what});
	try json.encodeText(&ask.writer, if (args.len > 0) args[0] else "{}");
	try ask.writer.writeAll(",\"sign\":");
	try json.encodeText(&ask.writer, try sign(io, arena.allocator()));
	try ask.writer.writeByte('}');
	var none: [0]u8 = undefined;
	var line = sock.Connection.connect(seat.socketPath(), &none) catch return false;
	defer line.close();
	return pass(&line, ask.written(), 0, 1) catch |err| {
		if (err == error.Disconnected) {
			const remote = try proc.beside(io, arena.allocator(), "dome-remote");
			_ = try exec.run(io, arena.allocator(), &.{ remote, "stop" });
		}
		return err;
	};
}

/// Keeps the sign on the login screen while `ctx` still wants these words, whatever the other computer uses.
/// Ends with `Disconnected` when somebody there wants everyone gone.
pub fn stand(io: Io, allocator: Allocator, words: []const u8, ctx: *anyopaque, still: *const fn (ctx: *anyopaque, words: []const u8) bool) !void {
	if (hypr.request(io, allocator, "version")) |said| return allocator.free(said) else |_| {}
	var buffer: [64]u8 = undefined;
	var line = try sock.Connection.connect(seat.socketPath(), &buffer);
	defer line.close();
	var ask: Io.Writer.Allocating = .init(allocator);
	defer ask.deinit();
	try ask.writer.writeAll("{\"show\":\"" ++ sign_only ++ "\",\"sign\":");
	try json.encodeText(&ask.writer, words);
	try ask.writer.writeByte('}');
	try line.writeLine(ask.written());
	const said = try line.readLine() orelse return;
	if (std.mem.eql(u8, said, "{\"trouble\":\"Disconnected\"}")) return error.Disconnected;
	if (!std.mem.eql(u8, said, "{\"shown\":true}")) return;
	while (still(ctx, words)) {
		var fds = [_]linux.pollfd{.{ .fd = line.fd, .events = linux.POLL.IN, .revents = 0 }};
		_ = linux.poll(&fds, 1, 500);
		if (fds[0].revents != 0) return;
	}
}

fn sign(io: Io, arena: Allocator) ![]const u8 {
	const now = json.parse(arena, sock.state(io, arena) catch return "") catch return "";
	return json.textAt(json.field(now.value, "remote") orelse return "", "sign");
}

fn pass(line: *sock.Connection, ask: []const u8, in: i32, out: i32) !bool {
	try line.writeLine(ask);
	var said: [64]u8 = undefined;
	var len: usize = 0;
	while (len == 0 or said[len - 1] != '\n') : (len += 1) {
		if (len == said.len) return false;
		const n = linux.read(line.fd, said[len..].ptr, 1);
		if (sock.failed(n) or n == 0) return false;
	}
	if (std.mem.eql(u8, said[0..len], "{\"trouble\":\"Disconnected\"}\n")) return error.Disconnected;
	if (!std.mem.eql(u8, said[0..len], "{\"shown\":true}\n")) return false;
	var fds = [_]linux.pollfd{ .{ .fd = in, .events = linux.POLL.IN, .revents = 0 }, .{ .fd = line.fd, .events = linux.POLL.IN, .revents = 0 } };
	var buffer: [64 << 10]u8 = undefined;
	while (true) {
		_ = linux.poll(&fds, fds.len, -1);
		if (fds[1].revents != 0) {
			const n = linux.read(line.fd, &buffer, buffer.len);
			if (sock.failed(n) or n == 0) return true;
			sock.writeAll(out, buffer[0..n]) catch return true;
		}
		if (fds[0].revents != 0) {
			const n = linux.read(in, &buffer, buffer.len);
			if (sock.failed(n) or n == 0) {
				_ = linux.shutdown(line.fd, linux.SHUT.WR);
				fds[0].fd = -1;
			} else sock.writeAll(line.fd, buffer[0..n]) catch return true;
		}
	}
}

test "the login screen belongs to the user its settings name" {
	const config = "command = \"sh -c 'exec env QS_GREETER_USER=user start-hyprland'\"\n";
	try std.testing.expect(names(config, "user"));
	for ([_][]const u8{ "", "use", "user2", "root" }) |other| try std.testing.expect(!names(config, other));
	try std.testing.expect(!names("command = \"agreety\"", "user"));
	try std.testing.expectEqualStrings(nameless, plain("Updating"));
	try std.testing.expectEqualStrings("\"desk\" is connected to this PC remotely", plain("\"desk\" is connected to this PC remotely"));
}

test "only the two workers can be asked for" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const ask = Ask.read((try json.parse(a, "{\"show\":\"screen\",\"with\":\"{\\\"fps\\\":60}\"}")).value).?;
	try std.testing.expectEqualStrings("screen", ask.what);
	try std.testing.expectEqualStrings("{\"fps\":60}", ask.with);
	try std.testing.expectEqualStrings(nameless, ask.sign);
	try std.testing.expectEqualStrings(nameless, plain("a\nb"));
	for ([_][]const u8{ "{\"show\":\"shell\"}", "{\"show\":\"screen \"}", "{\"show\":[\"screen\"]}", "{\"hold\":true}", "{}" }) |other| try std.testing.expect(Ask.read((try json.parse(a, other)).value) == null);
}

test "the sign stays until the last one leaves, and Disconnect ends all and is told once" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	const dir = try tmp.dir.realPathFileAlloc(io, ".", std.testing.allocator);
	defer std.testing.allocator.free(dir);
	var watched: Watched = .{ .io = io, .dir = dir };
	var pair: [2]i32 = undefined;
	try std.testing.expect(!sock.failed(linux.socketpair(linux.AF.UNIX, linux.SOCK.STREAM, 0, &pair)));
	defer for (pair) |fd| {
		_ = linux.close(fd);
	};
	watched.bar();
	const one = try watched.enter(pair[0], "laptop is connected");
	const two = try watched.enter(pair[0], "laptop is connected");
	watched.leave(one);
	const said = try tmp.dir.readFileAlloc(io, "sign", std.testing.allocator, .limited(100));
	defer std.testing.allocator.free(said);
	try std.testing.expectEqualStrings("laptop is connected", said);
	watched.bar();
	var byte: [1]u8 = undefined;
	try std.testing.expectEqual(@as(usize, 0), linux.read(pair[1], &byte, 1));
	watched.leave(two);
	try std.testing.expectError(error.FileNotFound, tmp.dir.access(io, "sign", .{}));
	try std.testing.expectError(error.Disconnected, watched.enter(pair[0], ""));
	watched.leave(try watched.enter(pair[0], ""));
}

test "lines go both ways, and the end of the input ends the worker" {
	var pair: [2]i32 = undefined;
	var in: [2]i32 = undefined;
	var out: [2]i32 = undefined;
	try std.testing.expect(!sock.failed(linux.socketpair(linux.AF.UNIX, linux.SOCK.STREAM, 0, &pair)));
	try std.testing.expect(!sock.failed(linux.pipe2(&in, .{})) and !sock.failed(linux.pipe2(&out, .{})));
	const worker = struct {
		fn run(fd: i32) void {
			var buffer: [256]u8 = undefined;
			var line: sock.Connection = .{ .fd = fd, .buffer = &buffer };
			defer line.close();
			_ = line.readLine() catch return;
			sock.writeAll(fd, "{\"shown\":true}\nfirst\n") catch return;
			while (line.readLine() catch null) |heard| line.writeLine(heard) catch return;
			line.writeLine("bye") catch return;
		}
	};
	const thread = try std.Thread.spawn(.{}, worker.run, .{pair[1]});
	try sock.writeAll(in[1], "key\n");
	_ = linux.close(in[1]);
	var none: [0]u8 = undefined;
	var line: sock.Connection = .{ .fd = pair[0], .buffer = &none };
	try std.testing.expect(try pass(&line, "{\"show\":\"hands\"}", in[0], out[1]));
	thread.join();
	var got: [64]u8 = undefined;
	const n = linux.read(out[0], &got, got.len);
	try std.testing.expectEqualStrings("first\nkey\nbye\n", got[0..n]);
	for ([_]i32{ pair[0], in[0], out[0], out[1] }) |fd| _ = linux.close(fd);
}

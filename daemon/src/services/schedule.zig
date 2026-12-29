const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const json = @import("../lib/text/json.zig");
const fmt = @import("../lib/text/fmt.zig");
const localtime = @import("../lib/text/localtime.zig");
const persist = @import("persist.zig");
const looper = @import("loop.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const minute_ms = 60_000;
const day_ms = 86_400_000;
const all_days: u7 = 127;
const day_names = [_][]const u8{ "mon", "tue", "wed", "thu", "fri", "sat", "sun" };
pub const max_jobs = 50;
pub const min_every = 5;
const max_minutes = 366 * 24 * 60;
const max_text = 4000;

pub const When = struct {
	at: u16 = 0,
	days: u7 = all_days,
	every: u32 = 0,
	once: bool = false,

	fn next(self: When, now: i64) i64 {
		if (self.every > 0) return now + @as(i64, self.every) * minute_ms;
		const today = @divFloor(now + localtime.offsetAt(now), day_ms);
		var day = today;
		while (day <= today + 8) : (day += 1) {
			if (self.days >> weekday(day) & 1 == 0) continue;
			const due = moment(day, self.at);
			if (due > now) return due;
		}
		return now + day_ms;
	}

	fn say(self: When, arena: Allocator, due: i64) ![]const u8 {
		const at = try localtime.strftime(arena, due, localtime.offsetAt(due), "%Y-%m-%d %H:%M");
		if (self.once) return std.fmt.allocPrint(arena, "once, {s}", .{at});
		if (self.every > 0) return std.fmt.allocPrint(arena, "every {d} minutes, next {s}", .{ self.every, at });
		var names: std.ArrayList(u8) = .empty;
		if (self.days == all_days) try names.appendSlice(arena, "day") else for (day_names, 0..) |name, i| {
			if (self.days >> @intCast(i) & 1 == 1) try names.print(arena, "{s}{s}", .{ if (names.items.len > 0) ", " else "", name });
		}
		return std.fmt.allocPrint(arena, "every {s} at {d:0>2}:{d:0>2}, next {s}", .{ names.items, self.at / 60, self.at % 60, at });
	}
};

pub const Job = struct { id: u64, text: []const u8, when: When, next: i64 };
pub const Row = struct { id: u64, title: []const u8, text: []const u8 = "", note: []const u8 };
pub const Fire = struct { ctx: *anyopaque, run: *const fn (ctx: *anyopaque, id: u64, text: []const u8) anyerror!void };

fn weekday(day: i64) u3 {
	return @intCast(@mod(day + 3, 7));
}

fn moment(day: i64, minutes: u16) i64 {
	const local = day * day_ms + @as(i64, minutes) * minute_ms;
	const guess = local - localtime.offsetAt(local);
	return local - localtime.offsetAt(guess);
}

fn clock(text: []const u8) !u16 {
	const colon = std.mem.indexOfScalar(u8, text, ':') orelse return error.BadTime;
	const hour = std.fmt.parseInt(u16, text[0..colon], 10) catch return error.BadTime;
	const minute = std.fmt.parseInt(u16, text[colon + 1 ..], 10) catch return error.BadTime;
	if (hour > 23 or minute > 59) return error.BadTime;
	return hour * 60 + minute;
}

fn date(text: []const u8) !i64 {
	if (text.len != 10 or text[4] != '-' or text[7] != '-') return error.BadDate;
	const year = std.fmt.parseInt(i64, text[0..4], 10) catch return error.BadDate;
	const month = std.fmt.parseInt(u4, text[5..7], 10) catch return error.BadDate;
	const day = std.fmt.parseInt(i64, text[8..10], 10) catch return error.BadDate;
	if (year < 2000 or month < 1 or month > 12 or day < 1) return error.BadDate;
	if (day > std.time.epoch.getDaysInMonth(@intCast(year), @enumFromInt(month))) return error.BadDate;
	const y = if (month <= 2) year - 1 else year;
	const m: i64 = @mod(@as(i64, month) + 9, 12);
	return y * 365 + @divFloor(y, 4) - @divFloor(y, 100) + @divFloor(y, 400) + @divFloor(m * 153 + 2, 5) + day - 1 - 719468;
}

fn week(text: []const u8) !u7 {
	var out: u7 = 0;
	var names = std.mem.tokenizeAny(u8, text, ", ");
	names: while (names.next()) |name| {
		if (name.len >= 3) for (day_names, 0..) |known, i| if (std.ascii.eqlIgnoreCase(known, name[0..3])) {
			out |= @as(u7, 1) << @intCast(i);
			continue :names;
		};
		return error.BadDay;
	}
	return if (out == 0) all_days else out;
}

pub fn read(args: json.Value, now: i64) !Job {
	const text = std.mem.trim(u8, json.textAt(args, "text"), " \t\r\n");
	if (text.len == 0) return error.NoText;
	if (text.len > max_text) return error.TooLong;
	const at = json.textAt(args, "at");
	const on = json.textAt(args, "date");
	const every = json.integer(json.field(args, "every"));
	const in = json.integer(json.field(args, "in"));
	if (@as(u8, @intFromBool(at.len > 0)) + @intFromBool(every != 0) + @intFromBool(in != 0) != 1) return error.OneTime;
	if (at.len == 0 and (on.len > 0 or json.textAt(args, "days").len > 0)) return error.NoTime;
	var job: Job = .{ .id = 0, .text = text, .when = .{}, .next = 0 };
	if (every != 0) {
		if (every < min_every or every > max_minutes) return error.BadEvery;
		job.when.every = @intCast(every);
	} else if (in != 0) {
		if (in < 1 or in > max_minutes) return error.BadIn;
		job.when.once = true;
		job.next = now + in * minute_ms;
		return job;
	} else {
		job.when.at = try clock(at);
		job.when.days = try week(json.textAt(args, "days"));
		if (on.len > 0) {
			job.when.once = true;
			job.next = moment(try date(on), job.when.at);
			return if (job.next > now) job else error.Past;
		}
	}
	job.next = job.when.next(now);
	return job;
}

pub const Schedule = struct {
	allocator: Allocator,
	io: Io,
	path: []const u8,
	fire: Fire,
	mutex: Io.Mutex = .init,
	jobs: std.ArrayList(Job) = .empty,
	last: u64 = 0,
	loop: looper.Loop = .{ .interval_ms = 30_000 },

	const Kept = struct { last: u64 = 0, jobs: []const Job = &.{} };

	pub fn load(self: *Schedule) !void {
		const file = persist.load(self.io, self.allocator, self.path);
		defer file.deinit(self.allocator);
		if (file.body.len == 0) return;
		const kept = try std.json.parseFromSlice(Kept, self.allocator, file.body, .{ .ignore_unknown_fields = true });
		defer kept.deinit();
		self.last = kept.value.last;
		for (kept.value.jobs) |job| {
			try self.jobs.ensureUnusedCapacity(self.allocator, 1);
			var own = job;
			own.text = try self.allocator.dupe(u8, job.text);
			self.jobs.appendAssumeCapacity(own);
			self.last = @max(self.last, job.id);
		}
	}

	pub fn deinit(self: *Schedule) void {
		for (self.jobs.items) |job| self.allocator.free(job.text);
		self.jobs.deinit(self.allocator);
	}

	pub fn start(self: *Schedule) !void {
		const thread = try std.Thread.spawn(.{}, work, .{self});
		thread.detach();
	}

	fn work(self: *Schedule) void {
		self.loop.run(Schedule, self, step);
	}

	pub fn row(arena: Allocator, job: Job) !Row {
		return .{ .id = job.id, .title = try arena.dupe(u8, job.text), .note = try job.when.say(arena, job.next) };
	}

	pub fn rows(self: *Schedule, arena: Allocator, query: []const u8) ![]Row {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		var out: std.ArrayList(Row) = .empty;
		const words = std.mem.trim(u8, query, " ");
		for (self.jobs.items) |job| if (words.len == 0 or std.ascii.findIgnoreCase(job.text, words) != null) try out.append(arena, try row(arena, job));
		return out.items;
	}

	pub fn add(self: *Schedule, job: Job) !Job {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.jobs.items.len >= max_jobs) return error.TooManyJobs;
		try self.jobs.ensureUnusedCapacity(self.allocator, 1);
		var own = job;
		own.id = self.last + 1;
		own.text = try self.allocator.dupe(u8, job.text);
		self.jobs.appendAssumeCapacity(own);
		self.last += 1;
		self.save() catch |err| {
			self.allocator.free(self.jobs.pop().?.text);
			return err;
		};
		self.loop.wake();
		return own;
	}

	pub fn drop(self: *Schedule, id: u64) !void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const at = self.find(id) orelse return error.NoSuchJob;
		const gone = self.jobs.orderedRemove(at);
		self.save() catch |err| {
			self.jobs.insertAssumeCapacity(at, gone);
			return err;
		};
		self.allocator.free(gone.text);
	}

	fn find(self: *Schedule, id: u64) ?usize {
		for (self.jobs.items, 0..) |job, at| if (job.id == id) return at;
		return null;
	}

	fn save(self: *Schedule) !void {
		const body = try std.fmt.allocPrint(self.allocator, "{f}\n", .{std.json.fmt(Kept{ .last = self.last, .jobs = self.jobs.items }, .{})});
		defer self.allocator.free(body);
		_ = try persist.save(self.io, self.allocator, self.path, body);
	}

	fn step(self: *Schedule) looper.Next {
		return .{ .after = self.tick(fmt.nowMs(self.io)) };
	}

	fn tick(self: *Schedule, now: i64) u64 {
		var tried: u64 = 0;
		while (self.due(now, tried)) |job| {
			tried = job.id;
			defer self.allocator.free(job.text);
			self.advance(job, now) catch |err| {
				std.debug.print("schedule: {d}: {s}\n", .{ job.id, @errorName(err) });
				continue;
			};
			self.fire.run(self.fire.ctx, job.id, job.text) catch |err| {
				std.debug.print("schedule: {d}: {s}\n", .{ job.id, @errorName(err) });
				self.again(job);
			};
		}
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		var wait: i64 = if (self.jobs.items.len == 0) 600_000 else 30_000;
		for (self.jobs.items) |job| if (job.next > now) {
			wait = @min(wait, job.next - now);
		};
		return @intCast(@max(wait, 100));
	}

	fn due(self: *Schedule, now: i64, after: u64) ?Job {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		for (self.jobs.items) |job| if (job.id > after and job.next <= now) {
			var own = job;
			own.text = self.allocator.dupe(u8, job.text) catch return null;
			return own;
		};
		return null;
	}

	fn advance(self: *Schedule, job: Job, now: i64) !void {
		if (job.when.once) return self.drop(job.id);
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const at = self.find(job.id) orelse return error.NoSuchJob;
		self.jobs.items[at].next = job.when.next(now);
		errdefer self.jobs.items[at].next = job.next;
		try self.save();
	}

	fn again(self: *Schedule, job: Job) void {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		if (self.find(job.id)) |at| {
			self.jobs.items[at].next = job.next;
		} else {
			self.jobs.ensureUnusedCapacity(self.allocator, 1) catch return;
			var own = job;
			own.text = self.allocator.dupe(u8, job.text) catch return;
			self.jobs.appendAssumeCapacity(own);
		}
		self.save() catch |err| std.debug.print("schedule: {s}\n", .{@errorName(err)});
	}
};

fn parsed(arena: Allocator, body: []const u8, now: i64) !Job {
	return read((try json.parse(arena, body)).value, now);
}

test "times are read, wrong ones are refused" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const now = moment(try date("2026-12-24"), 10 * 60);
	try std.testing.expectEqual(moment(try date("2026-12-25"), 9 * 60), (try parsed(a, "{\"text\":\"x\",\"at\":\"09:00\"}", now)).next);
	try std.testing.expectEqual(moment(try date("2026-12-24"), 18 * 60 + 30), (try parsed(a, "{\"text\":\"x\",\"at\":\"18:30\"}", now)).next);
	try std.testing.expectEqual(moment(try date("2026-12-28"), 9 * 60), (try parsed(a, "{\"text\":\"x\",\"at\":\"9:00\",\"days\":\"Monday, wed\"}", now)).next);
	try std.testing.expectEqual(moment(try date("2028-02-29"), 60), (try parsed(a, "{\"text\":\"x\",\"at\":\"01:00\",\"date\":\"2028-02-29\"}", now)).next);
	try std.testing.expectEqual(now + 10 * minute_ms, (try parsed(a, "{\"text\":\"x\",\"in\":10}", now)).next);
	for ([_]struct { []const u8, anyerror }{
		.{ "{\"text\":\" \",\"in\":5}", error.NoText },
		.{ "{\"text\":\"x\"}", error.OneTime },
		.{ "{\"text\":\"x\",\"at\":\"9:00\",\"every\":10}", error.OneTime },
		.{ "{\"text\":\"x\",\"every\":1}", error.BadEvery },
		.{ "{\"text\":\"x\",\"in\":-1}", error.BadIn },
		.{ "{\"text\":\"x\",\"at\":\"24:00\"}", error.BadTime },
		.{ "{\"text\":\"x\",\"at\":\"9:00\",\"days\":\"someday\"}", error.BadDay },
		.{ "{\"text\":\"x\",\"at\":\"9:00\",\"date\":\"2027-02-29\"}", error.BadDate },
		.{ "{\"text\":\"x\",\"at\":\"9:00\",\"date\":\"2026-12-24\"}", error.Past },
		.{ "{\"text\":\"x\",\"in\":5,\"days\":\"mon\"}", error.NoTime },
	}) |case| try std.testing.expectError(case[1], parsed(a, case[0], now));
}

const Heard = struct {
	ids: [8]u64 = undefined,
	len: usize = 0,
	deaf: bool = false,

	fn run(ctx: *anyopaque, id: u64, _: []const u8) anyerror!void {
		const self: *Heard = @ptrCast(@alignCast(ctx));
		if (self.deaf) return error.NotConnected;
		self.ids[self.len] = id;
		self.len += 1;
	}
};

test "a late job runs once, a failed start is tried again, and the list survives a restart" {
	const io = std.testing.io;
	var tmp = std.testing.tmpDir(.{});
	defer tmp.cleanup();
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const path = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}/jobs.json", .{tmp.sub_path});
	var heard: Heard = .{};
	var book: Schedule = .{ .allocator = std.testing.allocator, .io = io, .path = path, .fire = .{ .ctx = &heard, .run = Heard.run } };
	defer book.deinit();
	const now = moment(try date("2026-12-24"), 600);
	_ = try book.add(try parsed(a, "{\"text\":\"sort \\\"it\\\"\",\"every\":10}", now));
	_ = try book.add(try parsed(a, "{\"text\":\"once\",\"in\":1}", now));
	try std.testing.expectEqual(@as(u64, 30_000), book.tick(now));
	try std.testing.expectEqual(@as(usize, 0), heard.len);

	heard.deaf = true;
	_ = book.tick(now + 60 * minute_ms);
	heard.deaf = false;
	_ = book.tick(now + 60 * minute_ms);
	_ = book.tick(now + 60 * minute_ms);
	sortmod.stable(u64, heard.ids[0..heard.len], {}, std.sort.asc(u64));
	try std.testing.expectEqualSlices(u64, &.{ 1, 2 }, heard.ids[0..heard.len]);

	var later: Schedule = .{ .allocator = std.testing.allocator, .io = io, .path = path, .fire = book.fire };
	defer later.deinit();
	try later.load();
	const left = try later.rows(a, "");
	try std.testing.expectEqual(@as(usize, 1), left.len);
	try std.testing.expectEqualStrings("sort \"it\"", left[0].title);
	try std.testing.expect(std.mem.startsWith(u8, left[0].note, "every 10 minutes, next 2026-12-24 "));
	try std.testing.expectEqual(@as(u64, 3), (try later.add(try parsed(a, "{\"text\":\"new\",\"at\":\"07:05\",\"days\":\"sat sun\"}", now))).id);
	try later.drop(1);
	try std.testing.expectError(error.NoSuchJob, later.drop(1));
	try std.testing.expect(std.mem.startsWith(u8, (try later.rows(a, "NEW"))[0].note, "every sat, sun at 07:05, next 2026-12-26 07:05"));
}

const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const actions = @import("actions.zig");
const exec = @import("../lib/sys/exec.zig");
const fmt = @import("../lib/text/fmt.zig");
const guardmod = @import("../lib/fs/guard.zig");
const localtime = @import("../lib/text/localtime.zig");
const mimemod = @import("../lib/text/mime.zig");
const places = @import("../lib/fs/places.zig");
const proc = @import("../lib/sys/proc.zig");
const paths = @import("../lib/sys/paths.zig");
const spotmod = @import("../lib/fs/spot.zig");
const storemod = @import("store.zig");
const trashmod = @import("../lib/fs/trash.zig");
const terms = @import("../lib/text/terms.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Identity = spotmod.Identity;
const Spot = spotmod.Spot;

const max_items = 2000;
const max_plans = 16;
const plan_ms = 5 * 60_000;
const many = 20;
const max_edit = 8 * 1024 * 1024;

extern "c" fn fnmatch(pattern: [*:0]const u8, string: [*:0]const u8, flags: c_int) c_int;
const match_flags = 4 | 16;

pub const Action = enum { move, copy, rename, duplicate, folder, file, merge, edit, trash, delete, restore, archive, extract, organize };
pub const By = enum { kind, extension, month, project };
pub const Rule = struct { match: []const u8, to: []const u8 };

pub const Request = struct {
	action: Action,
	paths: []const []const u8 = &.{},
	to: []const u8 = "",
	name: []const u8 = "",
	text: []const u8 = "",
	find: []const u8 = "",
	by: ?By = null,
	rules: []const Rule = &.{},
	except: []const []const u8 = &.{},
};

const Op = enum { moved, copied, made, wrote, edited, trashed, deleted, restored, archived, extracted };

const Change = struct {
	op: Op,
	from: []const u8 = "",
	to: []const u8,
	dev: u64 = 0,
	ino: u64 = 0,
	born_ns: i64 = 0,
};

const Step = struct {
	change: Change,
	seen: Identity = .{},
	slot: ?trashmod.Slot = null,
	text: []const u8 = "",
	find: []const u8 = "",
	sources: []const []const u8 = &.{},
};

pub const Note = struct { path: []const u8, why: []const u8 };

pub const Plan = struct {
	id: u64,
	arena: std.heap.ArenaAllocator,
	action: Action,
	made_ms: i64,
	risky: bool = false,
	steps: std.ArrayList(Step) = .empty,
	skipped: std.ArrayList(Note) = .empty,

	fn free(self: *Plan) void {
		const allocator = self.arena.child_allocator;
		self.arena.deinit();
		allocator.destroy(self);
	}
};

pub const Outcome = struct { undo: u64 = 0, done: usize = 0, left: usize = 0, failed: []const Note = &.{} };

const Journal = struct { state: []const u8, task: []const u8 = "", items: []const Change };

pub const Files = struct {
	allocator: Allocator,
	io: Io,
	home: []const u8,
	store: ?*storemod.Store,
	private: []const []const u8,
	trash: []const u8,
	mutex: Io.Mutex = .init,
	plans: std.ArrayList(*Plan) = .empty,
	next_plan: u64,
	mime: mimemod.Mime,

	pub fn init(allocator: Allocator, io: Io, home: []const u8, store: ?*storemod.Store, private: []const []const u8, trash: []const u8) Files {
		return .{ .allocator = allocator, .io = io, .home = home, .store = store, .private = private, .trash = trash, .next_plan = @intCast(fmt.nowMs(io)), .mime = .init(allocator, io) };
	}

	pub fn deinit(self: *Files) void {
		for (self.plans.items) |item| item.free();
		self.plans.deinit(self.allocator);
		self.mime.arena.deinit();
	}

	pub fn resolve(self: *Files, arena: Allocator, text: []const u8) ![]const u8 {
		const raw = try places.resolve(arena, places.load(self.io, arena), self.home, text);
		return guardmod.clean(raw, try arena.alloc(u8, raw.len + 1));
	}

	pub fn hidden(self: *const Files, path: []const u8) bool {
		for (self.private) |entry| if (guardmod.hasPrefix(path, entry)) return true;
		return false;
	}

	pub fn plan(self: *Files, request: Request, arena: Allocator) !*const Plan {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const made = try self.allocator.create(Plan);
		made.* = .{ .id = self.next_plan, .arena = .init(self.allocator), .action = request.action, .made_ms = fmt.nowMs(self.io) };
		errdefer made.free();
		var mounts = try guardmod.Guard.init(self.allocator, self.io, self.private);
		defer mounts.deinit(self.allocator);
		var builder: Builder = .{ .files = self, .plan = made, .mounts = &mounts, .arena = made.arena.allocator(), .scratch = arena };
		try builder.build(request);
		if (request.action == .delete or request.action == .edit or request.action == .trash and made.steps.items.len > many) made.risky = true;
		if (self.plans.items.len == max_plans) self.plans.orderedRemove(0).free();
		try self.plans.append(self.allocator, made);
		self.next_plan += 1;
		return made;
	}

	fn take(self: *Files, id: u64) !*Plan {
		for (self.plans.items, 0..) |candidate, index| {
			if (candidate.id != id) continue;
			_ = self.plans.orderedRemove(index);
			if (fmt.nowMs(self.io) - candidate.made_ms > plan_ms) {
				candidate.free();
				return error.PlanExpired;
			}
			return candidate;
		}
		return error.NoPlan;
	}

	pub fn apply(self: *Files, id: u64, accepted_risk: bool, arena: Allocator) !Outcome {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const chosen = try self.take(id);
		defer chosen.free();
		if (chosen.risky and !accepted_risk) return error.NeedsConfirm;
		const store = self.store orelse return error.MemoryUnavailable;
		if (chosen.steps.items.len == 0) return .{};

		const changes = try arena.alloc(Change, chosen.steps.items.len);
		for (chosen.steps.items, changes) |step, *change| change.* = step.change;
		const record = try self.write(store, arena, 0, chosen.action, asker(), if (chosen.action == .delete) "deleting" else "running", changes);

		var done: std.ArrayList(Change) = .empty;
		var failed: std.ArrayList(Note) = .empty;
		var left: usize = 0;
		for (chosen.steps.items, 0..) |step, index| {
			if (actions.stopped()) {
				left = chosen.steps.items.len - index;
				break;
			}
			var temp: std.heap.ArenaAllocator = .init(self.allocator);
			defer temp.deinit();
			const change = self.run(step, temp.allocator()) catch |err| {
				try failed.append(arena, .{ .path = try arena.dupe(u8, if (step.change.from.len > 0) step.change.from else step.change.to), .why = @errorName(err) });
				if (err == error.NoSpaceLeft or err == error.InputOutput) break;
				continue;
			};
			try done.append(arena, change);
		}
		_ = try self.write(store, arena, record, chosen.action, asker(), if (done.items.len == 0) "failed" else if (chosen.action == .delete) "deleted" else "done", done.items);
		return .{ .undo = if (done.items.len > 0 and chosen.action != .delete) record else 0, .done = done.items.len, .left = left, .failed = failed.items };
	}

	fn run(self: *Files, step: Step, arena: Allocator) !Change {
		var change = step.change;
		if (change.op == .restored) {
			try trashmod.restore(self.io, arena, change.from, change.to);
			return change;
		}
		if (change.op == .trashed) {
			const from = try self.checked(arena, step);
			defer from.close(self.io);
			try trashmod.put(self.io, arena, from, step.slot.?);
			return change;
		}
		if (change.op == .deleted) {
			const from = try self.checked(arena, step);
			defer from.close(self.io);
			try from.dir.deleteTree(self.io, from.name);
			try trashmod.forget(self.io, arena, from.path);
			return change;
		}
		if (change.op == .edited) return self.edit(step, arena);
		const to = try Spot.exact(arena, change.to);
		defer to.close(self.io);
		switch (change.op) {
			.made => to.dir.createDir(self.io, to.name, .default_dir) catch |err| return if (err == error.PathAlreadyExists) error.AlreadyExists else err,
			.wrote => {
				var file = to.dir.createFile(self.io, to.name, .{ .exclusive = true }) catch |err| return if (err == error.PathAlreadyExists) error.AlreadyExists else err;
				defer file.close(self.io);
				try file.writeStreamingAll(self.io, step.text);
			},
			.moved => {
				const from = try self.checked(arena, step);
				defer from.close(self.io);
				from.moveTo(to) catch |err| {
					if (err != error.CrossDevice or step.seen.kind != .file) return err;
					try from.copyTo(self.io, to);
					if (!(try from.identity()).same(step.seen)) return error.TargetChanged;
					try from.dir.deleteFile(self.io, from.name);
				};
			},
			.copied => {
				const from = try self.checked(arena, step);
				defer from.close(self.io);
				try from.copyTo(self.io, to);
			},
			.archived => {
				if (to.identity()) |_| return error.AlreadyExists else |err| if (err != error.NotFound) return err;
				var argv: std.ArrayList([]const u8) = .empty;
				try argv.appendSlice(arena, &.{ "tar", "--create", "--auto-compress", "--file", change.to });
				for (step.sources) |source| try argv.appendSlice(arena, &.{ "--directory", std.fs.path.dirname(source).?, try std.fmt.allocPrint(arena, "./{s}", .{std.fs.path.basename(source)}) });
				try self.tar(arena, argv.items);
			},
			.extracted => {
				const from = try self.checked(arena, step);
				defer from.close(self.io);
				to.dir.createDir(self.io, to.name, .default_dir) catch |err| return if (err == error.PathAlreadyExists) error.AlreadyExists else err;
				try self.tar(arena, &.{ "tar", "--extract", "--no-same-owner", "--no-same-permissions", "--keep-old-files", "--file", change.from, "--directory", change.to });
			},
			.edited, .trashed, .deleted, .restored => unreachable,
		}
		const now = try to.identity();
		change.dev = now.dev;
		change.ino = now.ino;
		change.born_ns = now.born_ns;
		return change;
	}

	fn edit(self: *Files, step: Step, arena: Allocator) !Change {
		var change = step.change;
		const at = try self.checked(arena, step);
		defer at.close(self.io);
		const body = try proc.readFileLimit(self.io, arena, at.path, max_edit);
		const fresh = try Spot.exact(arena, try std.fmt.allocPrint(arena, "{s}/.{s}", .{ std.fs.path.dirname(at.path).?, try self.tag(arena, 0) }));
		defer fresh.close(self.io);
		try at.copyTo(self.io, fresh);
		errdefer fresh.dir.deleteFile(self.io, fresh.name) catch {};
		{
			var file = try fresh.dir.createFile(self.io, fresh.name, .{});
			defer file.close(self.io);
			try file.writeStreamingAll(self.io, try std.mem.replaceOwned(u8, arena, body, step.find, step.text));
			try file.sync(self.io);
		}
		const now = try fresh.identity();
		if (!(try at.identity()).same(step.seen)) return error.TargetChanged;
		try fresh.swap(at);
		trashmod.put(self.io, arena, .{ .dir = fresh.dir, .name = fresh.name, .path = at.path }, step.slot.?) catch |err| {
			try fresh.swap(at);
			return err;
		};
		change.dev = now.dev;
		change.ino = now.ino;
		change.born_ns = now.born_ns;
		return change;
	}

	fn tar(self: *Files, arena: Allocator, argv: []const []const u8) !void {
		const result = try exec.run(self.io, arena, argv);
		if (result.code != 0) return error.ArchiveFailed;
	}

	fn checked(self: *Files, arena: Allocator, step: Step) !Spot {
		const from = try Spot.exact(arena, step.change.from);
		errdefer from.close(self.io);
		if (!(try from.identity()).same(step.seen)) return error.TargetChanged;
		return from;
	}

	pub fn undo(self: *Files, wanted: u64, arena: Allocator) !Outcome {
		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);
		const store = self.store orelse return error.MemoryUnavailable;
		const view = store.view();
		defer view.release();
		if (wanted != 0) {
			const record = try view.get(wanted) orelse return error.NothingToUndo;
			if (record.kind != .action or !std.mem.eql(u8, record.app, "files")) return error.NothingToUndo;
			return self.takeBack(store, record, try read(arena, record), arena);
		}
		const mine = asker();
		var task: []const u8 = "";
		var other = false;
		var total: Outcome = .{};
		var failed: std.ArrayList(Note) = .empty;
		for (try view.timeline(arena, .{ .kinds = .initOne(.action), .app = "files", .limit = storemod.max_results })) |record| {
			if (!std.mem.eql(u8, record.app, "files")) continue;
			const journal = try read(arena, record);
			if (!std.mem.eql(u8, journal.state, "done") and !std.mem.eql(u8, journal.state, "running")) continue;
			if (mine.len == 0) return self.takeBack(store, record, journal, arena);
			if (journal.task.len == 0) {
				other = true;
				continue;
			}
			if (task.len == 0) task = journal.task;
			if (!std.mem.eql(u8, task, journal.task)) continue;
			const one = try self.takeBack(store, record, journal, arena);
			total.undo = one.undo;
			total.done += one.done;
			total.left += one.left;
			try failed.appendSlice(arena, one.failed);
			if (one.left > 0) break;
		}
		if (task.len == 0) return if (other) error.NotFromLupa else error.NothingToUndo;
		total.failed = failed.items;
		return total;
	}

	fn takeBack(self: *Files, store: *storemod.Store, record: storemod.Record, journal: Journal, arena: Allocator) !Outcome {
		if (journal.items.len == 0) return error.NothingToUndo;
		var left: std.ArrayList(Change) = .empty;
		var failed: std.ArrayList(Note) = .empty;
		var done: usize = 0;
		var kept: usize = 0;
		var at = journal.items.len;
		while (at > 0) {
			at -= 1;
			const change = journal.items[at];
			if (kept > 0 or actions.stopped()) {
				try left.insert(arena, 0, change);
				kept += 1;
				continue;
			}
			var temp: std.heap.ArenaAllocator = .init(self.allocator);
			defer temp.deinit();
			self.reverse(change, temp.allocator()) catch |err| {
				try left.insert(arena, 0, change);
				try failed.append(arena, .{ .path = change.to, .why = @errorName(err) });
				continue;
			};
			done += 1;
		}
		const action = std.meta.stringToEnum(Action, record.title) orelse return error.NothingToUndo;
		_ = try self.write(store, arena, record.id, action, journal.task, if (kept > 0) "done" else if (left.items.len == 0 or done == 0) "undone" else "partly undone", left.items);
		return .{ .undo = record.id, .done = done, .left = kept, .failed = failed.items };
	}

	fn emptied(self: *Files, arena: Allocator, path: []const u8) !bool {
		const store = self.store orelse return false;
		const view = store.view();
		defer view.release();
		for (try view.timeline(arena, .{ .kinds = .initOne(.action), .app = "files", .limit = storemod.max_results })) |record| {
			if (!std.mem.eql(u8, record.app, "files")) continue;
			for ((try read(arena, record)).items) |change| {
				if (change.op != .copied and change.from.len > 0 and guardmod.hasPrefix(path, change.from)) return true;
			}
		}
		return false;
	}

	fn reverse(self: *Files, change: Change, arena: Allocator) !void {
		if (change.op == .deleted) return error.NothingToUndo;
		if (change.op == .trashed) {
			const file = try Spot.exact(arena, change.to);
			defer file.close(self.io);
			try sameNode(try file.identity(), change);
			return trashmod.restore(self.io, arena, change.to, change.from);
		}
		if (change.op == .edited) {
			const at = try Spot.exact(arena, change.from);
			defer at.close(self.io);
			try sameNode(try at.identity(), change);
			const old = try Spot.exact(arena, change.to);
			defer old.close(self.io);
			return old.swap(at);
		}
		const now = try Spot.exact(arena, change.to);
		defer now.close(self.io);
		const seen = try now.identity();
		switch (change.op) {
			.made => return now.dir.deleteDir(self.io, now.name) catch |err| if (err == error.DirNotEmpty) error.FolderNotEmpty else err,
			.moved => {
				try sameNode(seen, change);
				const back = try Spot.exact(arena, change.from);
				defer back.close(self.io);
				now.moveTo(back) catch |err| {
					if (err != error.CrossDevice or seen.kind != .file) return err;
					try now.copyTo(self.io, back);
					try now.dir.deleteFile(self.io, now.name);
				};
			},
			.copied, .wrote, .archived, .extracted, .restored => {
				if (change.op != .restored) try sameNode(seen, change);
				var mounts = try guardmod.Guard.init(self.allocator, self.io, &.{});
				defer mounts.deinit(self.allocator);
				try trashmod.put(self.io, arena, now, try trashmod.plan(self.io, arena, &mounts, self.trash, now.path, seen.dev, try self.tag(arena, 0)));
			},
			.edited, .trashed, .deleted => unreachable,
		}
	}

	fn tag(self: *Files, arena: Allocator, index: usize) ![]const u8 {
		return std.fmt.allocPrint(arena, "{x}-{d}", .{ @as(u64, @intCast(Io.Clock.real.now(self.io).nanoseconds & std.math.maxInt(i64))), index });
	}

	fn write(self: *Files, store: *storemod.Store, arena: Allocator, id: u64, action: Action, task: []const u8, state: []const u8, items: []const Change) !u64 {
		const now = fmt.nowMs(self.io);
		var one = [_]storemod.Record{.{
			.id = id,
			.kind = .action,
			.at_ms = now,
			.zone_min = @intCast(@divTrunc(localtime.offsetAt(now), 60_000)),
			.app = "files",
			.title = @tagName(action),
			.body = try std.fmt.allocPrint(arena, "{f}", .{std.json.fmt(Journal{ .state = state, .task = task, .items = items }, .{})}),
		}};
		try store.commit(&one);
		return one[0].id;
	}
};

pub fn isText(body: []const u8) bool {
	return std.mem.indexOfScalar(u8, body, 0) == null and std.unicode.utf8ValidateSlice(body);
}

pub fn everyday(home: []const u8, path: []const u8) bool {
	for ([_][]const u8{ home, "/mnt", "/media", "/run/media", "/tmp" }) |root| if (guardmod.hasPrefix(path, root)) return std.mem.indexOf(u8, path[root.len..], "/.") == null;
	return false;
}

fn asker() []const u8 {
	return if (actions.current) |now| now.task else "";
}

fn read(arena: Allocator, record: storemod.Record) !Journal {
	return std.json.parseFromSliceLeaky(Journal, arena, record.body, .{ .ignore_unknown_fields = true, .allocate = .alloc_always });
}

fn sameNode(seen: Identity, change: Change) !void {
	if (change.ino == 0 or seen.ino != change.ino or seen.dev != change.dev or seen.born_ns != change.born_ns) return error.TargetChanged;
}

const Builder = struct {
	files: *Files,
	plan: *Plan,
	mounts: *const guardmod.Guard,
	arena: Allocator,
	scratch: Allocator,
	taken: std.StringHashMapUnmanaged(void) = .empty,

	fn build(self: *Builder, request: Request) !void {
		switch (request.action) {
			.move, .copy => {
				const op: Op = if (request.action == .move) .moved else .copied;
				const from = try self.sources(request);
				const to = try self.files.resolve(self.arena, request.to);
				if (from.len == 1 and self.namesFile(from[0], to)) {
					const dir = try self.folder(std.fs.path.dirname(to) orelse return error.BadPath);
					return self.transfer(op, from[0], try join(self.arena, dir, std.fs.path.basename(to)));
				}
				const dir = try self.folder(request.to);
				for (from) |path| try self.transfer(op, path, try join(self.arena, dir, std.fs.path.basename(path)));
			},
			.rename => {
				const from = try self.single(request);
				if (!plainName(request.name)) return error.BadName;
				try self.transfer(.moved, from, try join(self.arena, std.fs.path.dirname(from).?, request.name));
			},
			.duplicate => for (try self.sources(request)) |from| {
				for (1..100) |index| {
					const to = try copyName(self.arena, from, index);
					if (try self.free(to)) {
						try self.transfer(.copied, from, to);
						break;
					}
				} else try self.skip(from, "TooManyCopies");
			},
			.folder => _ = try self.folder(request.to),
			.file => {
				const to = try self.files.resolve(self.arena, request.to);
				const dir = try self.folder(std.fs.path.dirname(to) orelse return error.BadPath);
				const path = try join(self.arena, dir, std.fs.path.basename(to));
				if (try self.files.emptied(self.scratch, path)) self.plan.risky = true;
				try self.add(.{ .change = .{ .op = .wrote, .to = path }, .text = try self.arena.dupe(u8, request.text) });
			},
			.merge => {
				const to = try self.folder(request.to);
				for (try self.sources(request)) |from| try self.merge(from, to, 0);
			},
			.edit => {
				if (request.find.len == 0) return error.NothingToFind;
				if (std.mem.eql(u8, request.find, request.text)) return error.SameText;
				const find = try self.arena.dupe(u8, request.find);
				const text = try self.arena.dupe(u8, request.text);
				for (try self.sources(request), 0..) |from, index| try self.edit(from, find, text, index);
			},
			.trash => for (try self.sources(request), 0..) |from, index| {
				const seen = try self.see(from) orelse continue;
				const slot = try self.trashSlot(from, seen, index) orelse continue;
				try self.add(.{ .change = .{ .op = .trashed, .from = from, .to = try slot.file(self.arena), .dev = seen.dev, .ino = seen.ino, .born_ns = seen.born_ns }, .seen = seen, .slot = slot });
			},
			.delete => for (try self.sources(request)) |from| {
				const seen = try self.see(from) orelse continue;
				try self.add(.{ .change = .{ .op = .deleted, .from = from, .to = "" }, .seen = seen });
			},
			.restore => try self.restore(request.paths),
			.archive => {
				const from = try self.sources(request);
				const to = try self.files.resolve(self.arena, request.to);
				if (std.mem.indexOf(u8, std.fs.path.basename(to), ".tar") == null) return error.ArchiveType;
				const dir = try self.folder(std.fs.path.dirname(to) orelse return error.BadPath);
				for (from) |source| _ = try self.see(source) orelse return error.NotFound;
				if (from.len == 0) return error.NothingMatches;
				try self.add(.{ .change = .{ .op = .archived, .to = try join(self.arena, dir, std.fs.path.basename(to)) }, .sources = from });
			},
			.extract => {
				const from = try self.single(request);
				const seen = try self.see(from) orelse return error.NotFound;
				const to = try self.files.resolve(self.arena, request.to);
				const dir = try self.folder(std.fs.path.dirname(to) orelse return error.BadPath);
				try self.add(.{ .change = .{ .op = .extracted, .from = from, .to = try join(self.arena, dir, std.fs.path.basename(to)) }, .seen = seen });
			},
			.organize => try self.organize(request),
		}
	}

	fn trashSlot(self: *Builder, from: []const u8, seen: Identity, index: usize) !?trashmod.Slot {
		return trashmod.plan(self.files.io, self.arena, self.mounts, self.files.trash, from, seen.dev, try self.files.tag(self.arena, index)) catch {
			try self.skip(from, "NoTrash");
			return null;
		};
	}

	fn edit(self: *Builder, from: []const u8, find: []const u8, text: []const u8, index: usize) !void {
		const seen = try self.see(from) orelse return;
		if (seen.kind != .file) return self.skip(from, "NotFile");
		if (!everyday(self.files.home, from)) return self.skip(from, "Protected");
		var temp: std.heap.ArenaAllocator = .init(self.files.allocator);
		defer temp.deinit();
		const body = proc.readFileLimit(self.files.io, temp.allocator(), from, max_edit) catch |err| return self.skip(from, @errorName(err));
		if (!isText(body)) return self.skip(from, "NotText");
		if (std.mem.indexOf(u8, body, find) == null) return self.skip(from, "TextNotFound");
		const spare = try self.trashSlot(from, seen, index) orelse return;
		try self.add(.{ .change = .{ .op = .edited, .from = from, .to = try spare.file(self.arena) }, .seen = seen, .slot = spare, .text = text, .find = find });
	}

	fn single(self: *Builder, request: Request) ![]const u8 {
		const found = try self.sources(request);
		if (found.len != 1) return error.NeedsOnePath;
		return found[0];
	}

	fn sources(self: *Builder, request: Request) ![]const []const u8 {
		var out: std.ArrayList([]const u8) = .empty;
		for (request.paths) |text| {
			const path = try self.files.resolve(self.arena, text);
			const base = std.fs.path.basename(path);
			if (std.mem.indexOfAny(u8, base, "*?[") == null or proc.exists(self.files.io, path)) {
				try out.append(self.arena, try self.real(path));
				continue;
			}
			const parent = try Io.Dir.cwd().realPathFileAlloc(self.files.io, std.fs.path.dirname(path).?, self.arena);
			const start = out.items.len;
			for (try self.children(parent)) |name| if (matches(self.scratch, base, name)) try out.append(self.arena, try join(self.arena, parent, name));
			if (out.items.len == start) return error.NothingMatches;
		}
		var kept: std.ArrayList([]const u8) = .empty;
		outer: for (out.items) |path| {
			for (request.except) |pattern| if (excepts(self.scratch, pattern, std.fs.path.basename(path))) continue :outer;
			for (kept.items) |other| if (std.mem.eql(u8, other, path)) continue :outer;
			try kept.append(self.arena, path);
		}
		if (kept.items.len > max_items) return error.TooManyItems;
		return kept.items;
	}

	fn children(self: *Builder, path: []const u8) ![]const []const u8 {
		var dir = try Io.Dir.cwd().openDir(self.files.io, path, .{ .iterate = true });
		defer dir.close(self.files.io);
		var out: std.ArrayList([]const u8) = .empty;
		var names = dir.iterate();
		while (try names.next(self.files.io)) |entry| {
			if (out.items.len > max_items * 4) return error.TooManyItems;
			try out.append(self.arena, try self.arena.dupe(u8, entry.name));
		}
		sortmod.stable([]const u8, out.items, {}, struct {
			fn less(_: void, a: []const u8, b: []const u8) bool {
				return std.mem.lessThan(u8, a, b);
			}
		}.less);
		return out.items;
	}

	fn real(self: *Builder, path: []const u8) ![]const u8 {
		const spot = try Spot.open(self.files.io, self.arena, path);
		spot.close(self.files.io);
		return spot.path;
	}

	fn see(self: *Builder, path: []const u8) !?Identity {
		if (self.mounts.isRemoveProtected(path) or self.mounts.isMount(path, "/") or guardmod.hasPrefix(self.files.home, path)) {
			try self.skip(path, "Protected");
			return null;
		}
		for (self.files.private) |entry| if (guardmod.hasPrefix(entry, path)) {
			try self.skip(path, "Protected");
			return null;
		};
		for (self.mounts.mounts) |mount| if (guardmod.hasPrefix(mount, path)) {
			try self.skip(path, "MountPoint");
			return null;
		};
		const spot = try Spot.exact(self.arena, path);
		defer spot.close(self.files.io);
		const seen = spot.identity() catch |err| {
			try self.skip(path, @errorName(err));
			return null;
		};
		if (seen.kind == .other) {
			try self.skip(path, "SpecialFile");
			return null;
		}
		if (!guardmod.hasPrefix(path, self.files.home)) self.plan.risky = true;
		return seen;
	}

	fn folder(self: *Builder, text: []const u8) ![]const u8 {
		const path = try self.files.resolve(self.arena, text);
		var missing: std.ArrayList([]const u8) = .empty;
		var at = path;
		while (!proc.exists(self.files.io, at)) {
			try missing.append(self.arena, std.fs.path.basename(at));
			at = std.fs.path.dirname(at) orelse return error.BadPath;
		}
		var real_path: []const u8 = try Io.Dir.cwd().realPathFileAlloc(self.files.io, at, self.arena);
		if ((try Io.Dir.cwd().statFile(self.files.io, real_path, .{})).kind != .directory) return error.NotFolder;
		if (self.mounts.isRemoveProtected(real_path)) return error.Protected;
		if (!guardmod.hasPrefix(real_path, self.files.home)) self.plan.risky = true;
		while (missing.pop()) |name| {
			real_path = try join(self.arena, real_path, name);
			if (self.taken.contains(real_path)) continue;
			try self.taken.put(self.arena, real_path, {});
			try self.add(.{ .change = .{ .op = .made, .to = real_path } });
		}
		if (self.mounts.isRemoveProtected(real_path)) return error.Protected;
		return real_path;
	}

	fn namesFile(self: *Builder, from: []const u8, to: []const u8) bool {
		const ext = std.fs.path.extension(from);
		if (ext.len == 0 or !std.ascii.eqlIgnoreCase(ext, std.fs.path.extension(to))) return false;
		const source = Io.Dir.cwd().statFile(self.files.io, from, .{ .follow_symlinks = false }) catch return false;
		if (source.kind == .directory) return false;
		const target = Io.Dir.cwd().statFile(self.files.io, to, .{}) catch return true;
		return target.kind != .directory;
	}

	fn free(self: *Builder, path: []const u8) !bool {
		if (self.taken.contains(path)) return false;
		if (Io.Dir.cwd().statFile(self.files.io, path, .{ .follow_symlinks = false })) |_| return false else |err| return err == error.FileNotFound;
	}

	fn transfer(self: *Builder, op: Op, from: []const u8, to: []const u8) !void {
		if (std.mem.eql(u8, from, to)) return self.skip(from, "SamePlace");
		if (guardmod.hasPrefix(to, from)) return self.skip(from, "InsideItself");
		const seen = try self.see(from) orelse return;
		if (!try self.free(to)) return self.skip(to, "AlreadyExists");
		try self.taken.put(self.arena, to, {});
		try self.add(.{ .change = .{ .op = op, .from = from, .to = to, .dev = if (op == .moved) seen.dev else 0, .ino = if (op == .moved) seen.ino else 0, .born_ns = if (op == .moved) seen.born_ns else 0 }, .seen = seen });
	}

	fn merge(self: *Builder, from: []const u8, to: []const u8, depth: usize) !void {
		if (depth > 32) return error.TooDeep;
		if (guardmod.hasPrefix(to, from)) return self.skip(from, "InsideItself");
		for (try self.children(from)) |name| {
			const source = try join(self.arena, from, name);
			const target = try join(self.arena, to, name);
			const both = isFolder(self.files.io, source) and isFolder(self.files.io, target);
			if (both) try self.merge(source, target, depth + 1) else try self.transfer(.moved, source, target);
		}
	}

	fn restore(self: *Builder, wanted: []const []const u8) !void {
		var items: std.ArrayList(trashmod.Item) = .empty;
		try allTrash(self.files.io, self.arena, self.mounts, self.files.trash, &items);
		for (wanted) |file| {
			for (items.items) |item| {
				if (!std.mem.eql(u8, item.file, file)) continue;
				const parent = std.fs.path.dirname(item.path) orelse break;
				const to = try join(self.arena, try self.folder(parent), std.fs.path.basename(item.path));
				if (try self.free(to)) try self.add(.{ .change = .{ .op = .restored, .from = item.file, .to = to } }) else try self.skip(to, "AlreadyExists");
				break;
			} else try self.skip(try self.arena.dupe(u8, file), "NotInTrash");
		}
	}

	fn organize(self: *Builder, request: Request) !void {
		var all = request;
		all.except = &.{};
		var from = try self.sources(all);
		if (from.len == 0) return error.NeedsPaths;
		const whole = from.len == 1 and (try Io.Dir.cwd().statFile(self.files.io, from[0], .{})).kind == .directory;
		const root = if (whole) try Io.Dir.cwd().realPathFileAlloc(self.files.io, from[0], self.arena) else std.fs.path.dirname(from[0]).?;
		if (whole) {
			if (std.mem.eql(u8, root, self.files.home)) return error.HomeFolder;
			const names = try self.children(root);
			const inside = try self.arena.alloc([]const u8, names.len);
			for (names, inside) |name, *path| path.* = try join(self.arena, root, name);
			from = inside;
		} else for (from) |path| if (!std.mem.eql(u8, std.fs.path.dirname(path).?, root)) return error.NeedsOneFolder;
		const base = if (request.to.len > 0) try self.files.resolve(self.arena, request.to) else root;
		const by: ?By = request.by orelse if (request.rules.len > 0) null else .kind;
		var up: ?[]const u8 = root;
		while (up) |dir| : (up = std.fs.path.dirname(dir)) {
			if (std.mem.eql(u8, dir, self.files.home)) break;
			for (project_marks) |mark| if (proc.exists(self.files.io, try join(self.scratch, dir, mark))) return error.ProjectFolder;
		}
		self.files.mime.warm();
		var projects: std.ArrayList([]const u8) = .empty;
		if (by == .project) {
			var dir = try Io.Dir.cwd().openDir(self.files.io, base, .{ .iterate = true });
			defer dir.close(self.files.io);
			var names = dir.iterate();
			while (try names.next(self.files.io)) |item| {
				if (item.kind == .directory and item.name[0] != '.') try projects.append(self.arena, try self.folder(try join(self.arena, base, item.name)));
			}
		}
		outer: for (from) |path| {
			const name = std.fs.path.basename(path);
			if (name[0] == '.') continue;
			for (request.except) |pattern| if (excepts(self.scratch, pattern, name)) {
				try self.skip(path, "Excepted");
				continue :outer;
			};
			const stat = Io.Dir.cwd().statFile(self.files.io, path, .{ .follow_symlinks = false }) catch continue;
			if (stat.kind != .file) continue;
			for (unfinished) |suffix| if (std.ascii.endsWithIgnoreCase(name, suffix)) {
				try self.skip(path, "StillDownloading");
				continue :outer;
			};
			const target = for (request.rules) |rule| {
				if (rules(self.scratch, rule.match, name)) break try self.folder(if (std.mem.indexOfScalar(u8, "/~$", rule.to[0]) != null) rule.to else try join(self.arena, base, rule.to));
			} else if (by == null) {
				try self.skip(path, "NoRule");
				continue :outer;
			} else if (by == .project) projectOf(projects.items, name) orelse {
				try self.skip(path, "NoProject");
				continue :outer;
			} else try self.folder(try join(self.arena, base, switch (by.?) {
				.kind => kindFolder(self.files.mime.typeOf(self.scratch, name) orelse ""),
				.project => unreachable,
				.extension => if (std.fs.path.extension(name).len > 1) try std.ascii.allocLowerString(self.arena, std.fs.path.extension(name)[1..]) else "other",
				.month => try localtime.strftime(self.arena, stat.mtime.toMilliseconds(), localtime.offsetAt(stat.mtime.toMilliseconds()), "%Y-%m"),
			}));
			try self.transfer(.moved, path, try join(self.arena, target, name));
		}
	}

	fn add(self: *Builder, step: Step) !void {
		if (self.plan.steps.items.len == max_items) return error.TooManyItems;
		try self.plan.steps.append(self.arena, step);
	}

	fn skip(self: *Builder, path: []const u8, why: []const u8) !void {
		try self.plan.skipped.append(self.arena, .{ .path = path, .why = why });
	}
};

fn projectOf(folders: []const []const u8, name: []const u8) ?[]const u8 {
	var best: ?[]const u8 = null;
	var best_len: usize = 2;
	for (folders) |folder| {
		const wanted = std.fs.path.basename(folder);
		if (wanted.len > best_len and namesIt(name, wanted)) {
			best = folder;
			best_len = wanted.len;
		}
	}
	return best;
}

fn namesIt(name: []const u8, project: []const u8) bool {
	var from = terms.of(name);
	while (true) {
		var here = from;
		var wanted = terms.of(project);
		var some = false;
		while (wanted.next()) |word| : (some = true) {
			if (!std.mem.eql(u8, word, here.next() orelse return false)) break;
		} else return some;
		_ = from.next() orelse return false;
	}
}

const project_marks = [_][]const u8{ ".git", ".hg", "Cargo.toml", "package.json", "pyproject.toml", "go.mod", "CMakeLists.txt", "Makefile", "build.zig" };
const unfinished = [_][]const u8{ ".part", ".crdownload", ".aria2", ".tmp" };

pub fn allTrash(io: Io, arena: Allocator, mounts: *const guardmod.Guard, trash: []const u8, out: *std.ArrayList(trashmod.Item)) !void {
	try trashmod.list(io, arena, trash, "", out);
	for (mounts.mounts) |mount| {
		try trashmod.list(io, arena, try std.fmt.allocPrint(arena, "{s}/.Trash-{d}", .{ if (mount.len == 1) "" else mount, std.os.linux.getuid() }), mount, out);
	}
}

pub fn kindFolder(mime: []const u8) []const u8 {
	const rows = [_]struct { []const u8, []const u8 }{
		.{ "image/", "Images" },              .{ "video/", "Videos" },                .{ "audio/", "Music" },
		.{ "application/pdf", "Documents" },  .{ "application/epub", "Documents" },   .{ "application/msword", "Documents" },
		.{ "application/rtf", "Documents" },  .{ "text/csv", "Sheets" },              .{ "text/", "Documents" },
		.{ "application/zip", "Archives" },   .{ "application/gzip", "Archives" },    .{ "application/zstd", "Archives" },
		.{ "application/vnd.rar", "Archives" }, .{ "application/vnd.efi", "Installers" },
	};
	for (rows) |row| if (std.mem.startsWith(u8, mime, row[0])) return row[1];
	const parts = [_]struct { []const u8, []const u8 }{
		.{ "spreadsheet", "Sheets" },         .{ "ms-excel", "Sheets" },              .{ "wordprocessing", "Documents" },
		.{ "opendocument", "Documents" },     .{ "presentation", "Documents" },       .{ "compressed", "Archives" },
		.{ "x-tar", "Archives" },             .{ "x-xz", "Archives" },                .{ "x-bzip", "Archives" },
		.{ "cd-image", "Installers" },        .{ "raw-disk-image", "Installers" },    .{ "x-rpm", "Installers" },
		.{ "debian.binary-package", "Installers" }, .{ "appimage", "Installers" },
	};
	for (parts) |part| if (std.mem.indexOf(u8, mime, part[0]) != null) return part[1];
	return "Other";
}

fn isFolder(io: Io, path: []const u8) bool {
	return (Io.Dir.cwd().statFile(io, path, .{ .follow_symlinks = false }) catch return false).kind == .directory;
}

fn plainName(name: []const u8) bool {
	return name.len > 0 and name.len <= 255 and std.mem.indexOfAny(u8, name, "/\x00") == null and !std.mem.eql(u8, name, ".") and !std.mem.eql(u8, name, "..");
}

fn join(arena: Allocator, dir: []const u8, name: []const u8) ![]const u8 {
	return std.fmt.allocPrint(arena, "{s}/{s}", .{ if (dir.len == 1) "" else dir, name });
}

fn copyName(arena: Allocator, path: []const u8, index: usize) ![]const u8 {
	const extension = std.fs.path.extension(path);
	const stem = path[0 .. path.len - extension.len];
	return if (index == 1) std.fmt.allocPrint(arena, "{s} copy{s}", .{ stem, extension }) else std.fmt.allocPrint(arena, "{s} copy {d}{s}", .{ stem, index, extension });
}

fn excepts(arena: Allocator, pattern: []const u8, name: []const u8) bool {
	const extension = std.mem.trimStart(u8, std.fs.path.extension(name), ".");
	return matches(arena, pattern, name) or (extension.len > 0 and std.ascii.eqlIgnoreCase(std.mem.trimStart(u8, pattern, "."), extension));
}

fn rules(arena: Allocator, pattern: []const u8, name: []const u8) bool {
	if (std.mem.indexOfAny(u8, pattern, "*?[") != null) return matches(arena, pattern, name);
	return matches(arena, std.fmt.allocPrint(arena, "*{s}*", .{pattern}) catch return false, name);
}

fn matches(arena: Allocator, pattern: []const u8, name: []const u8) bool {
	const wanted = arena.dupeSentinel(u8, pattern, 0) catch return false;
	const given = arena.dupeSentinel(u8, name, 0) catch return false;
	return fnmatch(wanted, given, match_flags) == 0;
}

const Bench = struct {
	tmp: std.testing.TmpDir,
	arena: std.heap.ArenaAllocator,
	root: []const u8,
	store: *storemod.Store,
	files: Files,

	fn init(self: *Bench) !void {
		const io = std.testing.io;
		self.tmp = std.testing.tmpDir(.{});
		self.arena = .init(std.testing.allocator);
		const a = self.arena.allocator();
		self.root = try self.tmp.dir.realPathFileAlloc(io, ".", a);
		self.store = try .open(io, std.testing.allocator, try join(a, self.root, "store"), try join(a, self.root, "cache"));
		const private = try a.alloc([]const u8, 1);
		private[0] = try join(a, self.root, "store");
		try self.tmp.dir.createDirPath(io, "home/box");
		self.files = .init(std.testing.allocator, io, try join(a, self.root, "home"), self.store, private, try join(a, self.root, "data/Trash"));
	}

	fn deinit(self: *Bench) void {
		self.files.deinit();
		self.store.close();
		self.arena.deinit();
		self.tmp.cleanup();
	}

	fn put(self: *Bench, name: []const u8, text: []const u8) !void {
		try self.tmp.dir.writeFile(std.testing.io, .{ .sub_path = try join(self.arena.allocator(), "home/box", name), .data = text });
	}

	fn has(self: *Bench, name: []const u8) bool {
		_ = self.tmp.dir.statFile(std.testing.io, std.fmt.allocPrint(self.arena.allocator(), "home/box/{s}", .{name}) catch return false, .{ .follow_symlinks = false }) catch return false;
		return true;
	}

	fn go(self: *Bench, request: Request) !Outcome {
		const made = try self.files.plan(request, self.arena.allocator());
		return self.files.apply(made.id, false, self.arena.allocator());
	}

	fn undo(self: *Bench) !Outcome {
		return self.files.undo(0, self.arena.allocator());
	}
};

test "a preview changes nothing, applies once and undoes exactly" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	for ([_][]const u8{ "one.iso", "two.txt", ".hidden", "three.part" }) |name| try bench.put(name, name);
	const request: Request = .{ .action = .organize, .paths = &.{"~/box"}, .by = .extension, .except = &.{"*.ISO"} };
	const made = try bench.files.plan(request, a);
	try std.testing.expect(!made.risky);
	try std.testing.expectEqual(@as(usize, 2), made.steps.items.len);
	try std.testing.expectEqual(@as(usize, 2), made.skipped.items.len);
	try std.testing.expect(bench.has("two.txt") and !bench.has("txt"));
	const id = made.id;
	try std.testing.expectEqual(@as(usize, 2), (try bench.files.apply(id, false, a)).done);
	try std.testing.expectError(error.NoPlan, bench.files.apply(id, false, a));
	try std.testing.expect(bench.has("txt/two.txt") and bench.has("one.iso") and bench.has(".hidden") and bench.has("three.part"));
	try std.testing.expectEqual(@as(usize, 2), (try bench.undo()).done);
	try std.testing.expect(bench.has("two.txt") and !bench.has("txt"));
	try std.testing.expectError(error.NothingToUndo, bench.undo());
	try bench.put("Makefile", "");
	try std.testing.expectError(error.ProjectFolder, bench.files.plan(request, a));
}

test "nothing is overwritten and a file changed after the preview is left alone" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	try bench.put("a.txt", "a");
	try bench.put("b.txt", "b");
	const taken = try bench.files.plan(.{ .action = .rename, .paths = &.{"~/box/a.txt"}, .name = "b.txt" }, a);
	try std.testing.expectEqualStrings("AlreadyExists", taken.skipped.items[0].why);

	const made = try bench.files.plan(.{ .action = .move, .paths = &.{"~/box/*.txt"}, .to = "~/box/new" }, a);
	const id = made.id;
	try bench.put("a.txt", "changed since");
	try bench.tmp.dir.createDirPath(std.testing.io, "home/box/new");
	try bench.put("new/b.txt", "late arrival");
	const result = try bench.files.apply(id, false, a);
	try std.testing.expectEqual(@as(usize, 0), result.done);
	try std.testing.expectEqual(@as(usize, 3), result.failed.len);
	try std.testing.expect(bench.has("a.txt") and bench.has("b.txt"));

	try std.testing.expectEqual(@as(usize, 1), (try bench.go(.{ .action = .rename, .paths = &.{"~/box/a.txt"}, .name = "c.txt" })).done);
	try bench.tmp.dir.deleteFile(std.testing.io, "home/box/c.txt");
	try bench.put("c.txt", "a different file");
	const back = try bench.undo();
	try std.testing.expectEqual(@as(usize, 0), back.done);
	try std.testing.expect(bench.has("c.txt") and !bench.has("a.txt"));
}

test "a batch that half fails undoes only what it did, even after a restart" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	for ([_][]const u8{ "a.txt", "b.txt", "c.md" }) |name| try bench.put(name, name);
	const made = try bench.files.plan(.{ .action = .move, .paths = &.{"~/box/*.txt"}, .to = "~/box/new" }, a);
	try bench.put("b.txt", "changed since");
	const result = try bench.files.apply(made.id, false, a);
	try std.testing.expectEqual(@as(usize, 2), result.done);
	try std.testing.expectEqualStrings("TargetChanged", result.failed[0].why);
	try std.testing.expect(bench.has("new/a.txt") and bench.has("b.txt") and bench.has("c.md"));

	bench.store.close();
	bench.store = try .open(std.testing.io, std.testing.allocator, try join(a, bench.root, "store"), try join(a, bench.root, "cache"));
	bench.files.store = bench.store;
	try std.testing.expectEqual(@as(usize, 2), (try bench.undo()).done);
	try std.testing.expect(bench.has("a.txt") and bench.has("b.txt") and !bench.has("new"));
	try std.testing.expectError(error.NothingToUndo, bench.undo());
}

const Asking = struct {
	steps: usize,

	fn as(self: *Asking, task: []const u8) void {
		actions.current = .{ .ctx = self, .task = task, .cut = cut };
	}

	fn cut(ctx: *anyopaque, _: []const u8) bool {
		const self: *Asking = @ptrCast(@alignCast(ctx));
		if (self.steps == 0) return true;
		self.steps -= 1;
		return false;
	}
};

test "a stop ends between two steps and what was done can be taken back" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	defer actions.current = null;
	for ([_][]const u8{ "a.txt", "b.txt", "c.txt" }) |name| try bench.put(name, name);
	var asking: Asking = .{ .steps = 3 };
	asking.as("s/1");
	const cut = try bench.go(.{ .action = .move, .paths = &.{"~/box/*.txt"}, .to = "~/box/new" });
	try std.testing.expectEqual(@as(usize, 3), cut.done);
	try std.testing.expectEqual(@as(usize, 1), cut.left);
	try std.testing.expect(bench.has("new/b.txt") and bench.has("c.txt"));
	asking.steps = 1;
	try std.testing.expectEqual(@as(usize, 2), (try bench.undo()).left);
	try std.testing.expect(bench.has("b.txt") and bench.has("new/a.txt"));
	asking.steps = 9;
	try std.testing.expectEqual(@as(usize, 2), (try bench.undo()).done);
	try std.testing.expect(bench.has("a.txt") and !bench.has("new"));
}

test "an undo asked by a task takes back all of its last request and nothing made elsewhere" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	defer actions.current = null;
	for ([_][]const u8{ "a.txt", "b.txt", "c.txt", "d.txt" }) |name| try bench.put(name, name);
	var asking: Asking = .{ .steps = 100 };
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/d.txt"}, .name = "user.txt" });
	asking.as("s/1");
	try std.testing.expectError(error.NotFromLupa, bench.undo());
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/a.txt"}, .name = "old.txt" });
	asking.as("s/2");
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/b.txt"}, .name = "b1.txt" });
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/b1.txt"}, .name = "b2.txt" });
	actions.current = null;
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/c.txt"}, .name = "user2.txt" });
	asking.as("s/3");
	try std.testing.expectEqual(@as(usize, 2), (try bench.undo()).done);
	try std.testing.expect(bench.has("b.txt") and bench.has("old.txt") and bench.has("user.txt") and bench.has("user2.txt"));
	try std.testing.expectEqual(@as(usize, 1), (try bench.undo()).done);
	try std.testing.expect(bench.has("a.txt"));
	try std.testing.expectError(error.NotFromLupa, bench.undo());
	actions.current = null;
	_ = try bench.undo();
	try std.testing.expect(bench.has("c.txt"));
}

test "links, private folders, mounts and system paths are not a way around the rules" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	try bench.put("a.txt", "a");
	try bench.tmp.dir.symLink(std.testing.io, bench.files.private[0], "home/box/door", .{});
	try std.testing.expectError(error.Protected, bench.files.plan(.{ .action = .move, .paths = &.{"~/box/a.txt"}, .to = "~/box/door" }, a));
	const inside = try bench.files.plan(.{ .action = .trash, .paths = &.{ "~/box/door/MANIFEST", "~", "/proc", "/usr/bin/env" } }, a);
	try std.testing.expectEqual(@as(usize, 0), inside.steps.items.len);
	try std.testing.expectEqual(@as(usize, 4), inside.skipped.items.len);
	try bench.tmp.dir.createDirPath(std.testing.io, "out");
	const outside = try bench.files.plan(.{ .action = .move, .paths = &.{"~/box/a.txt"}, .to = try join(a, bench.root, "out") }, a);
	try std.testing.expect(outside.risky);
	try std.testing.expectError(error.NeedsConfirm, bench.files.apply(outside.id, false, a));

	const swapped = try bench.files.plan(.{ .action = .move, .paths = &.{"~/box/a.txt"}, .to = "~/box/real" }, a);
	try bench.tmp.dir.symLink(std.testing.io, bench.files.private[0], "home/box/real", .{});
	try std.testing.expectEqual(@as(usize, 0), (try bench.files.apply(swapped.id, false, a)).done);
	try std.testing.expect(bench.has("a.txt"));
}

test "copies, merges, new files and archives come and go" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	for ([_][]const u8{ "home/box/src/deep", "home/box/dst/deep" }) |dir| try bench.tmp.dir.createDirPath(std.testing.io, dir);
	try bench.put("src/x", "x");
	try bench.put("src/deep/y", "y");
	try bench.put("dst/deep/z", "z");
	try bench.put("dst/x", "kept");
	try std.testing.expectEqual(@as(usize, 1), (try bench.go(.{ .action = .merge, .paths = &.{"~/box/src"}, .to = "~/box/dst" })).done);
	try std.testing.expect(bench.has("dst/deep/y") and bench.has("dst/deep/z") and bench.has("src/x"));
	_ = try bench.undo();
	try std.testing.expect(bench.has("src/deep/y"));

	_ = try bench.go(.{ .action = .duplicate, .paths = &.{"~/box/src"} });
	try std.testing.expect(bench.has("src copy/deep/y"));
	_ = try bench.go(.{ .action = .file, .to = "~/box/n/note.md", .text = "hi" });
	try std.testing.expect(bench.has("n/note.md"));
	_ = try bench.go(.{ .action = .archive, .paths = &.{"~/box/src"}, .to = "~/box/src.tar.gz" });
	_ = try bench.go(.{ .action = .extract, .paths = &.{"~/box/src.tar.gz"}, .to = "~/box/out" });
	try std.testing.expect(bench.has("out/src/deep/y"));
}

test "a file written where one was trashed or renamed away needs a yes, a new one does not" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	for ([_][]const u8{ "a.txt", "b.txt" }) |name| try bench.put(name, name);
	_ = try bench.go(.{ .action = .trash, .paths = &.{"~/box/a.txt"} });
	_ = try bench.go(.{ .action = .rename, .paths = &.{"~/box/b.txt"}, .name = "old.txt" });
	for ([_][]const u8{ "~/box/a.txt", "~/box/b.txt" }) |to| try std.testing.expect((try bench.files.plan(.{ .action = .file, .to = to, .text = "x" }, a)).risky);
	try std.testing.expect(!(try bench.files.plan(.{ .action = .file, .to = "~/box/c.txt", .text = "x" }, a)).risky);
}

test "only everyday files are read" {
	for ([_][]const u8{ "/home/user/Downloads/a.txt", "/run/media/user/usb/a.txt", "/tmp/a.txt" }) |path| try std.testing.expect(everyday("/home/user", path));
	for ([_][]const u8{ "/home/user/.ssh/id", "/home/user/work/.env", "/home/user2/a.txt", "/run/user/1000/key", "/proc/1/environ", "/etc/passwd", "/tmp/.x/a" }) |path| try std.testing.expect(!everyday("/home/user", path));
}

test "an edit swaps every match, keeps the mode, leaves other files alone and undoes" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	const io = std.testing.io;
	try bench.put("a.txt", "blue room, blue room\n");
	try bench.put("b.txt", "red room\n");
	try bench.put("c.bin", "blue\x00");
	try bench.put(".rc", "blue");
	const path = try join(a, bench.root, "home/box/a.txt");
	try bench.tmp.dir.setFilePermissions(io, "home/box/a.txt", @enumFromInt(0o750), .{});
	const request: Request = .{ .action = .edit, .paths = &.{ "~/box/*", "~/box/.rc" }, .find = "blue", .text = "green" };
	const made = try bench.files.plan(request, a);
	try std.testing.expectEqual(@as(usize, 1), made.steps.items.len);
	try std.testing.expectEqual(@as(usize, 3), made.skipped.items.len);
	const first = made.id;
	try std.testing.expectError(error.NeedsConfirm, bench.files.apply(first, false, a));
	try std.testing.expectEqualStrings("blue room, blue room\n", try proc.readFileLimit(io, a, path, 99));
	try std.testing.expectEqual(@as(usize, 1), (try bench.files.apply((try bench.files.plan(request, a)).id, true, a)).done);
	try std.testing.expectEqualStrings("green room, green room\n", try proc.readFileLimit(io, a, path, 99));
	try std.testing.expectEqual(@as(u32, 0o750), @intFromEnum((try Io.Dir.cwd().statFile(io, path, .{})).permissions) & 0o777);
	_ = try bench.undo();
	try std.testing.expectEqualStrings("blue room, blue room\n", try proc.readFileLimit(io, a, path, 99));
	const stale = (try bench.files.plan(request, a)).id;
	try bench.put("a.txt", "blue, changed since\n");
	try std.testing.expectEqualStrings("TargetChanged", (try bench.files.apply(stale, true, a)).failed[0].why);
	try std.testing.expectEqualStrings("blue, changed since\n", try proc.readFileLimit(io, a, path, 99));
	try std.testing.expectError(error.NothingToFind, bench.files.plan(.{ .action = .edit, .paths = &.{"~/box/a.txt"}, .text = "x" }, a));
}

test "a file moved to a full file name lands there, not in a folder of that name" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	try bench.put("one.pdf", "1");
	try bench.put("two.pdf", "2");
	_ = try bench.go(.{ .action = .move, .paths = &.{"~/box/one.pdf"}, .to = "~/box/Bills/one.pdf" });
	_ = try bench.go(.{ .action = .copy, .paths = &.{"~/box/two.pdf"}, .to = "~/box/Bills/second.pdf" });
	try std.testing.expect(bench.has("Bills/one.pdf") and bench.has("Bills/second.pdf") and bench.has("two.pdf"));
	try std.testing.expect(!bench.has("Bills/one.pdf/one.pdf") and !bench.has("one.pdf"));
	const again = try bench.files.plan(.{ .action = .move, .paths = &.{"~/box/two.pdf"}, .to = "~/box/Bills/one.pdf" }, bench.arena.allocator());
	try std.testing.expectEqualStrings("AlreadyExists", again.skipped.items[0].why);
	_ = try bench.go(.{ .action = .move, .paths = &.{"~/box/two.pdf"}, .to = "~/box/Bills" });
	try std.testing.expect(bench.has("Bills/two.pdf"));
}

test "files join the project their name mentions and the rest stay" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	for ([_][]const u8{ "Acme", "Acme Site", "ab" }) |name| try bench.tmp.dir.createDirPath(std.testing.io, try join(bench.arena.allocator(), "home/box", name));
	for ([_][]const u8{ "2026 acme-invoice.pdf", "ACME_site logo.png", "acmeish.txt", "ab.txt" }) |name| try bench.put(name, name);
	const result = try bench.go(.{ .action = .organize, .paths = &.{"~/box"}, .by = .project });
	try std.testing.expectEqual(@as(usize, 2), result.done);
	try std.testing.expect(bench.has("Acme/2026 acme-invoice.pdf") and bench.has("Acme Site/ACME_site logo.png") and bench.has("acmeish.txt") and bench.has("ab.txt"));
}

test "moving many files is free, trashing many is not" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	for (0..many + 1) |i| try bench.put(try std.fmt.allocPrint(a, "{d}.txt", .{i}), "x");
	for ([_]Action{ .move, .copy }) |action| try std.testing.expect(!(try bench.files.plan(.{ .action = action, .paths = &.{"~/box/*.txt"}, .to = "~/box/new" }, a)).risky);
	try std.testing.expect((try bench.files.plan(.{ .action = .trash, .paths = &.{"~/box/*.txt"} }, a)).risky);
}

test "rules sort into folders beside the files, by a glob or a word, and leave the rest" {
	for ([_][]const u8{ "~/box", "~/box/bill-*.pdf" }) |where| for ([_][]const u8{ "jan", "*JAN*" }) |word| {
		var bench: Bench = undefined;
		try bench.init();
		defer bench.deinit();
		for ([_][]const u8{ "bill-jan-1.pdf", "bill-jan-2.pdf", "bill-feb.pdf", "song.txt" }) |name| try bench.put(name, name);
		const request: Request = .{ .action = .organize, .paths = &.{where}, .rules = &.{ .{ .match = word, .to = "jan" }, .{ .match = "feb", .to = "~/box/f" } } };
		const made = try bench.files.plan(request, bench.arena.allocator());
		try std.testing.expect(!made.risky);
		_ = try bench.go(request);
		try std.testing.expect(bench.has("jan/bill-jan-1.pdf") and bench.has("jan/bill-jan-2.pdf") and bench.has("f/bill-feb.pdf") and bench.has("song.txt"));
	};
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	try bench.put("a.txt", "a");
	try bench.put("sub.txt", "b");
	try bench.tmp.dir.createDirPath(std.testing.io, "home/other");
	try bench.tmp.dir.writeFile(std.testing.io, .{ .sub_path = "home/other/c.txt", .data = "c" });
	try std.testing.expectError(error.NeedsOneFolder, bench.files.plan(.{ .action = .organize, .paths = &.{ "~/box/a.txt", "~/other/c.txt" } }, bench.arena.allocator()));
}

test "trash keeps the exact file, lists it for others and brings it back" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	try bench.put("same ñ.txt", "first");
	_ = try bench.go(.{ .action = .trash, .paths = &.{"~/box/same ñ.txt"} });
	try bench.put("same ñ.txt", "second");
	_ = try bench.go(.{ .action = .trash, .paths = &.{"~/box/same ñ.txt"} });
	try std.testing.expect(!bench.has("same ñ.txt"));

	var mounts = try guardmod.Guard.init(a, std.testing.io, &.{});
	var items: std.ArrayList(trashmod.Item) = .empty;
	try allTrash(std.testing.io, a, &mounts, bench.files.trash, &items);
	var mine: usize = 0;
	for (items.items) |item| mine += @intFromBool(std.mem.startsWith(u8, item.path, bench.files.home) and item.deleted.len == 19);
	try std.testing.expectEqual(@as(usize, 2), mine);

	try std.testing.expectEqual(@as(usize, 1), (try bench.undo()).done);
	try std.testing.expectEqualStrings("second", try bench.tmp.dir.readFileAlloc(std.testing.io, "home/box/same ñ.txt", a, .unlimited));
	const blocked = try bench.undo();
	try std.testing.expectEqualStrings("AlreadyExists", blocked.failed[0].why);
	try std.testing.expectEqualStrings("second", try bench.tmp.dir.readFileAlloc(std.testing.io, "home/box/same ñ.txt", a, .unlimited));

	items = .empty;
	try allTrash(std.testing.io, a, &mounts, bench.files.trash, &items);
	const left = for (items.items) |item| {
		if (std.mem.startsWith(u8, item.path, bench.files.home)) break item.file;
	} else return error.Lost;
	try bench.tmp.dir.rename("home/box/same ñ.txt", bench.tmp.dir, "home/box/moved.txt", std.testing.io);
	try std.testing.expectEqual(@as(usize, 1), (try bench.go(.{ .action = .restore, .paths = &.{left} })).done);
	try std.testing.expectEqualStrings("first", try bench.tmp.dir.readFileAlloc(std.testing.io, "home/box/same ñ.txt", a, .unlimited));

	_ = try bench.go(.{ .action = .duplicate, .paths = &.{"~/box/moved.txt"} });
	try std.testing.expect(bench.has("moved copy.txt"));
	_ = try bench.undo();
	try std.testing.expect(!bench.has("moved copy.txt") and bench.has("moved.txt"));
}

test "an exception is a name, a glob or an extension" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	for ([_][]const u8{ "iso", ".ISO", "*.iso", "arch.iso" }) |pattern| try std.testing.expect(excepts(a, pattern, "arch.iso"));
	try std.testing.expect(!excepts(a, "iso", "iso.txt") and !excepts(a, "", "notes") and !excepts(a, "arch", "arch.iso"));
}

test "delete needs a yes, is final and clears the trash entry" {
	var bench: Bench = undefined;
	try bench.init();
	defer bench.deinit();
	const a = bench.arena.allocator();
	try bench.tmp.dir.createDirPath(std.testing.io, "home/box/dir/deep");
	try bench.put("a.txt", "a");
	try bench.put("dir/deep/b.txt", "b");
	try bench.put("kept.txt", "kept");
	try bench.tmp.dir.symLink(std.testing.io, "../kept.txt", "home/box/dir/link", .{});
	const request: Request = .{ .action = .delete, .paths = &.{ "~/box/a.txt", "~/box/dir" } };
	const refused = try bench.files.plan(request, a);
	try std.testing.expect(refused.risky);
	try std.testing.expectError(error.NeedsConfirm, bench.files.apply(refused.id, false, a));
	try std.testing.expect(bench.has("a.txt") and bench.has("dir/deep/b.txt"));
	const made = try bench.files.plan(request, a);
	const result = try bench.files.apply(made.id, true, a);
	try std.testing.expectEqual(@as(usize, 2), result.done);
	try std.testing.expectEqual(@as(u64, 0), result.undo);
	try std.testing.expect(!bench.has("a.txt") and !bench.has("dir") and bench.has("kept.txt"));
	try std.testing.expectError(error.NothingToUndo, bench.undo());

	_ = try bench.go(.{ .action = .trash, .paths = &.{"~/box/kept.txt"} });
	var items: std.ArrayList(trashmod.Item) = .empty;
	try trashmod.list(std.testing.io, a, bench.files.trash, "", &items);
	const gone = try bench.files.plan(.{ .action = .delete, .paths = &.{items.items[0].file} }, a);
	try std.testing.expectEqual(@as(usize, 1), (try bench.files.apply(gone.id, true, a)).done);
	const info = try join(a, bench.files.trash, "info");
	var dir = try Io.Dir.cwd().openDir(std.testing.io, info, .{ .iterate = true });
	defer dir.close(std.testing.io);
	var names = dir.iterate();
	try std.testing.expect(try names.next(std.testing.io) == null);

	const home = try bench.files.plan(.{ .action = .delete, .paths = &.{ "~", "/usr/bin/env" } }, a);
	try std.testing.expectEqual(@as(usize, 0), home.steps.items.len);
}

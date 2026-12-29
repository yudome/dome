const std = @import("std");
const sortmod = @import("../lib/sort.zig");
const linux = std.os.linux;
const codec = @import("../lib/store/record.zig");
const segments = @import("../lib/store/segment.zig");
const terms = @import("../lib/text/terms.zig");
const loopmod = @import("loop.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Journal = codec.Journal;
const Segment = segments.Segment;
const Index = segments.Index;

pub const Record = codec.Record;
pub const Kind = codec.Kind;

const max_overlay = 1024;
const soft_overlay = 768;
const soft_bytes = 4 << 20;
pub const max_results = 200;
const max_query_terms = 16;

const Generation = struct {
	refs: std.atomic.Value(u32) = .init(1),
	number: u64,
	segment: Segment,
	index: Index,
	arena: std.heap.ArenaAllocator,
	slots: []Record,
	len: std.atomic.Value(usize) = .init(0),

	fn release(self: *Generation) void {
		if (self.refs.fetchSub(1, .acq_rel) != 1) return;
		self.segment.close();
		self.index.close();
		const allocator = self.arena.child_allocator;
		self.arena.deinit();
		allocator.destroy(self);
	}

	fn push(self: *Generation, records: []const Record) !void {
		const len = self.len.load(.monotonic);
		if (records.len > self.slots.len - len) return error.Busy;
		for (records, self.slots[len..][0..records.len]) |record, *slot| slot.* = try own(record, self.arena.allocator());
		self.len.store(len + records.len, .release);
	}
};

pub fn own(record: Record, allocator: Allocator) !Record {
	var copy = record;
	inline for (.{ "app", "source", "title", "text", "body" }) |name| @field(copy, name) = try allocator.dupe(u8, @field(record, name));
	return copy;
}

pub const View = struct {
	generation: *Generation,
	recent: []const Record,

	pub fn release(self: View) void {
		self.generation.release();
	}

	fn newest(self: View, id: u64) ?Record {
		var at = self.recent.len;
		while (at > 0) {
			at -= 1;
			if (self.recent[at].id == id) return self.recent[at];
		}
		return null;
	}

	pub fn get(self: View, id: u64) !?Record {
		if (self.newest(id)) |record| return if (record.deleted) null else record;
		return try self.generation.segment.at(self.generation.segment.find(id) orelse return null);
	}

	pub fn bySource(self: View, source: []const u8) !?Record {
		var at = self.recent.len;
		while (at > 0) {
			at -= 1;
			const record = self.recent[at];
			if (std.mem.eql(u8, record.source, source) and !record.deleted and self.current(at)) return record;
		}
		const found = self.generation.index.find(segments.sourceKey(source));
		for (0..found.len()) |position| {
			const record = try self.generation.segment.at(found.at(position));
			if (std.mem.eql(u8, record.source, source) and self.newest(record.id) == null) return record;
		}
		return null;
	}

	fn current(self: View, at: usize) bool {
		for (self.recent[at + 1 ..]) |later| if (later.id == self.recent[at].id) return false;
		return true;
	}

	pub const Each = struct {
		view: View,
		latest: std.AutoHashMapUnmanaged(u64, usize),
		order: []const u64,
		base: usize = 0,
		extra: usize = 0,

		pub fn next(self: *Each) !?Record {
			const segment = self.view.generation.segment;
			while (true) {
				const base_id = if (self.base < segment.count) segment.idAt(self.base) else std.math.maxInt(u64);
				const extra_id = if (self.extra < self.order.len) self.order[self.extra] else std.math.maxInt(u64);
				if (base_id == extra_id and base_id == std.math.maxInt(u64)) return null;
				if (base_id < extra_id) {
					self.base += 1;
					return try segment.at(self.base - 1);
				}
				self.base += @intFromBool(base_id == extra_id);
				self.extra += 1;
				const record = self.view.recent[self.latest.get(extra_id).?];
				if (!record.deleted) return record;
			}
		}
	};

	pub fn each(self: View, arena: Allocator) !Each {
		const latest = try self.overrides(arena);
		const order = try arena.alloc(u64, latest.count());
		var keys = latest.keyIterator();
		for (order) |*id| id.* = keys.next().?.*;
		std.mem.sortUnstable(u64, order, {}, std.sort.asc(u64));
		return .{ .view = self, .latest = latest, .order = order };
	}

	fn overrides(self: View, arena: Allocator) !std.AutoHashMapUnmanaged(u64, usize) {
		var latest: std.AutoHashMapUnmanaged(u64, usize) = .empty;
		try latest.ensureTotalCapacity(arena, @intCast(self.recent.len));
		for (self.recent, 0..) |record, at| latest.putAssumeCapacity(record.id, at);
		return latest;
	}

	pub fn search(self: View, arena: Allocator, query: []const u8, filter: Filter) ![]Hit {
		var keys: [max_query_terms]u64 = undefined;
		var words: [max_query_terms][]const u8 = undefined;
		var count: usize = 0;
		var walk = terms.of(query);
		next: while (walk.next()) |word| {
			if (count == max_query_terms) break;
			for (words[0..count]) |seen| if (std.mem.eql(u8, seen, word)) continue :next;
			words[count] = try arena.dupe(u8, word);
			keys[count] = segments.termKey(word);
			count += 1;
		}
		var top: Top = .{ .limit = @min(filter.limit, max_results) };
		if (count == 0 or top.limit == 0) return &.{};

		const segment = self.generation.segment;
		const latest = try self.overrides(arena);
		const total: f32 = @floatFromInt(segment.count + self.recent.len);
		var weight: [max_query_terms]f32 = undefined;
		const scores = try arena.alloc(f32, segment.count);
		@memset(scores, 0);
		for (keys[0..count], weight[0..count]) |key, *idf| {
			const found = self.generation.index.find(key);
			idf.* = @log(1 + total / @as(f32, @floatFromInt(found.len() + 1)));
			for (0..found.len()) |position| {
				const ordinal = found.at(position);
				if (ordinal >= scores.len) return error.Corrupt;
				scores[ordinal] += idf.* + full_match / @as(f32, @floatFromInt(count));
			}
		}
		for (scores, 0..) |score, ordinal| {
			if (score == 0 or !top.wants(score)) continue;
			const record = try segment.at(ordinal);
			if (latest.contains(record.id) or !filter.accepts(record)) continue;
			try top.add(arena, .{ .record = record, .score = score });
		}
		var values = latest.valueIterator();
		while (values.next()) |at| {
			const record = self.recent[at.*];
			if (record.deleted or !filter.accepts(record)) continue;
			var score: f32 = 0;
			for (words[0..count], weight[0..count]) |word, idf| {
				if (mentions(record, word)) score += idf + full_match / @as(f32, @floatFromInt(count));
			}
			if (score > 0 and top.wants(score)) try top.add(arena, .{ .record = record, .score = score });
		}
		return top.hits.items;
	}

	pub fn timeline(self: View, arena: Allocator, filter: Filter) ![]Record {
		const limit = @min(filter.limit, max_results);
		const segment = self.generation.segment;
		const index = self.generation.index;
		const latest = try self.overrides(arena);
		var out: std.ArrayList(Record) = .empty;
		var values = latest.valueIterator();
		while (values.next()) |at| {
			const record = self.recent[at.*];
			if (!record.deleted and filter.accepts(record)) try out.append(arena, record);
		}
		var taken: usize = 0;
		var position: usize = segment.count;
		if (filter.session != 0) {
			var low: usize = 0;
			while (low < position) {
				const middle = low + (position - low) / 2;
				if ((try segment.at(index.bySession(middle))).session <= filter.session) low = middle + 1 else position = middle;
			}
		}
		while (position > 0 and taken < limit) {
			position -= 1;
			const record = try segment.at(if (filter.session != 0) index.bySession(position) else index.byTime(position));
			if (filter.session != 0 and record.session != filter.session) break;
			if (latest.contains(record.id) or !filter.accepts(record)) continue;
			try out.append(arena, record);
			taken += 1;
		}
		sortmod.stable(Record, out.items, {}, struct {
			fn later(_: void, a: Record, b: Record) bool {
				return if (a.at_ms == b.at_ms) a.id > b.id else a.at_ms > b.at_ms;
			}
		}.later);
		return out.items[0..@min(limit, out.items.len)];
	}
};

const full_match = 1000;

fn mentions(record: Record, wanted: []const u8) bool {
	for (segments.indexed(record)) |text| {
		var words = terms.of(text);
		while (words.next()) |word| if (std.mem.eql(u8, word, wanted)) return true;
	}
	return false;
}

pub const Hit = struct { record: Record, score: f32 };

pub const Filter = struct {
	kinds: std.EnumSet(Kind) = .full,
	app: []const u8 = "",
	session: u64 = 0,
	before_ms: i64 = std.math.maxInt(i64),
	after_ms: i64 = std.math.minInt(i64),
	limit: usize = 20,

	pub const shown = std.EnumSet(Kind).full.differenceWith(.initOne(.marker));

	fn accepts(self: Filter, record: Record) bool {
		if (!self.kinds.contains(record.kind) or record.at_ms >= self.before_ms or record.at_ms < self.after_ms) return false;
		if (self.session != 0 and record.session != self.session) return false;
		return self.app.len == 0 or record.app.len == 0 or std.ascii.eqlIgnoreCase(self.app, record.app);
	}
};

const Top = struct {
	limit: usize,
	hits: std.ArrayList(Hit) = .empty,

	fn wants(self: *const Top, score: f32) bool {
		return self.hits.items.len < self.limit or score >= self.hits.items[self.hits.items.len - 1].score;
	}

	fn add(self: *Top, arena: Allocator, hit: Hit) !void {
		var at = self.hits.items.len;
		while (at > 0) : (at -= 1) {
			const other = self.hits.items[at - 1];
			if (other.score > hit.score or (other.score == hit.score and other.record.at_ms > hit.record.at_ms)) break;
		}
		try self.hits.insert(arena, at, hit);
		if (self.hits.items.len > self.limit) _ = self.hits.pop();
	}
};

pub const Store = struct {
	allocator: Allocator,
	io: Io,
	dir: Io.Dir,
	cache: Io.Dir,
	lock: Io.File,
	log: Io.File,
	log_end: u64,
	sequence: u64 = 0,
	next_id: u64,
	broken: bool = false,
	damaged: bool = false,
	purge: std.atomic.Value(bool) = .init(false),
	live: *Generation,
	state: Io.Mutex = .init,
	writing: Io.Mutex = .init,
	compacting: Io.Mutex = .init,
	loop: loopmod.Loop = .{ .interval_ms = 0 },

	pub fn open(io: Io, allocator: Allocator, path: []const u8, cache_path: []const u8) !*Store {
		var dir = try private(io, path);
		errdefer dir.close(io);
		var cache = try private(io, cache_path);
		errdefer cache.close(io);
		var lock = try dir.createFile(io, "LOCK", .{ .truncate = false, .permissions = @enumFromInt(0o600) });
		errdefer lock.close(io);
		if (!try lock.tryLock(io, .exclusive)) return error.StoreInUse;

		const manifest = readManifest(io, dir) catch |err| switch (err) {
			error.FileNotFound => try begin(io, allocator, dir),
			else => return err,
		};
		const self = try allocator.create(Store);
		errdefer allocator.destroy(self);
		const live = try load(io, allocator, dir, cache, manifest.generation, manifest.segment_sum);
		errdefer live.release();
		self.* = .{ .allocator = allocator, .io = io, .dir = dir, .cache = cache, .lock = lock, .log = undefined, .log_end = 0, .next_id = live.segment.next_id, .live = live };
		try self.recover();
		errdefer self.log.close(io);
		self.sweep();
		if (self.damaged) try self.compact();
		return self;
	}

	pub fn close(self: *Store) void {
		self.live.release();
		self.log.close(self.io);
		self.lock.close(self.io);
		self.dir.close(self.io);
		self.cache.close(self.io);
		self.allocator.destroy(self);
	}

	fn begin(io: Io, allocator: Allocator, dir: Io.Dir) !@TypeOf(codec.Manifest.decode("") catch unreachable) {
		var names = dir.iterate();
		while (try names.next(io)) |entry| {
			if (!std.mem.startsWith(u8, entry.name, "log-")) continue;
			if ((try dir.statFile(io, entry.name, .{})).size > Journal.header_len) return error.ManifestMissing;
		}
		const sum = try create(io, allocator, dir, 1, 1, null);
		try replaceManifest(io, dir, 1, sum);
		return .{ .generation = 1, .segment_sum = sum };
	}

	fn create(io: Io, allocator: Allocator, dir: Io.Dir, generation: u64, next_id: u64, source: ?View) !u64 {
		var name: Name = undefined;
		const sum = blk: {
			var writer: Segment.Writer = try .create(io, allocator, dir, named(&name, "seg", generation));
			defer writer.deinit();
			if (source) |from| {
				var arena: std.heap.ArenaAllocator = .init(allocator);
				defer arena.deinit();
				var records = try from.each(arena.allocator());
				while (try records.next()) |record| try writer.add(record);
			}
			break :blk try writer.finish(generation, next_id);
		};
		var log = try dir.createFile(io, named(&name, "log", generation), .{ .truncate = true, .permissions = @enumFromInt(0o600) });
		defer log.close(io);
		try log.writePositionalAll(io, &Journal.header(generation), 0);
		try log.sync(io);
		return sum;
	}

	fn load(io: Io, allocator: Allocator, dir: Io.Dir, cache: Io.Dir, number: u64, sum: u64) !*Generation {
		var name: Name = undefined;
		const segment = try Segment.open(io, dir, named(&name, "seg", number), number, sum);
		errdefer segment.close();
		const index_name = named(&name, "idx", number);
		const index = Index.open(io, cache, index_name, segment) catch blk: {
			try Index.build(io, allocator, cache, index_name, segment);
			break :blk try Index.open(io, cache, index_name, segment);
		};
		errdefer index.close();
		const self = try allocator.create(Generation);
		errdefer allocator.destroy(self);
		self.* = .{ .number = number, .segment = segment, .index = index, .arena = .init(allocator), .slots = undefined };
		errdefer self.arena.deinit();
		self.slots = try self.arena.allocator().alloc(Record, max_overlay);
		return self;
	}

	fn recover(self: *Store) !void {
		var name: Name = undefined;
		self.log = try self.dir.openFile(self.io, named(&name, "log", self.live.number), .{ .mode = .read_write });
		errdefer self.log.close(self.io);
		const size: usize = @intCast((try self.log.stat(self.io)).size);
		const bytes = try self.allocator.alloc(u8, size);
		defer self.allocator.free(bytes);
		if (try self.log.readPositionalAll(self.io, bytes, 0) != size) return error.Corrupt;
		try Journal.check(bytes, self.live.number);

		var at: usize = Journal.header_len;
		while (at < size) {
			var batch = Journal.read(bytes, at, self.live.number) orelse blk: {
				const later = Journal.find(bytes, at + 1, self.live.number) orelse break;
				self.damaged = true;
				break :blk later;
			};
			at = batch.end;
			self.sequence = @max(self.sequence, batch.sequence);
			while (try batch.next()) |record| {
				self.next_id = @max(self.next_id, record.id + 1);
				if (record.deleted) self.purge.store(true, .monotonic);
				try self.live.push(&.{record});
			}
		}
		self.log_end = at;
		if (at < size) {
			try self.log.setLength(self.io, at);
			try self.log.sync(self.io);
		}
	}

	pub fn view(self: *Store) View {
		self.state.lockUncancelable(self.io);
		defer self.state.unlock(self.io);
		_ = self.live.refs.fetchAdd(1, .monotonic);
		return .{ .generation = self.live, .recent = self.live.slots[0..self.live.len.load(.acquire)] };
	}

	pub fn commit(self: *Store, records: []Record) !void {
		if (records.len == 0) return;
		if (records.len > max_overlay / 4) return error.BatchTooLarge;
		for (0..8) |_| {
			self.append(records) catch |err| {
				if (err != error.Busy) return err;
				try self.compact();
				continue;
			};
			return;
		}
		return error.Busy;
	}

	fn append(self: *Store, records: []Record) !void {
		self.writing.lockUncancelable(self.io);
		defer self.writing.unlock(self.io);
		if (self.broken) return error.StoreFailed;
		const live = self.live;
		const len = live.len.load(.monotonic);
		if (records.len > live.slots.len - len) return error.Busy;

		const now: View = .{ .generation = live, .recent = live.slots[0..len] };
		var next_id = self.next_id;
		for (records, 0..) |*record, position| {
			if (record.id != 0) {
				if (try now.get(record.id) == null) return error.NoRecord;
				continue;
			}
			if (record.source.len > 0) {
				for (records[0..position]) |earlier| if (std.mem.eql(u8, earlier.source, record.source)) {
					record.id = earlier.id;
				};
				if (record.id == 0) if (try now.bySource(record.source)) |known| {
					record.id = known.id;
				};
			}
			if (record.id == 0) {
				record.id = next_id;
				next_id += 1;
			}
		}

		var bytes: std.ArrayList(u8) = .empty;
		defer bytes.deinit(self.allocator);
		try Journal.batch(&bytes, self.allocator, live.number, self.sequence + 1, records);
		const owned = try live.arena.allocator().alloc(Record, records.len);
		for (records, owned) |record, *copy| copy.* = try own(record, live.arena.allocator());

		self.log.writePositionalAll(self.io, bytes.items, self.log_end) catch |err| {
			self.rollback();
			return err;
		};
		self.log.sync(self.io) catch |err| {
			self.rollback();
			self.broken = true;
			return err;
		};
		self.log_end += bytes.items.len;
		self.sequence += 1;
		self.next_id = next_id;
		@memcpy(live.slots[len..][0..owned.len], owned);
		live.len.store(len + owned.len, .release);
		for (records) |record| if (record.deleted) self.purge.store(true, .monotonic);
		if (self.due()) self.loop.wake();
	}

	fn rollback(self: *Store) void {
		self.log.setLength(self.io, self.log_end) catch {
			self.broken = true;
		};
	}

	fn due(self: *Store) bool {
		return self.purge.load(.monotonic) or self.live.len.load(.monotonic) >= soft_overlay or self.log_end >= soft_bytes;
	}

	pub fn forget(self: *Store, ids: []const u64) !void {
		var arena: std.heap.ArenaAllocator = .init(self.allocator);
		defer arena.deinit();
		const records = try arena.allocator().alloc(Record, ids.len);
		for (ids, records) |id, *record| record.* = .{ .id = id, .kind = .marker, .deleted = true };
		try self.commit(records);
	}

	pub fn work(self: *Store) void {
		self.loop.runQueue(Store, self, tidy);
	}

	fn tidy(self: *Store) void {
		self.writing.lockUncancelable(self.io);
		const needed = self.due();
		self.writing.unlock(self.io);
		if (needed) self.compact() catch |err| std.debug.print("store: compact {s}\n", .{@errorName(err)});
	}

	pub fn compact(self: *Store) !void {
		self.compacting.lockUncancelable(self.io);
		defer self.compacting.unlock(self.io);

		self.writing.lockUncancelable(self.io);
		const from = self.view();
		const next_id = self.next_id;
		const purging = self.purge.swap(false, .monotonic);
		self.writing.unlock(self.io);
		defer from.release();
		errdefer if (purging) self.purge.store(true, .monotonic);

		const number = from.generation.number + 1;
		errdefer self.discard(number);
		const sum = try create(self.io, self.allocator, self.dir, number, next_id, from);
		const fresh = try load(self.io, self.allocator, self.dir, self.cache, number, sum);
		errdefer fresh.release();
		var name: Name = undefined;
		var log = try self.dir.openFile(self.io, named(&name, "log", number), .{ .mode = .read_write });
		errdefer log.close(self.io);

		self.writing.lockUncancelable(self.io);
		defer self.writing.unlock(self.io);
		if (self.broken) return error.StoreFailed;
		const late = self.live.slots[from.recent.len..self.live.len.load(.monotonic)];
		var end: u64 = Journal.header_len;
		if (late.len > 0) {
			var bytes: std.ArrayList(u8) = .empty;
			defer bytes.deinit(self.allocator);
			var at: usize = 0;
			while (at < late.len) : (at += 1) try Journal.batch(&bytes, self.allocator, number, self.sequence + 1 + at, late[at..][0..1]);
			try log.writePositionalAll(self.io, bytes.items, end);
			try log.sync(self.io);
			end += bytes.items.len;
			try fresh.push(late);
		}
		try replaceManifest(self.io, self.dir, number, sum);

		self.log.close(self.io);
		self.log = log;
		self.log_end = end;
		self.sequence += late.len;
		self.damaged = false;
		self.state.lockUncancelable(self.io);
		const old = self.live;
		self.live = fresh;
		self.state.unlock(self.io);
		old.release();
		self.discard(number - 1);
	}

	fn discard(self: *Store, number: u64) void {
		var name: Name = undefined;
		self.dir.deleteFile(self.io, named(&name, "seg", number)) catch {};
		self.dir.deleteFile(self.io, named(&name, "log", number)) catch {};
		self.cache.deleteFile(self.io, named(&name, "idx", number)) catch {};
	}

	fn sweep(self: *Store) void {
		for ([_]Io.Dir{ self.dir, self.cache }) |dir| {
			var names = dir.iterate();
			while (names.next(self.io) catch null) |entry| {
				const prefix = for ([_][]const u8{ "seg-", "log-", "idx-" }) |item| {
					if (std.mem.startsWith(u8, entry.name, item)) break item;
				} else continue;
				const number = std.fmt.parseInt(u64, std.fs.path.stem(entry.name)[prefix.len..], 10) catch continue;
				if (number != self.live.number) dir.deleteFile(self.io, entry.name) catch {};
			}
		}
	}

	pub fn stats(self: *Store, writer: *Io.Writer) !void {
		const now = self.view();
		defer now.release();
		try writer.print("{{\"generation\":{d},\"stored\":{d},\"journal\":{d},\"bytes\":{d}}}", .{ now.generation.number, now.generation.segment.count, now.recent.len, now.generation.segment.mapped.len });
	}
};

const Name = [32]u8;

fn named(buffer: *Name, kind: []const u8, number: u64) []const u8 {
	return std.fmt.bufPrint(buffer, "{s}-{d}.yud", .{ kind, number }) catch unreachable;
}

fn private(io: Io, path: []const u8) !Io.Dir {
	_ = try Io.Dir.cwd().createDirPathStatus(io, path, @enumFromInt(0o700));
	var dir = try Io.Dir.cwd().openDir(io, path, .{ .iterate = true });
	errdefer dir.close(io);
	if (linux.errno(linux.fchmod(dir.handle, 0o700)) != .SUCCESS) return error.AccessDenied;
	return dir;
}

fn readManifest(io: Io, dir: Io.Dir) !@TypeOf(codec.Manifest.decode("") catch unreachable) {
	var file = try dir.openFile(io, "MANIFEST", .{});
	defer file.close(io);
	var bytes: [codec.Manifest.len + 1]u8 = undefined;
	return codec.Manifest.decode(bytes[0..try file.readPositionalAll(io, &bytes, 0)]);
}

fn replaceManifest(io: Io, dir: Io.Dir, generation: u64, sum: u64) !void {
	try syncDir(dir);
	{
		var file = try dir.createFile(io, "MANIFEST.tmp", .{ .truncate = true, .permissions = @enumFromInt(0o600) });
		defer file.close(io);
		try file.writePositionalAll(io, &codec.Manifest.encode(generation, sum), 0);
		try file.sync(io);
	}
	try dir.rename("MANIFEST.tmp", dir, "MANIFEST", io);
	syncDir(dir) catch {};
}

fn syncDir(dir: Io.Dir) !void {
	if (linux.errno(linux.fsync(dir.handle)) != .SUCCESS) return error.InputOutput;
}

const Bench = struct {
	tmp: std.testing.TmpDir,
	arena: std.heap.ArenaAllocator,
	path: []const u8,
	cache: []const u8,

	fn init() !Bench {
		var self: Bench = .{ .tmp = std.testing.tmpDir(.{}), .arena = .init(std.testing.allocator), .path = "", .cache = "" };
		self.path = try std.fmt.allocPrint(self.arena.allocator(), ".zig-cache/tmp/{s}/store", .{self.tmp.sub_path});
		self.cache = try std.fmt.allocPrint(self.arena.allocator(), ".zig-cache/tmp/{s}/cache", .{self.tmp.sub_path});
		return self;
	}

	fn deinit(self: *Bench) void {
		self.arena.deinit();
		self.tmp.cleanup();
	}

	fn open(self: *Bench) !*Store {
		return Store.open(std.testing.io, std.testing.allocator, self.path, self.cache);
	}

	fn read(self: *Bench, name: []const u8) ![]u8 {
		const path = try std.fmt.allocPrint(self.arena.allocator(), "store/{s}", .{name});
		return self.tmp.dir.readFileAlloc(std.testing.io, path, self.arena.allocator(), .unlimited);
	}

	fn write(self: *Bench, name: []const u8, bytes: []const u8) !void {
		const path = try std.fmt.allocPrint(self.arena.allocator(), "store/{s}", .{name});
		try self.tmp.dir.writeFile(std.testing.io, .{ .sub_path = path, .data = bytes });
	}
};

fn add(store: *Store, record: Record) !u64 {
	var one = [_]Record{record};
	try store.commit(&one);
	return one[0].id;
}

fn matches(store: *Store, query: []const u8, filter: Filter) !usize {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const now = store.view();
	defer now.release();
	return (try now.search(arena.allocator(), query, filter)).len;
}

test "records survive restart and compaction, by id, time, session, words and app" {
	var bench = try Bench.init();
	defer bench.deinit();
	var store = try bench.open();
	const first = try add(store, .{ .kind = .message, .session = 7, .at_ms = 10, .text = "Organiza las DESCARGAS" });
	const second = try add(store, .{ .kind = .lesson, .at_ms = 5, .app = "foot", .source = "md:paste", .title = "paste", .text = "use ctrl shift v" });
	try std.testing.expectEqual(second, try add(store, .{ .kind = .lesson, .at_ms = 6, .app = "foot", .source = "md:paste", .title = "paste", .text = "use the menu" }));
	for (0..3) |round| {
		if (round == 1) try store.compact();
		if (round == 2) {
			store.close();
			store = try bench.open();
			_ = try add(store, .{ .id = first, .kind = .message, .session = 7, .at_ms = 10, .text = "organiza descargas" });
		}
		var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
		defer arena.deinit();
		const now = store.view();
		defer now.release();
		try std.testing.expectEqual(@as(usize, 1), try matches(store, "descargas", .{}));
		try std.testing.expectEqual(@as(usize, 0), try matches(store, "ctrl", .{}));
		try std.testing.expectEqual(@as(usize, 1), try matches(store, "menu", .{ .app = "Foot" }));
		try std.testing.expectEqual(@as(usize, 0), try matches(store, "menu", .{ .app = "helium" }));
		const line = try now.timeline(arena.allocator(), .{});
		try std.testing.expectEqual(first, line[0].id);
		try std.testing.expectEqual(second, line[1].id);
		const talk = try now.timeline(arena.allocator(), .{ .session = 7 });
		try std.testing.expectEqual(@as(usize, 1), talk.len);
		try std.testing.expectEqualStrings("use the menu", (try now.get(second)).?.text);
	}
	var stranger = [_]Record{.{ .id = 99, .kind = .message }};
	try std.testing.expectError(error.NoRecord, store.commit(&stranger));
	try std.testing.expectError(error.StoreInUse, bench.open());
	const stat = try bench.tmp.dir.statFile(std.testing.io, "store", .{});
	try std.testing.expectEqual(@as(u32, 0o700), @as(u32, @intCast(@intFromEnum(stat.permissions))) & 0o777);
	const manifest = try bench.tmp.dir.statFile(std.testing.io, "store/MANIFEST", .{});
	try std.testing.expectEqual(@as(u32, 0o600), @as(u32, @intCast(@intFromEnum(manifest.permissions))) & 0o777);
	store.close();
}

test "a journal cut anywhere keeps exactly the finished batches" {
	var bench = try Bench.init();
	defer bench.deinit();
	const store = try bench.open();
	var ends: [4]u64 = undefined;
	ends[0] = store.log_end;
	for (ends[1..]) |*end| {
		var pair = [_]Record{ .{ .kind = .message, .text = "left" }, .{ .kind = .message, .text = "right" } };
		try store.commit(&pair);
		end.* = store.log_end;
	}
	store.close();
	const whole = try bench.read("log-1.yud");
	var cut: usize = Journal.header_len;
	while (cut <= whole.len) : (cut += 7) {
		try bench.write("log-1.yud", whole[0..cut]);
		const again = try bench.open();
		defer again.close();
		var batches: usize = 0;
		for (ends[1..]) |end| batches += @intFromBool(cut >= end);
		try std.testing.expectEqual(batches * 2, again.live.len.load(.monotonic));
		try std.testing.expectEqual(ends[batches], again.log_end);
		try std.testing.expectEqual(batches * 2 + 1, try add(again, .{ .kind = .message, .text = "next" }));
	}
}

test "damage in the middle loses only its own batch and never a deletion's effect on others" {
	var bench = try Bench.init();
	defer bench.deinit();
	const store = try bench.open();
	_ = try add(store, .{ .kind = .message, .text = "alpha" });
	const middle: usize = @intCast(store.log_end);
	_ = try add(store, .{ .kind = .message, .text = "beta" });
	_ = try add(store, .{ .kind = .message, .text = "gamma" });
	store.close();
	const bytes = try bench.read("log-1.yud");
	codec.put(u64, bytes, middle + 8, std.math.maxInt(u64));
	try bench.write("log-1.yud", bytes);
	const again = try bench.open();
	defer again.close();
	try std.testing.expectEqual(@as(usize, 1), try matches(again, "alpha", .{}));
	try std.testing.expectEqual(@as(usize, 0), try matches(again, "beta", .{}));
	try std.testing.expectEqual(@as(usize, 1), try matches(again, "gamma", .{}));
	try std.testing.expectEqual(@as(u64, 2), again.live.number);
}

test "a damaged or newer store is refused and left as it was" {
	var bench = try Bench.init();
	defer bench.deinit();
	const store = try bench.open();
	_ = try add(store, .{ .kind = .message, .text = "kept" });
	try store.compact();
	store.close();
	const segment = try bench.read("seg-2.yud");
	segment[80] ^= 1;
	try bench.write("seg-2.yud", segment);
	try std.testing.expectError(error.Corrupt, bench.open());
	segment[80] ^= 1;
	try bench.write("seg-2.yud", segment);

	const manifest = try bench.read("MANIFEST");
	const newer = try bench.arena.allocator().dupe(u8, manifest);
	codec.put(u32, newer, 8, codec.version + 1);
	codec.put(u64, newer, 32, std.hash.XxHash3.hash(0, newer[0..32]));
	try bench.write("MANIFEST", newer);
	try std.testing.expectError(error.NewerStore, bench.open());
	try bench.write("MANIFEST", manifest);

	try bench.tmp.dir.deleteTree(std.testing.io, "cache");
	const again = try bench.open();
	defer again.close();
	try std.testing.expectEqual(@as(usize, 1), try matches(again, "kept", .{}));
}

test "a full disk fails the write, keeps the rest and recovers" {
	var bench = try Bench.init();
	defer bench.deinit();
	const store = try bench.open();
	defer store.close();
	_ = try add(store, .{ .kind = .message, .text = "before" });
	const end = store.log_end;

	const old_limit = try std.posix.getrlimit(.FSIZE);
	var ignored: std.posix.Sigaction = undefined;
	std.posix.sigaction(.XFSZ, &.{ .handler = .{ .handler = std.posix.SIG.IGN }, .mask = std.posix.sigemptyset(), .flags = 0 }, &ignored);
	try std.posix.setrlimit(.FSIZE, .{ .cur = end + 40, .max = old_limit.max });
	const failed = add(store, .{ .kind = .message, .text = "too much for this disk" });
	try std.posix.setrlimit(.FSIZE, .{ .cur = 48, .max = old_limit.max });
	const squeezed = store.compact();
	try std.posix.setrlimit(.FSIZE, old_limit);
	std.posix.sigaction(.XFSZ, &ignored, null);

	try std.testing.expect(std.meta.isError(failed));
	try std.testing.expect(std.meta.isError(squeezed));
	try std.testing.expectEqual(end, (try store.log.stat(std.testing.io)).size);
	try std.testing.expectEqual(@as(u64, 2), try add(store, .{ .kind = .message, .text = "after" }));
	try store.compact();
	try std.testing.expectEqual(@as(usize, 1), try matches(store, "before", .{}));
	try std.testing.expectEqual(@as(usize, 0), try matches(store, "much", .{}));
}

test "forgetting hides at once, erases on compaction and never reuses the id" {
	var bench = try Bench.init();
	defer bench.deinit();
	var store = try bench.open();
	const id = try add(store, .{ .kind = .message, .text = "xyzzyprivate" });
	try store.compact();
	const reader = store.view();
	try store.forget(&.{id});
	try std.testing.expectEqual(@as(usize, 0), try matches(store, "xyzzyprivate", .{}));
	try store.compact();
	try std.testing.expectEqualStrings("xyzzyprivate", (try reader.get(id)).?.text);
	reader.release();
	var names = store.dir.iterate();
	while (try names.next(std.testing.io)) |entry| {
		try std.testing.expect(std.mem.indexOf(u8, try bench.read(entry.name), "xyzzyprivate") == null);
	}
	store.close();
	store = try bench.open();
	defer store.close();
	try std.testing.expectEqual(id + 1, try add(store, .{ .kind = .message, .text = "new" }));
}

test "writers, readers and compaction share the store without losing a record" {
	var bench = try Bench.init();
	defer bench.deinit();
	const store = try bench.open();
	defer store.close();
	const Worker = struct {
		fn write(target: *Store, failures: *std.atomic.Value(u32)) void {
			for (0..150) |_| {
				_ = add(target, .{ .kind = .message, .text = "shared word" }) catch {
					_ = failures.fetchAdd(1, .monotonic);
				};
				_ = matches(target, "shared", .{}) catch {
					_ = failures.fetchAdd(1, .monotonic);
				};
			}
		}
	};
	var failures: std.atomic.Value(u32) = .init(0);
	var threads: [3]std.Thread = undefined;
	for (&threads) |*thread| thread.* = try std.Thread.spawn(.{}, Worker.write, .{ store, &failures });
	for (0..10) |_| try store.compact();
	for (threads) |thread| thread.join();
	try std.testing.expectEqual(@as(u32, 0), failures.load(.monotonic));
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const now = store.view();
	defer now.release();
	var records = try now.each(arena.allocator());
	var count: u64 = 0;
	while (try records.next()) |record| {
		count += 1;
		try std.testing.expectEqual(count, record.id);
	}
	try std.testing.expectEqual(@as(u64, 450), count);
}

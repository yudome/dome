const std = @import("std");
const codec = @import("record.zig");
const terms = @import("../text/terms.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Hash = std.hash.XxHash3;
const Record = codec.Record;
const get = codec.get;
const put = codec.put;

const Mapped = []align(std.heap.page_size_min) const u8;

fn lowerBound(count: usize, target: u64, context: anytype, comptime at: fn (@TypeOf(context), usize) u64) usize {
	var low: usize = 0;
	var high = count;
	while (low < high) {
		const middle = low + (high - low) / 2;
		if (at(context, middle) < target) low = middle + 1 else high = middle;
	}
	return low;
}

pub fn map(io: Io, dir: Io.Dir, name: []const u8) !Mapped {
	var file = try dir.openFile(io, name, .{});
	defer file.close(io);
	const size = (try file.stat(io)).size;
	if (size == 0) return error.Corrupt;
	return std.posix.mmap(null, @intCast(size), .{ .READ = true }, .{ .TYPE = .PRIVATE }, file.handle, 0);
}

pub const Sink = struct {
	file: Io.File,
	io: Io,
	allocator: Allocator,
	at: u64,
	hash: Hash = .init(0),
	pending: std.ArrayList(u8) = .empty,

	pub fn create(io: Io, allocator: Allocator, dir: Io.Dir, name: []const u8, start: u64) !Sink {
		return .{ .file = try dir.createFile(io, name, .{ .truncate = true, .permissions = @enumFromInt(0o600) }), .io = io, .allocator = allocator, .at = start };
	}

	pub fn deinit(self: *Sink) void {
		self.pending.deinit(self.allocator);
		self.file.close(self.io);
	}

	pub fn int(self: *Sink, comptime T: type, value: T) !void {
		var bytes: [@sizeOf(T)]u8 = undefined;
		put(T, &bytes, 0, value);
		try self.pending.appendSlice(self.allocator, &bytes);
		try self.spill(1 << 18);
	}

	pub fn spill(self: *Sink, over: usize) !void {
		if (self.pending.items.len <= over) return;
		self.hash.update(self.pending.items);
		try self.file.writePositionalAll(self.io, self.pending.items, self.at);
		self.at += self.pending.items.len;
		self.pending.clearRetainingCapacity();
	}

	pub fn finish(self: *Sink, header: []const u8) !void {
		try self.file.writePositionalAll(self.io, header, 0);
		try self.file.sync(self.io);
	}
};

pub const Segment = struct {
	mapped: Mapped,
	count: u32,
	next_id: u64,
	table: usize,
	sum: u64,

	const magic = "YUDSEG\x00\x00";
	const header_len = 64;
	const row = 24;

	pub const Writer = struct {
		sink: Sink,
		rows: std.ArrayList([3]u64) = .empty,

		pub fn create(io: Io, allocator: Allocator, dir: Io.Dir, name: []const u8) !Writer {
			return .{ .sink = try .create(io, allocator, dir, name, header_len) };
		}

		pub fn deinit(self: *Writer) void {
			self.rows.deinit(self.sink.allocator);
			self.sink.deinit();
		}

		pub fn add(self: *Writer, record: Record) !void {
			std.debug.assert(self.rows.items.len == 0 or self.rows.items[self.rows.items.len - 1][0] < record.id);
			try self.rows.append(self.sink.allocator, .{ record.id, self.sink.at + self.sink.pending.items.len, record.size() });
			try record.append(&self.sink.pending, self.sink.allocator);
			try self.sink.spill(1 << 18);
		}

		pub fn finish(self: *Writer, generation: u64, next_id: u64) !u64 {
			const table = self.sink.at + self.sink.pending.items.len;
			for (self.rows.items) |entry| for (entry) |value| try self.sink.int(u64, value);
			try self.sink.spill(0);
			const sum = self.sink.hash.final();
			var header: [header_len]u8 = @splat(0);
			@memcpy(header[0..8], magic);
			put(u32, &header, 8, codec.version);
			put(u32, &header, 12, @intCast(self.rows.items.len));
			put(u64, &header, 16, generation);
			put(u64, &header, 24, next_id);
			put(u64, &header, 32, table);
			put(u64, &header, 40, sum);
			put(u64, &header, 56, Hash.hash(0, header[0..56]));
			try self.sink.finish(&header);
			return sum;
		}
	};

	pub fn open(io: Io, dir: Io.Dir, name: []const u8, generation: u64, expected_sum: u64) !Segment {
		const mapped = try map(io, dir, name);
		errdefer std.posix.munmap(mapped);
		if (mapped.len < header_len or !std.mem.eql(u8, mapped[0..8], magic)) return error.Corrupt;
		if (get(u64, mapped, 56) != Hash.hash(0, mapped[0..56])) return error.Corrupt;
		if (get(u32, mapped, 8) > codec.version) return error.NewerStore;
		const self: Segment = .{ .mapped = mapped, .count = get(u32, mapped, 12), .next_id = get(u64, mapped, 24), .table = @intCast(get(u64, mapped, 32)), .sum = get(u64, mapped, 40) };
		if (get(u64, mapped, 16) != generation or self.sum != expected_sum) return error.Corrupt;
		if (self.table < header_len or self.table > mapped.len or mapped.len - self.table != @as(usize, self.count) * row) return error.Corrupt;
		if (Hash.hash(0, mapped[header_len..]) != self.sum) return error.Corrupt;
		return self;
	}

	pub fn close(self: Segment) void {
		std.posix.munmap(self.mapped);
	}

	pub fn idAt(self: Segment, ordinal: usize) u64 {
		return get(u64, self.mapped, self.table + ordinal * row);
	}

	pub fn at(self: Segment, ordinal: usize) !Record {
		const entry = self.table + ordinal * row;
		const start = get(u64, self.mapped, entry + 8);
		const len = get(u64, self.mapped, entry + 16);
		if (start > self.table or len > self.table - start) return error.Corrupt;
		return .decode(self.mapped[@intCast(start)..][0..@intCast(len)]);
	}

	pub fn find(self: Segment, id: u64) ?usize {
		const index = lowerBound(self.count, id, self, Segment.idAt);
		return if (index < self.count and self.idAt(index) == id) index else null;
	}
};

pub fn termKey(term: []const u8) u64 {
	return Hash.hash(1, term);
}

pub fn sourceKey(source: []const u8) u64 {
	return Hash.hash(2, source);
}

pub fn indexed(record: Record) [2][]const u8 {
	return .{ record.title, record.text };
}

pub const Index = struct {
	mapped: Mapped,
	count: u32,
	keys: u32,
	postings: usize,

	const magic = "YUDIDX\x00\x00";
	const index_version: u32 = 1;
	const header_len = 48;
	const row = 16;

	pub fn build(io: Io, allocator: Allocator, dir: Io.Dir, name: []const u8, segment: Segment) !void {
		const Pair = struct { key: u64, ordinal: u32 };
		const Place = struct { session: u64, at: i64, ordinal: u32 };
		var pairs: std.ArrayList(Pair) = .empty;
		defer pairs.deinit(allocator);
		const places = try allocator.alloc(Place, segment.count);
		defer allocator.free(places);
		for (places, 0..) |*place, ordinal| {
			const record = try segment.at(ordinal);
			place.* = .{ .session = record.session, .at = record.at_ms, .ordinal = @intCast(ordinal) };
			if (record.source.len > 0) try pairs.append(allocator, .{ .key = sourceKey(record.source), .ordinal = @intCast(ordinal) });
			for (indexed(record)) |text| {
				var words = terms.of(text);
				while (words.next()) |word| try pairs.append(allocator, .{ .key = termKey(word), .ordinal = @intCast(ordinal) });
			}
		}
		std.mem.sortUnstable(Pair, pairs.items, {}, struct {
			fn less(_: void, a: Pair, b: Pair) bool {
				return if (a.key == b.key) a.ordinal < b.ordinal else a.key < b.key;
			}
		}.less);
		var kept: usize = 0;
		var keys: u32 = 0;
		for (pairs.items) |pair| {
			const same = kept > 0 and pairs.items[kept - 1].key == pair.key;
			if (same and pairs.items[kept - 1].ordinal == pair.ordinal) continue;
			keys += @intFromBool(!same);
			pairs.items[kept] = pair;
			kept += 1;
		}

		var sink: Sink = try .create(io, allocator, dir, name, header_len);
		defer sink.deinit();
		const Order = struct {
			fn time(_: void, a: Place, b: Place) bool {
				return if (a.at == b.at) a.ordinal < b.ordinal else a.at < b.at;
			}
			fn session(_: void, a: Place, b: Place) bool {
				return if (a.session == b.session) time({}, a, b) else a.session < b.session;
			}
		};
		std.mem.sortUnstable(Place, places, {}, Order.time);
		for (places) |place| try sink.int(u32, place.ordinal);
		std.mem.sortUnstable(Place, places, {}, Order.session);
		for (places) |place| try sink.int(u32, place.ordinal);
		var from: usize = 0;
		while (from < kept) {
			var to = from + 1;
			while (to < kept and pairs.items[to].key == pairs.items[from].key) to += 1;
			try sink.int(u64, pairs.items[from].key);
			try sink.int(u32, @intCast(from));
			try sink.int(u32, @intCast(to - from));
			from = to;
		}
		for (pairs.items[0..kept]) |pair| try sink.int(u32, pair.ordinal);
		try sink.spill(0);

		var header: [header_len]u8 = @splat(0);
		@memcpy(header[0..8], magic);
		put(u32, &header, 8, index_version);
		put(u32, &header, 12, segment.count);
		put(u64, &header, 16, segment.sum);
		put(u32, &header, 24, keys);
		put(u64, &header, 32, sink.hash.final());
		put(u64, &header, 40, Hash.hash(0, header[0..40]));
		try sink.finish(&header);
	}

	pub fn open(io: Io, dir: Io.Dir, name: []const u8, segment: Segment) !Index {
		const mapped = try map(io, dir, name);
		errdefer std.posix.munmap(mapped);
		if (mapped.len < header_len or !std.mem.eql(u8, mapped[0..8], magic) or get(u32, mapped, 8) != index_version) return error.Corrupt;
		if (get(u64, mapped, 40) != Hash.hash(0, mapped[0..40])) return error.Corrupt;
		if (get(u32, mapped, 12) != segment.count or get(u64, mapped, 16) != segment.sum) return error.Stale;
		if (get(u64, mapped, 32) != Hash.hash(0, mapped[header_len..])) return error.Corrupt;
		const keys = get(u32, mapped, 24);
		const postings = header_len + @as(usize, segment.count) * 8 + @as(usize, keys) * row;
		if (postings > mapped.len or (mapped.len - postings) % 4 != 0) return error.Corrupt;
		return .{ .mapped = mapped, .count = segment.count, .keys = keys, .postings = postings };
	}

	pub fn close(self: Index) void {
		std.posix.munmap(self.mapped);
	}

	pub fn byTime(self: Index, position: usize) u32 {
		return get(u32, self.mapped, header_len + position * 4);
	}

	pub fn bySession(self: Index, position: usize) u32 {
		return get(u32, self.mapped, header_len + (self.count + position) * 4);
	}

	pub const Postings = struct {
		bytes: []const u8,

		pub fn len(self: Postings) usize {
			return self.bytes.len / 4;
		}

		pub fn at(self: Postings, position: usize) u32 {
			return get(u32, self.bytes, position * 4);
		}
	};

	fn keyAt(self: Index, ordinal: usize) u64 {
		return get(u64, self.mapped, header_len + @as(usize, self.count) * 8 + ordinal * row);
	}

	pub fn find(self: Index, key: u64) Postings {
		const at = lowerBound(self.keys, key, self, Index.keyAt);
		if (at == self.keys or self.keyAt(at) != key) return .{ .bytes = &.{} };
		const entry = header_len + @as(usize, self.count) * 8 + at * row;
		const from = self.postings + @as(usize, get(u32, self.mapped, entry + 8)) * 4;
		return .{ .bytes = self.mapped[from..][0 .. @as(usize, get(u32, self.mapped, entry + 12)) * 4] };
	}
};

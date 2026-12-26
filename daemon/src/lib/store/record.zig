const std = @import("std");

const Allocator = std.mem.Allocator;
const Hash = std.hash.XxHash3;

pub const version: u32 = 1;
pub const max_record = 1 << 20;
pub const max_batch = 1 << 24;

pub const Kind = enum(u8) { session, message, action, observation, experience, pattern, preference, lesson, skill, usage, feedback, marker };

pub const Record = struct {
	id: u64 = 0,
	at_ms: i64 = 0,
	session: u64 = 0,
	schema: u16 = 1,
	zone_min: i16 = 0,
	kind: Kind,
	deleted: bool = false,
	app: []const u8 = "",
	source: []const u8 = "",
	title: []const u8 = "",
	text: []const u8 = "",
	body: []const u8 = "",

	const fixed = 32;
	const fields = .{ "app", "source", "title", "text", "body" };
	const head = fixed + fields.len * 4;

	pub fn size(self: Record) usize {
		var total: usize = head;
		inline for (fields) |name| total += @field(self, name).len;
		return total;
	}

	pub fn append(self: Record, out: *std.ArrayList(u8), allocator: Allocator) !void {
		if (self.size() > max_record) return error.RecordTooLarge;
		const bytes = try out.addManyAsSlice(allocator, self.size());
		put(u64, bytes, 0, self.id);
		put(i64, bytes, 8, self.at_ms);
		put(u64, bytes, 16, self.session);
		put(u16, bytes, 24, self.schema);
		put(i16, bytes, 26, self.zone_min);
		bytes[28] = @intFromEnum(self.kind);
		bytes[29] = @intFromBool(self.deleted);
		put(u16, bytes, 30, 0);
		var at: usize = head;
		inline for (fields, 0..) |name, index| {
			const value = @field(self, name);
			put(u32, bytes, fixed + index * 4, @intCast(value.len));
			@memcpy(bytes[at..][0..value.len], value);
			at += value.len;
		}
	}

	pub fn decode(bytes: []const u8) !Record {
		if (bytes.len < head or bytes.len > max_record) return error.Corrupt;
		var self: Record = .{
			.id = get(u64, bytes, 0),
			.at_ms = get(i64, bytes, 8),
			.session = get(u64, bytes, 16),
			.schema = get(u16, bytes, 24),
			.zone_min = get(i16, bytes, 26),
			.kind = std.enums.fromInt(Kind, bytes[28]) orelse return error.Corrupt,
			.deleted = bytes[29] == 1,
		};
		if (self.id == 0 or bytes[29] > 1) return error.Corrupt;
		var at: usize = head;
		inline for (fields, 0..) |name, index| {
			const len = get(u32, bytes, fixed + index * 4);
			if (len > bytes.len - at) return error.Corrupt;
			@field(self, name) = bytes[at..][0..len];
			at += len;
		}
		if (at != bytes.len) return error.Corrupt;
		return self;
	}
};

pub fn put(comptime T: type, bytes: []u8, at: usize, value: T) void {
	std.mem.writeInt(T, bytes[at..][0..@sizeOf(T)], value, .little);
}

pub fn get(comptime T: type, bytes: []const u8, at: usize) T {
	return std.mem.readInt(T, bytes[at..][0..@sizeOf(T)], .little);
}

pub const Journal = struct {
	pub const header_len = 32;
	const magic = "YUDLOG\x00\x00";
	const batch_magic = "YBAT";
	const batch_len = 32;

	pub fn header(generation: u64) [header_len]u8 {
		var bytes: [header_len]u8 = @splat(0);
		@memcpy(bytes[0..8], magic);
		put(u32, &bytes, 8, version);
		put(u64, &bytes, 16, generation);
		put(u64, &bytes, 24, Hash.hash(0, bytes[0..24]));
		return bytes;
	}

	pub fn check(bytes: []const u8, generation: u64) !void {
		if (bytes.len < header_len or !std.mem.eql(u8, bytes[0..8], magic)) return error.Corrupt;
		if (get(u64, bytes, 24) != Hash.hash(0, bytes[0..24])) return error.Corrupt;
		if (get(u32, bytes, 8) > version) return error.NewerStore;
		if (get(u64, bytes, 16) != generation) return error.Corrupt;
	}

	pub fn batch(out: *std.ArrayList(u8), allocator: Allocator, generation: u64, sequence: u64, records: []const Record) !void {
		const start = out.items.len;
		errdefer out.shrinkRetainingCapacity(start);
		_ = try out.addManyAsSlice(allocator, batch_len);
		for (records) |record| {
			const at = out.items.len;
			_ = try out.addManyAsSlice(allocator, 4);
			put(u32, out.items, at, @intCast(record.size()));
			try record.append(out, allocator);
		}
		const bytes = out.items[start..];
		if (bytes.len > max_batch) return error.BatchTooLarge;
		@memcpy(bytes[0..4], batch_magic);
		put(u32, bytes, 4, @intCast(records.len));
		put(u64, bytes, 8, bytes.len - batch_len);
		put(u64, bytes, 16, sequence);
		put(u64, bytes, 24, sum(bytes, generation));
	}

	fn sum(bytes: []const u8, generation: u64) u64 {
		var hash = Hash.init(generation);
		hash.update(bytes[0..24]);
		hash.update(bytes[batch_len..]);
		return hash.final();
	}

	pub const Batch = struct {
		payload: []const u8,
		sequence: u64,
		end: usize,

		pub fn next(self: *Batch) !?Record {
			if (self.payload.len == 0) return null;
			if (self.payload.len < 4) return error.Corrupt;
			const len = get(u32, self.payload, 0);
			if (len > self.payload.len - 4) return error.Corrupt;
			defer self.payload = self.payload[4 + len ..];
			return try .decode(self.payload[4..][0..len]);
		}
	};

	pub fn read(bytes: []const u8, at: usize, generation: u64) ?Batch {
		if (bytes.len - at < batch_len or !std.mem.eql(u8, bytes[at..][0..4], batch_magic)) return null;
		const len = get(u64, bytes, at + 8);
		if (len > max_batch or len > bytes.len - at - batch_len) return null;
		const whole = bytes[at..][0 .. batch_len + @as(usize, @intCast(len))];
		if (get(u64, whole, 24) != sum(whole, generation)) return null;
		return .{ .payload = whole[batch_len..], .sequence = get(u64, whole, 16), .end = at + whole.len };
	}

	pub fn find(bytes: []const u8, from: usize, generation: u64) ?Batch {
		var at = from;
		while (std.mem.indexOfPos(u8, bytes, at, batch_magic)) |found| : (at = found + 1) {
			if (read(bytes, found, generation)) |batch_found| return batch_found;
		}
		return null;
	}
};

pub const Manifest = struct {
	pub const len = 40;
	const magic = "YUDMAN\x00\x00";

	pub fn encode(generation: u64, segment_sum: u64) [len]u8 {
		var bytes: [len]u8 = @splat(0);
		@memcpy(bytes[0..8], magic);
		put(u32, &bytes, 8, version);
		put(u64, &bytes, 16, generation);
		put(u64, &bytes, 24, segment_sum);
		put(u64, &bytes, 32, Hash.hash(0, bytes[0..32]));
		return bytes;
	}

	pub fn decode(bytes: []const u8) !struct { generation: u64, segment_sum: u64 } {
		if (bytes.len != len or !std.mem.eql(u8, bytes[0..8], magic)) return error.Corrupt;
		if (get(u64, bytes, 32) != Hash.hash(0, bytes[0..32])) return error.Corrupt;
		if (get(u32, bytes, 8) > version) return error.NewerStore;
		return .{ .generation = get(u64, bytes, 16), .segment_sum = get(u64, bytes, 24) };
	}
};

test "a record has one fixed little-endian form" {
	const allocator = std.testing.allocator;
	var out: std.ArrayList(u8) = .empty;
	defer out.deinit(allocator);
	const record: Record = .{ .id = 0x0102, .at_ms = -2, .session = 3, .zone_min = -300, .kind = .lesson, .app = "foot", .title = "t", .text = "año", .body = "{}" };
	try record.append(&out, allocator);
	try std.testing.expectEqualSlices(u8, &.{ 2, 1, 0, 0, 0, 0, 0, 0, 0xfe, 0xff }, out.items[0..10]);
	try std.testing.expectEqualDeep(record, try Record.decode(out.items));
	for (0..out.items.len) |cut| try std.testing.expectError(error.Corrupt, Record.decode(out.items[0..cut]));
	put(u32, out.items, 32, std.math.maxInt(u32));
	try std.testing.expectError(error.Corrupt, Record.decode(out.items));
}

test "a batch reads back whole or not at all" {
	const allocator = std.testing.allocator;
	var out: std.ArrayList(u8) = .empty;
	defer out.deinit(allocator);
	try Journal.batch(&out, allocator, 5, 1, &.{ .{ .id = 1, .kind = .message, .text = "one" }, .{ .id = 2, .kind = .message, .text = "two" } });
	var batch = Journal.read(out.items, 0, 5).?;
	try std.testing.expectEqualStrings("one", (try batch.next()).?.text);
	try std.testing.expectEqualStrings("two", (try batch.next()).?.text);
	try std.testing.expect(try batch.next() == null);
	try std.testing.expect(Journal.read(out.items, 0, 6) == null);
	for (0..out.items.len) |at| {
		try std.testing.expect(Journal.read(out.items[0..at], 0, 5) == null);
		out.items[at] ^= 0x10;
		try std.testing.expect(Journal.read(out.items, 0, 5) == null);
		out.items[at] ^= 0x10;
	}
}

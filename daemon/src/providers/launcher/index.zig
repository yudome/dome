const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

const index_magic = "YIDX";
const index_header = 28;
const index_entry = 33;

pub const IndexRef = struct {
	off: u32,
	len: u32,
};

pub const IndexEntry = struct {
	kind: u8,
	text: []const u8,
	name: []const u8,
	name_lower: []const u8,
	id_start: u32,
	id_count: u16,
};

pub const Index = struct {
	data: []u8,
	pool: []const u8,
	refs: []IndexRef,
	ids: []u32,
	entries: []IndexEntry,
};

fn indexPath(io: Io, allocator: Allocator) ![]u8 {
	if (proc.env(io, allocator, "YUDAE_LAUNCHER_INDEX")) |set| {
		if (set.len > 0) return allocator.dupe(u8, set);
	}
	const path = try std.fmt.allocPrint(allocator, "{s}/target/bin/assets/launcher-index.bin.gz", .{proc.repo(io, allocator)});

	if (proc.exists(io, path)) return path;

	allocator.free(path);
	return allocator.dupe(u8, "target/bin/assets/launcher-index.bin.gz");
}

fn readU32(bytes: []const u8, at: usize) u32 {
	return std.mem.readInt(u32, bytes[at..][0..4], .little);
}

fn inPool(pool: []const u8, off: u32, len: u32) bool {
	const start: usize = off;
	const size: usize = len;

	return start <= pool.len and size <= pool.len - start;
}

pub fn loadIndexFile(io: Io, allocator: Allocator) !*Index {
	const path = try indexPath(io, allocator);
	defer allocator.free(path);

	const compressed = try proc.readFile(io, allocator, path);
	defer allocator.free(compressed);

	if (compressed.len < 18) return error.BadIndex;

	const size = readU32(compressed, compressed.len - 4);
	const data = try allocator.alloc(u8, size);
	errdefer allocator.free(data);

	var input: Io.Reader = .fixed(compressed);
	var window: [std.compress.flate.max_window_len]u8 = undefined;
	var decompress: std.compress.flate.Decompress = .init(&input, .gzip, &window);
	var output: Io.Writer = .fixed(data);
	try decompress.reader.streamExact64(&output, size);
	if (output.end != data.len) return error.BadIndex;

	return parseIndex(allocator, data);
}

pub fn parseIndex(allocator: Allocator, data: []u8) !*Index {
	if (data.len < index_header or !std.mem.eql(u8, data[0..4], index_magic)) return error.BadIndex;

	const version = readU32(data, 4);
	const entry_count = readU32(data, 8);
	const keyword_count = readU32(data, 12);
	const id_count = readU32(data, 16);
	const id_size = readU32(data, 20);
	const pool_len = readU32(data, 24);

	if (version != 1 or (id_size != 2 and id_size != 4)) return error.BadIndex;

	const pool_end = index_header + @as(usize, pool_len);
	const keywords_end = pool_end + @as(usize, keyword_count) * 8;
	const ids_end = keywords_end + @as(usize, id_count) * id_size;
	const entries_end = ids_end + @as(usize, entry_count) * index_entry;

	if (entries_end > data.len) return error.BadIndex;

	const refs = try allocator.alloc(IndexRef, keyword_count);
	errdefer allocator.free(refs);

	const ids = try allocator.alloc(u32, id_count);
	errdefer allocator.free(ids);

	const entries = try allocator.alloc(IndexEntry, entry_count);
	errdefer allocator.free(entries);

	const index = try allocator.create(Index);
	errdefer allocator.destroy(index);

	index.* = .{
		.data = data,
		.pool = data[index_header..pool_end],
		.refs = refs,
		.ids = ids,
		.entries = entries,
	};

	for (refs, 0..) |*ref, at| {
		const pos = pool_end + at * 8;
		ref.* = .{ .off = readU32(data, pos), .len = readU32(data, pos + 4) };

		if (!inPool(index.pool, ref.off, ref.len)) return error.BadIndex;
	}

	for (ids, 0..) |*id, at| {
		const pos = keywords_end + at * @as(usize, id_size);

		id.* = if (id_size == 2)
			std.mem.readInt(u16, data[pos..][0..2], .little)
		else
			std.mem.readInt(u32, data[pos..][0..4], .little);

		if (id.* >= keyword_count) return error.BadIndex;
	}

	for (entries, 0..) |*entry, at| {
		const pos = ids_end + at * index_entry;
		const id_start = readU32(data, pos + 25);
		const id_len = std.mem.readInt(u16, data[pos + 29 ..][0..2], .little);
		const id_end = @as(usize, id_start) + id_len;

		entry.* = .{
			.kind = data[pos],
			.text = "",
			.name = "",
			.name_lower = "",
			.id_start = id_start,
			.id_count = id_len,
		};

		const text_off = readU32(data, pos + 1);
		const text_len = readU32(data, pos + 5);
		const name_off = readU32(data, pos + 9);
		const name_len = readU32(data, pos + 13);
		const lower_off = readU32(data, pos + 17);
		const lower_len = readU32(data, pos + 21);

		if (!inPool(index.pool, text_off, text_len) or
			!inPool(index.pool, name_off, name_len) or
			!inPool(index.pool, lower_off, lower_len) or
			id_end > ids.len) return error.BadIndex;

		entry.text = index.pool[text_off..][0..text_len];
		entry.name = index.pool[name_off..][0..name_len];
		entry.name_lower = index.pool[lower_off..][0..lower_len];
	}

	return index;
}

test "the launcher index reads entries and keywords" {
	const raw = [_]u8{
		89, 73, 68, 88, 1, 0, 0, 0, 1, 0, 0, 0,
		1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0,
		23, 0, 0, 0, 115, 109, 105, 108, 101, 240, 159, 153,
		130, 83, 109, 105, 108, 105, 110, 103, 115, 109, 105, 108,
		105, 110, 103, 0, 0, 0, 0, 5, 0, 0, 0, 0,
		0, 0, 5, 0, 0, 0, 4, 0, 0, 0, 9, 0,
		0, 0, 7, 0, 0, 0, 16, 0, 0, 0, 7, 0,
		0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
	};
	const allocator = std.testing.allocator;

	const index = try parseIndex(allocator, @constCast(&raw)[0..]);
	defer {
		allocator.free(index.refs);
		allocator.free(index.ids);
		allocator.free(index.entries);
		allocator.destroy(index);
	}

	try std.testing.expectEqual(@as(usize, 1), index.entries.len);
	try std.testing.expectEqualStrings("🙂", index.entries[0].text);
	try std.testing.expectEqualStrings("Smiling", index.entries[0].name);
	try std.testing.expectEqualStrings("smiling", index.entries[0].name_lower);
	try std.testing.expectEqualStrings("smile", index.pool[index.refs[0].off..][0..5]);
	try std.testing.expectEqual(@as(u32, 0), index.ids[0]);
}

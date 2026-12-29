const std = @import("std");

const Call = struct {
	ctx: *const anyopaque,
	less: *const fn (*const anyopaque, *const anyopaque, *const anyopaque) bool,
};

const Index = struct {
	base: [*]const u8,
	size: usize,
	call: Call,

	fn less(self: Index, a: usize, b: usize) bool {
		return self.call.less(self.call.ctx, @ptrCast(self.base + a * self.size), @ptrCast(self.base + b * self.size));
	}
};

fn Less(comptime T: type, comptime C: type, comptime less: fn (C, T, T) bool) type {
	return struct {
		fn compare(source: *const anyopaque, a: *const anyopaque, b: *const anyopaque) bool {
			const ctx: *const C = @ptrCast(@alignCast(source));
			const x: *const T = @ptrCast(@alignCast(a));
			const y: *const T = @ptrCast(@alignCast(b));
			return less(ctx.*, x.*, y.*);
		}
	};
}

pub fn stable(comptime T: type, items: []T, context: anytype, comptime less: fn (@TypeOf(context), T, T) bool) void {
	stableWith(std.heap.page_allocator, T, items, context, less);
}

fn stableWith(allocator: std.mem.Allocator, comptime T: type, items: []T, context: anytype, comptime less: fn (@TypeOf(context), T, T) bool) void {
	if (items.len < 2) return;
	var held = context;
	const Adapter = Less(T, @TypeOf(context), less);
	raw(allocator, @ptrCast(items.ptr), items.len, @sizeOf(T), .{ .ctx = @ptrCast(&held), .less = Adapter.compare });
}

const InPlace = struct {
	items: Index,

	pub fn lessThan(self: InPlace, a: usize, b: usize) bool {
		return self.items.less(a, b);
	}

	pub fn swap(self: InPlace, a: usize, b: usize) void {
		const base = @constCast(self.items.base);
		for (base[a * self.items.size ..][0..self.items.size], base[b * self.items.size ..][0..self.items.size]) |*x, *y| std.mem.swap(u8, x, y);
	}
};

fn raw(allocator: std.mem.Allocator, items: [*]u8, count: usize, size: usize, call: Call) void {
	const source: Index = .{ .base = items, .size = size, .call = call };
	const index_bytes = count * @sizeOf(usize);
	const data_bytes = count * size;
	const need = index_bytes + data_bytes;
	var stack: [4096]u8 align(@alignOf(usize)) = undefined;
	var heap: ?[]align(@alignOf(usize)) u8 = null;
	defer if (heap) |bytes| allocator.free(bytes);
	const buffer = if (need <= stack.len) stack[0..need] else blk: {
		heap = allocator.alignedAlloc(u8, .of(usize), need) catch return std.sort.insertionContext(0, count, InPlace{ .items = source });
		break :blk heap.?;
	};
	const indices: []usize = @as([*]usize, @ptrCast(@alignCast(buffer.ptr)))[0..count];
	for (indices, 0..) |*index, at| index.* = at;
	std.sort.block(usize, indices, source, Index.less);
	const temp = buffer[index_bytes..];
	for (indices, 0..) |original, at| @memcpy(temp[at * size ..][0..size], items[original * size ..][0..size]);
	@memcpy(items[0..data_bytes], temp[0..data_bytes]);
}

test "stable sort matches std.mem.sort on random keys with ties" {
	const Item = struct { key: u32, order: u32 };

	const less = struct {
		fn f(_: void, a: Item, b: Item) bool {
			return a.key < b.key;
		}
	}.f;

	var prng = std.Random.DefaultPrng.init(0x5eed);
	const rnd = prng.random();
	var items: [4096]Item = undefined;
	for (&items, 0..) |*item, at| item.* = .{ .key = rnd.uintLessThan(u32, 7), .order = @intCast(at) };
	var expected = items;
	std.mem.sort(Item, &expected, {}, less);
	var starved = items;
	stable(Item, &items, {}, less);
	try std.testing.expectEqualDeep(expected, items);
	stableWith(std.testing.failing_allocator, Item, &starved, {}, less);
	try std.testing.expectEqualDeep(expected, starved);
	for (items[1..], 1..) |item, at| {
		if (items[at - 1].key == item.key) try std.testing.expect(items[at - 1].order < item.order);
	}
}

test "stable sort keeps equal keys in order on large lists" {
	const Item = struct { key: u32, order: u32 };

	const less = struct {
		fn f(_: void, a: Item, b: Item) bool {
			return a.key < b.key;
		}
	}.f;

	const allocator = std.testing.allocator;
	const big = try allocator.alloc(Item, 40_000);
	defer allocator.free(big);
	for (big, 0..) |*item, at| item.* = .{ .key = @intCast(at % 5), .order = @intCast(at) };
	stable(Item, big, {}, less);
	for (big[1..], 1..) |item, at| {
		try std.testing.expect(big[at - 1].key <= item.key);
		if (big[at - 1].key == item.key) try std.testing.expect(big[at - 1].order < item.order);
	}
}

test "stable sort works on slices and reverse order" {
	const less = struct {
		fn fn_(_: void, a: []const u8, b: []const u8) bool {
			return std.mem.lessThan(u8, a, b);
		}
	}.fn_;
	var names = [_][]const u8{ "zeta", "beta", "alpha", "beta" };
	stable([]const u8, &names, {}, less);
	try std.testing.expectEqualStrings("alpha", names[0]);
	try std.testing.expectEqualStrings("beta", names[1]);
	try std.testing.expectEqualStrings("beta", names[2]);
	try std.testing.expectEqualStrings("zeta", names[3]);
}

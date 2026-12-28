const std = @import("std");

const block = 20;

const List = struct {
	at: *anyopaque,
	lessFn: *const fn (*anyopaque, usize, usize) bool,
	swapFn: *const fn (*anyopaque, usize, usize) void,

	fn less(self: List, a: usize, b: usize) bool {
		return self.lessFn(self.at, a, b);
	}

	fn swap(self: List, a: usize, b: usize) void {
		self.swapFn(self.at, a, b);
	}
};

pub fn stable(comptime T: type, items: []T, context: anytype, comptime lessThan: fn (@TypeOf(context), T, T) bool) void {
	const Typed = struct {
		items: []T,
		context: @TypeOf(context),

		fn less(at: *anyopaque, a: usize, b: usize) bool {
			const self: *@This() = @ptrCast(@alignCast(at));
			return lessThan(self.context, self.items[a], self.items[b]);
		}

		fn swap(at: *anyopaque, a: usize, b: usize) void {
			const self: *@This() = @ptrCast(@alignCast(at));
			std.mem.swap(T, &self.items[a], &self.items[b]);
		}
	};
	var typed: Typed = .{ .items = items, .context = context };
	run(.{ .at = &typed, .lessFn = Typed.less, .swapFn = Typed.swap }, items.len);
}

fn run(list: List, len: usize) void {
	var start: usize = 0;
	while (start < len) : (start += block) insertion(list, start, @min(start + block, len));

	var size: usize = block;
	while (size < len) : (size *= 2) {
		start = 0;
		while (start + size < len) : (start += 2 * size) merge(list, start, start + size, @min(start + 2 * size, len));
	}
}

fn insertion(list: List, from: usize, to: usize) void {
	for (from + 1..to) |next| {
		var at = next;
		while (at > from and list.less(at, at - 1)) : (at -= 1) list.swap(at, at - 1);
	}
}

fn merge(list: List, from: usize, middle: usize, to: usize) void {
	if (from == middle or middle == to) return;
	if (!list.less(middle, middle - 1)) return;
	if (middle - from == 1) {
		var at = from;
		while (at + 1 < to and list.less(at + 1, at)) : (at += 1) list.swap(at, at + 1);
		return;
	}
	if (to - middle == 1) {
		var at = middle;
		while (at > from and list.less(at, at - 1)) : (at -= 1) list.swap(at, at - 1);
		return;
	}

	const half = from + (to - from) / 2;
	const sum = half + middle;
	var low = if (middle > half) sum - to else from;
	var high = if (middle > half) half else middle;
	while (low < high) {
		const probe = low + (high - low) / 2;
		if (list.less(sum - 1 - probe, probe)) high = probe else low = probe + 1;
	}
	const end = sum - low;
	if (low < middle and middle < end) {
		reverse(list, low, middle);
		reverse(list, middle, end);
		reverse(list, low, end);
	}
	merge(list, from, low, half);
	merge(list, half, end, to);
}

fn reverse(list: List, from: usize, to: usize) void {
	var low = from;
	var high = to;
	while (low + 1 < high) : (low += 1) {
		high -= 1;
		list.swap(low, high);
	}
}

test "stable gives the same order as the standard sort, equal items included" {
	const Item = struct {
		key: u32,
		order: u32,

		fn less(_: void, a: @This(), b: @This()) bool {
			return a.key < b.key;
		}
	};
	var random: std.Random.DefaultPrng = .init(7);
	var ours: [700]Item = undefined;
	var theirs: [700]Item = undefined;

	for (0..ours.len) |len| {
		for ([_]u32{ 1, 5, 1000 }) |keys| {
			for (ours[0..len], theirs[0..len], 0..) |*a, *b, order| {
				a.* = .{ .key = random.random().uintLessThan(u32, keys), .order = @intCast(order) };
				b.* = a.*;
			}
			stable(Item, ours[0..len], {}, Item.less);
			std.mem.sort(Item, theirs[0..len], {}, Item.less);
			for (ours[0..len], theirs[0..len]) |a, b| try std.testing.expectEqual(b, a);
		}
	}
}

const std = @import("std");
const limits = @import("../../lib/sys/limits.zig");

const Allocator = std.mem.Allocator;

pub const PlanSource = struct {
	id: []const u8,
	title: []const u8,
	ctx: *anyopaque,
	refreshFn: *const fn (ctx: *anyopaque) void,
	planOutFn: *const fn (ctx: *anyopaque, arena: Allocator) limits.Plan,

	pub fn of(comptime T: type, id: []const u8, title: []const u8, self: *T) PlanSource {
		const Thunks = struct {
			fn refresh(ctx: *anyopaque) void {
				T.refreshPlan(@ptrCast(@alignCast(ctx)));
			}
			fn planOut(ctx: *anyopaque, arena: Allocator) limits.Plan {
				return T.planOut(@ptrCast(@alignCast(ctx)), arena);
			}
		};

		return .{ .id = id, .title = title, .ctx = self, .refreshFn = Thunks.refresh, .planOutFn = Thunks.planOut };
	}

	pub fn refresh(self: PlanSource) void {
		self.refreshFn(self.ctx);
	}

	pub fn planOut(self: PlanSource, arena: Allocator) limits.Plan {
		return self.planOutFn(self.ctx, arena);
	}
};

pub fn clearLimits(allocator: Allocator, list: *std.ArrayListUnmanaged(limits.Limit)) void {
	for (list.items) |entry| {
		allocator.free(entry.title);
		allocator.free(entry.resetsAt);
	}
	list.deinit(allocator);
	list.* = .empty;
}

pub fn appendLimit(allocator: Allocator, list: *std.ArrayListUnmanaged(limits.Limit), title: []const u8, percent: f64, resets: []const u8) !void {
	const title_copy = try allocator.dupe(u8, title);
	errdefer allocator.free(title_copy);
	const resets_copy = try allocator.dupe(u8, resets);
	errdefer allocator.free(resets_copy);
	try list.append(allocator, .{ .title = title_copy, .percent = percent, .resetsAt = resets_copy });
}

pub fn planOut(io: std.Io, mutex: *std.Io.Mutex, arena: Allocator, title: *const []u8, failure: *const []u8, list: *const std.ArrayListUnmanaged(limits.Limit)) limits.Plan {
	mutex.lockUncancelable(io);
	defer mutex.unlock(io);
	return limits.copy(arena, title.*, failure.*, list.items) catch .{};
}

test "a source refreshes and reports through its interface" {
	const Fake = struct {
		refreshed: u32 = 0,

		pub fn refreshPlan(self: *@This()) void {
			self.refreshed += 1;
		}

		pub fn planOut(_: *@This(), _: Allocator) limits.Plan {
			return .{ .title = "Plus" };
		}
	};

	var fake: Fake = .{};
	const source = PlanSource.of(Fake, "fake", "Fake", &fake);

	source.refresh();
	try std.testing.expectEqual(@as(u32, 1), fake.refreshed);
	try std.testing.expectEqualStrings("Plus", source.planOut(std.testing.allocator).title);
	try std.testing.expectEqualStrings("fake", source.id);
}

test "limits are copied into a list and freed together" {
	var list: std.ArrayListUnmanaged(limits.Limit) = .empty;
	try appendLimit(std.testing.allocator, &list, "Weekly", 40, "soon");
	try std.testing.expectEqualStrings("Weekly", list.items[0].title);
	try std.testing.expectEqualStrings("soon", list.items[0].resetsAt);
	clearLimits(std.testing.allocator, &list);
	try std.testing.expectEqual(@as(usize, 0), list.items.len);
}

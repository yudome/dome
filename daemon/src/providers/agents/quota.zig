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

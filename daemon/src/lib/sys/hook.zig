pub const Hook = struct {
	ctx: *anyopaque,
	run: *const fn (ctx: *anyopaque) void,
};

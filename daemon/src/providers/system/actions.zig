const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const service = @import("../../services/actions.zig");
const targets = @import("../../lib/target.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Target = targets.Target;

pub const Lookup = struct {
	ctx: *anyopaque,
	of: *const fn (ctx: *anyopaque, provider: []const u8, method: []const u8, args: json.Value) Target,
};

pub const Halt = struct { ctx: *anyopaque, run: *const fn (ctx: *anyopaque) void };

pub const Actions = struct {
	hub: *hubmod.Hub,
	lookup: Lookup,
	queue: service.Actions,
	halt: ?Halt = null,
	allowed: ?Halt = null,

	pub const calls = [_]catalog.Call(Actions){
		.{ .spec = .{ .name = "prepare", .summary = "Name the target of an action, its generation and whether it needs a yes", .args = &.{ catalog.s("target"), catalog.s("method"), catalog.o("args") }, .safety = .safe, .hidden = true, .reads = true }, .run = callPrepare },
		.{ .spec = .{ .name = "cancel", .summary = "Drop the waiting actions of a task", .args = &.{catalog.s("task")}, .safety = .safe, .hidden = true }, .run = callCancel },
		.{ .spec = .{ .name = "allow", .summary = "Let a task that was cut off act again", .args = &.{catalog.s("task")}, .safety = .safe, .hidden = true }, .run = callAllow },
	};

	pub fn create(allocator: Allocator, io: Io, hub: *hubmod.Hub, probe: service.Probe, lookup: Lookup) !*Actions {
		const self = try allocator.create(Actions);
		self.* = .{ .hub = hub, .lookup = lookup, .queue = .{ .allocator = allocator, .io = io, .probe = probe } };
		return self;
	}

	pub fn provider(self: *Actions) hubmod.Provider {
		return hubmod.Provider.of(Actions, "actions", self);
	}

	pub fn cancel(ctx: *anyopaque, task: []const u8) void {
		const self: *Actions = @ptrCast(@alignCast(ctx));
		self.queue.cancel(task);
		if (self.halt) |hook| hook.run(hook.ctx);
	}

	fn callPrepare(self: *Actions, args: json.Value, allocator: Allocator) anyerror![]u8 {
		const provider_key = json.textAt(args, "target");
		const method = json.textAt(args, "method");
		const values = json.field(args, "args") orelse .null;
		const spec = self.hub.spec(provider_key, method) orelse return error.UnknownMethod;
		const target = self.lookup.of(self.lookup.ctx, provider_key, method, values);
		const state = self.queue.probe.state(self.queue.probe.ctx, target);
		var out: Io.Writer.Allocating = .init(allocator);
		errdefer out.deinit();
		var buffer: [512]u8 = undefined;
		const name = std.fmt.bufPrint(&buffer, "{f}", .{target}) catch return error.BadTarget;
		try out.writer.writeAll("{\"target\":");
		try json.encodeText(&out.writer, name);
		try out.writer.print(",\"generation\":{d},\"confirm\":{},\"reads\":{},\"blocked\":\"{s}\",\"capabilities\":{f}}}", .{
			state.generation, catalog.needsConfirm(spec, values), spec.reads,
			if (state.blocked()) |why| @errorName(why) else "", std.json.fmt(target.kind.capabilities(), .{}),
		});
		return out.toOwnedSlice();
	}

	fn callCancel(self: *Actions, args: json.Value, allocator: Allocator) anyerror![]u8 {
		self.queue.cancel(json.textAt(args, "task"));
		if (self.halt) |hook| hook.run(hook.ctx);
		return allocator.dupe(u8, "{}");
	}

	fn callAllow(self: *Actions, args: json.Value, allocator: Allocator) anyerror![]u8 {
		self.queue.allow(json.textAt(args, "task"));
		if (self.allowed) |hook| hook.run(hook.ctx);
		return allocator.dupe(u8, "{}");
	}

	pub fn act(self: *Actions, provider_key: []const u8, method: []const u8, args: json.Value, op: json.Value, allocator: Allocator, runner: service.Runner) ![]u8 {
		const spec = self.hub.spec(provider_key, method) orelse return error.UnknownMethod;
		const target = self.lookup.of(self.lookup.ctx, provider_key, method, args);
		var buffer: [512]u8 = undefined;
		const name = std.fmt.bufPrint(&buffer, "{f}", .{target}) catch return error.BadTarget;
		if (!std.mem.eql(u8, name, json.textAt(op, "target"))) return error.WrongTarget;
		const body = try std.fmt.allocPrint(allocator, "{s}.{s} {f}", .{ provider_key, method, std.json.fmt(args, .{}) });
		defer allocator.free(body);
		const wait_ms = json.integer(json.field(op, "waitMs"));
		return self.queue.execute(.{
			.id = json.textAt(op, "id"),
			.task = json.textAt(op, "task"),
			.target = target,
			.generation = @intCast(@max(0, json.integer(json.field(op, "generation")))),
			.wait_ms = if (wait_ms > 0) @intCast(wait_ms) else 10_000,
			.needs_confirm = catalog.needsConfirm(spec, args),
			.confirmed_ms = json.integer(json.field(op, "confirmedMs")),
			.fingerprint = std.hash.Wyhash.hash(0, body),
		}, runner, allocator);
	}

	pub fn render(self: *Actions, writer: *Io.Writer) !void {
		try self.queue.write(writer);
	}
};

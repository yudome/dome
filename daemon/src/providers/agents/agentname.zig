const std = @import("std");
const hubmod = @import("../../core/hub.zig");
const catalog = @import("../../core/catalog.zig");
const json = @import("../../lib/text/json.zig");
const Settings = @import("../../services/settings.zig").Settings;
const proc = @import("../../lib/sys/proc.zig");
const paths = @import("../../lib/sys/paths.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;
const Writer = std.Io.Writer;
const Hub = hubmod.Hub;

pub const AgentName = struct {
	allocator: Allocator,
	io: Io,
	hub: *Hub,
	mutex: std.Io.Mutex = .init,
	path: []u8,
	name: []u8 = &.{},

	pub fn create(allocator: Allocator, io: Io, hub: *Hub) !*AgentName {
		const self = try allocator.create(AgentName);
		self.* = .{ .allocator = allocator, .io = io, .hub = hub, .path = try pathOf(allocator, io) };

		const body = proc.readFileOr(io, allocator, self.path);
		defer if (body.len > 0) allocator.free(body);

		self.name = try allocator.dupe(u8, std.mem.trim(u8, body, " \t\r\n"));

		return self;
	}

	pub const commands = [_]catalog.Command(AgentName){
		.{ .spec = .{ .name = "set", .summary = "Set the displayed agent name", .args = &.{catalog.s("set")}, .safety = .safe }, .run = cmdSet },
	};

	pub fn provider(self: *AgentName) hubmod.Provider {
		return hubmod.Provider.of(AgentName, "agentName", self);
	}

	fn cmdSet(self: *AgentName, value: json.Value) void {
		self.set(json.textAt(value, "set"));
	}

	pub fn render(self: *AgentName, writer: *Writer) !void {

		self.mutex.lockUncancelable(self.io);
		defer self.mutex.unlock(self.io);

		try writer.print("{f}", .{std.json.fmt(self.name, .{})});
	}

	pub fn set(self: *AgentName, text: []const u8) void {
		const trimmed = std.mem.trim(u8, text, " \t\r\n");
		const copy = self.allocator.dupe(u8, trimmed) catch return;

		self.mutex.lockUncancelable(self.io);
		self.allocator.free(self.name);
		self.name = copy;
		self.mutex.unlock(self.io);

		const line = std.fmt.allocPrint(self.allocator, "{s}\n", .{copy}) catch return;
		defer self.allocator.free(line);

		proc.writeFile(self.io, self.path, line) catch {};
		self.hub.publish();
	}
};

fn pathOf(allocator: Allocator, io: Io) ![]u8 {
	const cfg = Settings.load(io, allocator) orelse return error.NoConfig;
	defer cfg.deinit();

	const file = cfg.text("agentNameFile", allocator) orelse try allocator.dupe(u8, "agent-name");
	if (std.fs.path.isAbsolute(file)) return file;
	defer allocator.free(file);

	return @constCast(paths.stateFile(io, allocator, file));
}

const std = @import("std");

pub const Kind = enum {
	host,
	sandbox,
	vm,

	pub fn capabilities(self: Kind) []const []const u8 {
		return switch (self) {
			.host => &.{ "launch", "windows", "pointer", "keyboard", "files", "media", "system" },
			.sandbox => &.{ "launch", "exec", "pointer", "keyboard", "capture", "wait" },
			.vm => &.{ "launch", "exec", "pointer", "keyboard", "capture", "wait", "snapshot", "power" },
		};
	}
};

pub const Target = struct {
	kind: Kind = .host,
	name: []const u8 = "",
	window: []const u8 = "",

	pub fn parse(text: []const u8) !Target {
		const slash = std.mem.indexOfScalar(u8, text, '/') orelse text.len;
		const window = if (slash < text.len) text[slash + 1 ..] else "";
		if (slash < text.len and window.len == 0) return error.BadTarget;
		const head = text[0..slash];
		if (std.mem.eql(u8, head, "host")) return .{ .window = window };
		const colon = std.mem.indexOfScalar(u8, head, ':') orelse return error.BadTarget;
		const kind = std.meta.stringToEnum(Kind, head[0..colon]) orelse return error.BadTarget;
		if (kind == .host or colon + 1 == head.len) return error.BadTarget;
		return .{ .kind = kind, .name = head[colon + 1 ..], .window = window };
	}

	pub fn format(self: Target, writer: *std.Io.Writer) std.Io.Writer.Error!void {
		try writer.writeAll(@tagName(self.kind));
		if (self.name.len > 0) try writer.print(":{s}", .{self.name});
		if (self.window.len > 0) try writer.print("/{s}", .{self.window});
	}

	pub fn sameLane(self: Target, other: Target) bool {
		return self.kind == other.kind and std.mem.eql(u8, self.name, other.name);
	}
};

test "a target reads back as it was written and rejects anything vague" {
	var buffer: [64]u8 = undefined;
	for ([_][]const u8{ "host", "host/0xab", "vm:demo", "sandbox:a-b/0x1" }) |text| {
		try std.testing.expectEqualStrings(text, try std.fmt.bufPrint(&buffer, "{f}", .{try Target.parse(text)}));
	}
	for ([_][]const u8{ "", "vm", "vm:", "host:x", "host/", "desk:a" }) |text| try std.testing.expectError(error.BadTarget, Target.parse(text));
	try std.testing.expect((try Target.parse("host/0x1")).sameLane(try Target.parse("host")));
	try std.testing.expect(!(try Target.parse("vm:a")).sameLane(try Target.parse("sandbox:a")));
}

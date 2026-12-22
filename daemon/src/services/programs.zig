const std = @import("std");
const paths = @import("../lib/sys/paths.zig");
const proc = @import("../lib/sys/proc.zig");
const persist = @import("persist.zig");

const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const Role = enum { terminal, fileManager, browser };
const roles = std.enums.values(Role);

pub fn roleOf(mime: []const u8) ?Role {
	const known = .{
		.{ "x-scheme-handler/terminal", Role.terminal },
		.{ "inode/directory", Role.fileManager },
		.{ "x-scheme-handler/http", Role.browser },
		.{ "x-scheme-handler/https", Role.browser },
		.{ "text/html", Role.browser },
	};
	inline for (known) |pair| if (std.mem.eql(u8, pair[0], mime)) return pair[1];
	return null;
}

pub fn get(io: Io, arena: Allocator, role: Role) []const u8 {
	const chosen = proc.readFile(io, arena, file(io, arena)) catch "";
	if (value(arena, chosen, role)) |command| return command;
	const path = std.fmt.allocPrint(arena, "{s}/hypr/session/programs.lua", .{proc.configHome(io, arena)}) catch return "";
	return value(arena, proc.readFile(io, arena, path) catch "", role) orelse "";
}

pub fn set(io: Io, arena: Allocator, role: Role, command: []const u8) !void {
	for (command) |byte| if (std.ascii.isControl(byte)) return error.BadExec;
	const path = file(io, arena);
	const body = proc.readFile(io, arena, path) catch "";
	_ = try persist.save(io, arena, path, try render(arena, body, role, command));
}

fn file(io: Io, arena: Allocator) []const u8 {
	return paths.stateFile(io, arena, "hypr/programs.lua");
}

fn render(arena: Allocator, body: []const u8, role: Role, command: []const u8) ![]const u8 {
	var out: std.Io.Writer.Allocating = .init(arena);
	try out.writer.writeAll("return {\n");
	for (roles) |each| {
		const kept = if (each == role) command else value(arena, body, each) orelse continue;
		try out.writer.print("    {s} = \"", .{@tagName(each)});
		for (kept) |byte| {
			if (byte == '"' or byte == '\\') try out.writer.writeByte('\\');
			try out.writer.writeByte(byte);
		}
		try out.writer.writeAll("\",\n");
	}
	try out.writer.writeAll("}\n");
	return out.written();
}

fn value(arena: Allocator, body: []const u8, role: Role) ?[]const u8 {
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");
		const at = std.mem.indexOfScalar(u8, line, '=') orelse continue;
		if (!std.mem.eql(u8, std.mem.trimEnd(u8, line[0..at], " \t"), @tagName(role))) continue;
		const text = std.mem.trimStart(u8, line[at + 1 ..], " \t");
		if (text.len == 0 or (text[0] != '"' and text[0] != '\'')) continue;
		var out: std.ArrayList(u8) = .empty;
		var index: usize = 1;
		while (index < text.len and text[index] != text[0]) : (index += 1) {
			if (text[index] == '\\' and index + 1 < text.len) index += 1;
			out.append(arena, text[index]) catch return null;
		}
		if (index < text.len and out.items.len > 0) return out.items;
	}
	return null;
}

pub fn startup(io: Io, arena: Allocator) ![]const []const u8 {
	var out: std.ArrayList([]const u8) = .empty;
	var lines = std.mem.splitScalar(u8, proc.readFile(io, arena, startupFile(io, arena)) catch "", '\n');
	while (lines.next()) |line| {
		const from = (std.mem.indexOf(u8, line, "{ \"") orelse continue) + 3;
		try out.append(arena, line[from .. std.mem.indexOfScalarPos(u8, line, from, '"') orelse continue]);
	}
	return out.items;
}

pub fn setStartup(io: Io, arena: Allocator, id: []const u8, path: ?[]const u8) !void {
	const line = if (path) |file_path| try startupLine(arena, id, file_path) else "";
	var out: std.Io.Writer.Allocating = .init(arena);
	try out.writer.writeAll("return {\n");
	const mark = try std.fmt.allocPrint(arena, "    {{ \"{s}\",", .{id});
	var lines = std.mem.splitScalar(u8, proc.readFile(io, arena, startupFile(io, arena)) catch "", '\n');
	while (lines.next()) |kept| {
		if (std.mem.startsWith(u8, kept, "    { \"") and !std.mem.startsWith(u8, kept, mark)) try out.writer.print("{s}\n", .{kept});
	}
	try out.writer.print("{s}}}\n", .{line});
	_ = try persist.save(io, arena, startupFile(io, arena), out.written());
}

fn startupLine(arena: Allocator, id: []const u8, path: []const u8) ![]const u8 {
	for (id) |byte| if (!std.ascii.isAlphanumeric(byte) and std.mem.indexOfScalar(u8, "-_.", byte) == null) return error.BadApp;
	for (path) |byte| if (std.ascii.isControl(byte) or std.mem.indexOfScalar(u8, "'\"\\", byte) != null) return error.BadApp;
	return std.fmt.allocPrint(arena, "    {{ \"{s}\", \"gio launch '{s}'\" }},\n", .{ id, path });
}

fn startupFile(io: Io, arena: Allocator) []const u8 {
	return paths.stateFile(io, arena, "hypr/autostart.lua");
}

test "a startup entry cannot carry a command of its own" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	try std.testing.expectEqualStrings("    { \"org.x-y\", \"gio launch '/a b.desktop'\" },\n", try startupLine(arena.allocator(), "org.x-y", "/a b.desktop"));
	try std.testing.expectError(error.BadApp, startupLine(arena.allocator(), "a;b", "/a"));
	try std.testing.expectError(error.BadApp, startupLine(arena.allocator(), "a", "/it's"));
}

test "a chosen program replaces only its own line and survives quotes" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const repo = "return {\n    terminal       = \"ghostty +new-window\",\n    session = \"x\",\n    browser = 'helium-browser',\n}\n";
	try std.testing.expectEqualStrings("ghostty +new-window", value(a, repo, .terminal).?);
	try std.testing.expectEqualStrings("helium-browser", value(a, repo, .browser).?);
	try std.testing.expect(value(a, repo, .fileManager) == null);
	const one = try render(a, "", .browser, "sh -c \"a \\ b\"");
	const two = try render(a, one, .terminal, "foot");
	try std.testing.expectEqualStrings("sh -c \"a \\ b\"", value(a, two, .browser).?);
	try std.testing.expectEqualStrings("foot", value(a, two, .terminal).?);
	try std.testing.expect(roleOf("inode/directory") == .fileManager and roleOf("text/plain") == null);
}

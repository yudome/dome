const std = @import("std");

const Allocator = std.mem.Allocator;

pub const Action = struct { id: []const u8, name: []const u8 = "", exec: []const u8 = "" };

pub const Entry = struct {
	name: []const u8 = "",
	comment: []const u8 = "",
	icon: []const u8 = "",
	exec: []const u8 = "",
	try_exec: []const u8 = "",
	wmclass: []const u8 = "",
	terminal: bool = false,
	dbus: bool = false,
	no_display: bool = false,
	deleted: bool = false,
	actions: []const Action = &.{},

	pub fn shown(self: Entry) bool {
		return !self.deleted and !self.no_display and self.name.len > 0 and (self.exec.len > 0 or self.dbus);
	}
};

pub fn parse(arena: Allocator, body: []const u8, locale: []const u8) !Entry {
	var entry: Entry = .{};
	var actions: std.ArrayList(Action) = .empty;
	var group: union(enum) { none, main, action: usize } = .none;
	var name_rank: u8 = 0;
	var comment_rank: u8 = 0;
	var action_rank: u8 = 0;
	var lines = std.mem.splitScalar(u8, body, '\n');
	while (lines.next()) |raw| {
		const line = std.mem.trim(u8, raw, " \t\r");
		if (line.len == 0 or line[0] == '#') continue;
		if (line[0] == '[') {
			group = .none;
			if (std.mem.eql(u8, line, "[Desktop Entry]")) group = .main;
			if (std.mem.startsWith(u8, line, "[Desktop Action ") and line[line.len - 1] == ']') {
				try actions.append(arena, .{ .id = try arena.dupe(u8, line[16 .. line.len - 1]) });
				group = .{ .action = actions.items.len - 1 };
				action_rank = 0;
			}
			continue;
		}
		const split = std.mem.indexOfScalar(u8, line, '=') orelse continue;
		var key = std.mem.trimEnd(u8, line[0..split], " \t");
		var rank: u8 = 1;
		if (std.mem.indexOfScalar(u8, key, '[')) |open| {
			rank = localeRank(std.mem.trimEnd(u8, key[open + 1 ..], "]"), locale);
			key = key[0..open];
			if (rank == 0) continue;
		}
		const value = try unescape(arena, std.mem.trimStart(u8, line[split + 1 ..], " \t"));
		const on = std.mem.eql(u8, value, "true");
		switch (group) {
			.none => {},
			.main => {
				if (std.mem.eql(u8, key, "Name") and rank > name_rank) {
					entry.name = value;
					name_rank = rank;
				}
				if (std.mem.eql(u8, key, "Comment") and rank > comment_rank) {
					entry.comment = value;
					comment_rank = rank;
				}
				if (std.mem.eql(u8, key, "Icon")) entry.icon = value;
				if (std.mem.eql(u8, key, "Exec")) entry.exec = value;
				if (std.mem.eql(u8, key, "TryExec")) entry.try_exec = value;
				if (std.mem.eql(u8, key, "StartupWMClass")) entry.wmclass = value;
				if (std.mem.eql(u8, key, "Terminal")) entry.terminal = on;
				if (std.mem.eql(u8, key, "DBusActivatable")) entry.dbus = on;
				if (std.mem.eql(u8, key, "NoDisplay")) entry.no_display = on;
				if (std.mem.eql(u8, key, "Hidden")) entry.deleted = on;
			},
			.action => |index| {
				if (std.mem.eql(u8, key, "Name") and rank > action_rank) {
					actions.items[index].name = value;
					action_rank = rank;
				}
				if (std.mem.eql(u8, key, "Exec")) actions.items[index].exec = value;
			},
		}
	}
	entry.actions = actions.items;
	return entry;
}

fn localeRank(tag: []const u8, locale: []const u8) u8 {
	const plain = locale[0 .. std.mem.indexOfAny(u8, locale, ".@") orelse locale.len];
	if (plain.len == 0) return 0;
	if (std.mem.eql(u8, tag, plain)) return 3;
	const language = plain[0 .. std.mem.indexOfScalar(u8, plain, '_') orelse plain.len];
	return if (std.mem.eql(u8, tag, language)) 2 else 0;
}

fn unescape(arena: Allocator, text: []const u8) ![]const u8 {
	if (std.mem.indexOfScalar(u8, text, '\\') == null) return arena.dupe(u8, text);
	var out: std.ArrayList(u8) = .empty;
	var at: usize = 0;
	while (at < text.len) : (at += 1) {
		if (text[at] != '\\' or at + 1 == text.len) {
			try out.append(arena, text[at]);
			continue;
		}
		at += 1;
		switch (text[at]) {
			's' => try out.append(arena, ' '),
			'n' => try out.append(arena, '\n'),
			't' => try out.append(arena, '\t'),
			'r' => try out.append(arena, '\r'),
			'\\' => try out.append(arena, '\\'),
			else => |byte| try out.appendSlice(arena, &.{ '\\', byte }),
		}
	}
	return out.items;
}

pub const Fill = struct { path: []const u8 = "", uri: []const u8 = "", icon: []const u8 = "", name: []const u8 = "", file: []const u8 = "" };

pub fn argv(arena: Allocator, exec: []const u8, fill: Fill) ![]const []const u8 {
	var out: std.ArrayList([]const u8) = .empty;
	var at: usize = 0;
	while (true) {
		while (at < exec.len and (exec[at] == ' ' or exec[at] == '\t')) at += 1;
		if (at == exec.len) break;
		var word: std.ArrayList(u8) = .empty;
		var quoted = false;
		var used_quotes = false;
		var dropped = false;
		while (at < exec.len and (quoted or (exec[at] != ' ' and exec[at] != '\t'))) : (at += 1) {
			const byte = exec[at];
			if (byte == '"') {
				quoted = !quoted;
				used_quotes = true;
			} else if (byte == '\\' and quoted and at + 1 < exec.len) {
				at += 1;
				try word.append(arena, exec[at]);
			} else if (byte == '%') {
				at += 1;
				if (at == exec.len) return error.BadExec;
				switch (exec[at]) {
					'%' => try word.append(arena, '%'),
					'f', 'F' => if (fill.path.len > 0) try word.appendSlice(arena, fill.path) else {
						dropped = true;
					},
					'u', 'U' => if (fill.uri.len > 0) try word.appendSlice(arena, fill.uri) else {
						dropped = true;
					},
					'c' => try word.appendSlice(arena, fill.name),
					'k' => try word.appendSlice(arena, fill.file),
					'i' => if (fill.icon.len > 0) {
						try out.append(arena, "--icon");
						try word.appendSlice(arena, fill.icon);
					} else {
						dropped = true;
					},
					'd', 'D', 'n', 'N', 'v', 'm' => dropped = true,
					else => return error.BadExec,
				}
			} else try word.append(arena, byte);
		}
		if (quoted) return error.BadExec;
		if (word.items.len > 0 or (used_quotes and !dropped)) try out.append(arena, word.items);
	}
	if (out.items.len == 0) return error.BadExec;
	return out.items;
}

pub fn takesTarget(exec: []const u8) bool {
	for ([_][]const u8{ "%f", "%F", "%u", "%U" }) |code| if (std.mem.indexOf(u8, exec, code) != null) return true;
	return false;
}

pub fn percent(writer: *std.Io.Writer, bytes: []const u8, plain: []const u8) !void {
	for (bytes) |byte| {
		if (std.ascii.isAlphanumeric(byte) or std.mem.indexOfScalar(u8, plain, byte) != null) try writer.writeByte(byte) else try writer.print("%{X:0>2}", .{byte});
	}
}

pub fn fileUri(arena: Allocator, path: []const u8) ![]const u8 {
	var out: std.Io.Writer.Allocating = .init(arena);
	try out.writer.writeAll("file://");
	try percent(&out.writer, path, "-_.~!$&'()*+,/:=@");
	return out.written();
}

test "an entry reads in the user's language, with its actions and flags" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const body = "#x\n[Desktop Entry]\nName=Files\nName[es]=Archivos\nName[es_MX]=Archivitos\nName[fr]=Fichiers\nExec=files --new %U\nTerminal=false\nDBusActivatable=true\nActions=win;\n[Desktop Action win]\nName=New Window\nExec=files -w\n[Other]\nName=bad\nHidden=true\n";
	const entry = try parse(arena.allocator(), body, "es_CL.UTF-8");
	try std.testing.expectEqualStrings("Archivos", entry.name);
	try std.testing.expectEqualStrings("Files", (try parse(arena.allocator(), body, "")).name);
	try std.testing.expectEqualStrings("files -w", entry.actions[0].exec);
	try std.testing.expect(entry.shown() and entry.dbus and !entry.deleted);
}

test "exec lines keep quoted words whole and fill or drop their codes" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const cases = [_]struct { []const u8, Fill, []const []const u8 }{
		.{ "\"/opt/My App/run\" --x=\"a \\\"b\\\"\" %f", .{ .path = "/a b.txt" }, &.{ "/opt/My App/run", "--x=a \"b\"", "/a b.txt" } },
		.{ "app %U --rate=5%% %i", .{ .icon = "app" }, &.{ "app", "--rate=5%", "--icon", "app" } },
		.{ "app --title=%c \"\" %u", .{ .name = "My App", .uri = "https://x/?a b" }, &.{ "app", "--title=My App", "", "https://x/?a b" } },
	};
	for (cases) |case| {
		const got = try argv(a, case[0], case[1]);
		try std.testing.expectEqual(case[2].len, got.len);
		for (case[2], got) |want, word| try std.testing.expectEqualStrings(want, word);
	}
	for ([_][]const u8{ "", "app \"open", "app %", "app %q" }) |bad| try std.testing.expectError(error.BadExec, argv(a, bad, .{}));
	try std.testing.expectEqualStrings("file:///a%20b", try fileUri(a, "/a b"));
	try std.testing.expectEqualStrings("file:///x(1)%3B%C3%B1%23", try fileUri(a, "/x(1);ñ#"));
}

const std = @import("std");

pub const Key = struct {
	code: []const u8,
	shift: bool = false,
};

const Hardware = struct {
	name: []const u8,
	qcode: []const u8,
};

const hardware = [_]Hardware{
	.{ .name = "return", .qcode = "ret" },
	.{ .name = "enter", .qcode = "ret" },
	.{ .name = "escape", .qcode = "esc" },
	.{ .name = "space", .qcode = "spc" },
	.{ .name = "arrowup", .qcode = "up" },
	.{ .name = "uparrow", .qcode = "up" },
	.{ .name = "arrowdown", .qcode = "down" },
	.{ .name = "downarrow", .qcode = "down" },
	.{ .name = "arrowleft", .qcode = "left" },
	.{ .name = "leftarrow", .qcode = "left" },
	.{ .name = "arrowright", .qcode = "right" },
	.{ .name = "rightarrow", .qcode = "right" },
	.{ .name = "pageup", .qcode = "pgup" },
	.{ .name = "pagedown", .qcode = "pgdn" },
	.{ .name = "del", .qcode = "delete" },
	.{ .name = "ins", .qcode = "insert" },
	.{ .name = "xf86audioraisevolume", .qcode = "volumeup" },
	.{ .name = "xf86volumeup", .qcode = "volumeup" },
	.{ .name = "volumeup", .qcode = "volumeup" },
	.{ .name = "volup", .qcode = "volumeup" },
	.{ .name = "raisevolume", .qcode = "volumeup" },
	.{ .name = "xf86audiolowervolume", .qcode = "volumedown" },
	.{ .name = "xf86volumedown", .qcode = "volumedown" },
	.{ .name = "volumedown", .qcode = "volumedown" },
	.{ .name = "voldown", .qcode = "volumedown" },
	.{ .name = "lowervolume", .qcode = "volumedown" },
	.{ .name = "xf86audiomute", .qcode = "audiomute" },
	.{ .name = "audiomute", .qcode = "audiomute" },
	.{ .name = "mute", .qcode = "audiomute" },
	.{ .name = "togglemute", .qcode = "audiomute" },
	.{ .name = "xf86audionext", .qcode = "audionext" },
	.{ .name = "audionext", .qcode = "audionext" },
	.{ .name = "nextsong", .qcode = "audionext" },
	.{ .name = "nexttrack", .qcode = "audionext" },
	.{ .name = "xf86audioprev", .qcode = "audioprev" },
	.{ .name = "audioprev", .qcode = "audioprev" },
	.{ .name = "previoussong", .qcode = "audioprev" },
	.{ .name = "previoustrack", .qcode = "audioprev" },
	.{ .name = "xf86audioplay", .qcode = "audioplay" },
	.{ .name = "audioplay", .qcode = "audioplay" },
	.{ .name = "xf86audiopause", .qcode = "audioplay" },
	.{ .name = "playpause", .qcode = "audioplay" },
	.{ .name = "xf86audiostop", .qcode = "audiostop" },
	.{ .name = "audiostop", .qcode = "audiostop" },
	.{ .name = "stopcd", .qcode = "audiostop" },
	.{ .name = "xf86mail", .qcode = "mail" },
	.{ .name = "mail", .qcode = "mail" },
	.{ .name = "xf86calculator", .qcode = "calculator" },
	.{ .name = "calculator", .qcode = "calculator" },
	.{ .name = "xf86forward", .qcode = "forward" },
	.{ .name = "forward", .qcode = "forward" },
	.{ .name = "xf86print", .qcode = "print" },
	.{ .name = "print", .qcode = "print" },
	.{ .name = "sysrq", .qcode = "sysrq" },
	.{ .name = "super", .qcode = "meta_l" },
	.{ .name = "superl", .qcode = "meta_l" },
	.{ .name = "metaleft", .qcode = "meta_l" },
	.{ .name = "metaright", .qcode = "meta_r" },
	.{ .name = "compose", .qcode = "compose" },
};

pub fn hardwareOf(name: []const u8) ?[]const u8 {
	for (hardware) |entry| {
		if (sameName(name, entry.name)) return entry.qcode;
	}

	return null;
}

fn sameName(name: []const u8, known: []const u8) bool {
	var index: usize = 0;
	var known_index: usize = 0;

	while (true) {
		while (index < name.len and separator(name[index])) index += 1;
		if (index >= name.len) break;
		if (known_index >= known.len) return false;
		if (std.ascii.toLower(name[index]) != known[known_index]) return false;

		index += 1;
		known_index += 1;
	}

	return known_index == known.len;
}

fn separator(byte: u8) bool {
	return byte == '-' or byte == '_' or byte == '.' or byte == ' ';
}

pub fn keyOf(char: u8) ?Key {
	if (char >= 'a' and char <= 'z') return .{ .code = letter(char) };
	if (char >= 'A' and char <= 'Z') return .{ .code = letter(char + 32), .shift = true };
	if (char >= '0' and char <= '9') return .{ .code = digit(char) };

	return switch (char) {
		' ' => .{ .code = "spc" },
		'\n', '\r' => .{ .code = "ret" },
		'\t' => .{ .code = "tab" },
		'-' => .{ .code = "minus" },
		'=' => .{ .code = "equal" },
		'[' => .{ .code = "bracket_left" },
		']' => .{ .code = "bracket_right" },
		'\\' => .{ .code = "backslash" },
		';' => .{ .code = "semicolon" },
		'\'' => .{ .code = "apostrophe" },
		'`' => .{ .code = "grave_accent" },
		',' => .{ .code = "comma" },
		'.' => .{ .code = "dot" },
		'/' => .{ .code = "slash" },
		'!' => .{ .code = "1", .shift = true },
		'@' => .{ .code = "2", .shift = true },
		'#' => .{ .code = "3", .shift = true },
		'$' => .{ .code = "4", .shift = true },
		'%' => .{ .code = "5", .shift = true },
		'^' => .{ .code = "6", .shift = true },
		'&' => .{ .code = "7", .shift = true },
		'*' => .{ .code = "8", .shift = true },
		'(' => .{ .code = "9", .shift = true },
		')' => .{ .code = "0", .shift = true },
		'_' => .{ .code = "minus", .shift = true },
		'+' => .{ .code = "equal", .shift = true },
		'{' => .{ .code = "bracket_left", .shift = true },
		'}' => .{ .code = "bracket_right", .shift = true },
		'|' => .{ .code = "backslash", .shift = true },
		':' => .{ .code = "semicolon", .shift = true },
		'"' => .{ .code = "apostrophe", .shift = true },
		'~' => .{ .code = "grave_accent", .shift = true },
		'<' => .{ .code = "comma", .shift = true },
		'>' => .{ .code = "dot", .shift = true },
		'?' => .{ .code = "slash", .shift = true },
		else => null,
	};
}

fn letter(char: u8) []const u8 {
	return switch (char) {
		'a' => "a",
		'b' => "b",
		'c' => "c",
		'd' => "d",
		'e' => "e",
		'f' => "f",
		'g' => "g",
		'h' => "h",
		'i' => "i",
		'j' => "j",
		'k' => "k",
		'l' => "l",
		'm' => "m",
		'n' => "n",
		'o' => "o",
		'p' => "p",
		'q' => "q",
		'r' => "r",
		's' => "s",
		't' => "t",
		'u' => "u",
		'v' => "v",
		'w' => "w",
		'x' => "x",
		'y' => "y",
		'z' => "z",
		else => "",
	};
}

fn digit(char: u8) []const u8 {
	return switch (char) {
		'0' => "0",
		'1' => "1",
		'2' => "2",
		'3' => "3",
		'4' => "4",
		'5' => "5",
		'6' => "6",
		'7' => "7",
		'8' => "8",
		'9' => "9",
		else => "",
	};
}

const Sym = struct { qcode: []const u8, sym: []const u8 };

const syms = [_]Sym{
	.{ .qcode = "ctrl", .sym = "Control_L" },
	.{ .qcode = "control", .sym = "Control_L" },
	.{ .qcode = "ctrl_r", .sym = "Control_R" },
	.{ .qcode = "alt", .sym = "Alt_L" },
	.{ .qcode = "alt_r", .sym = "Alt_R" },
	.{ .qcode = "shift", .sym = "Shift_L" },
	.{ .qcode = "shift_r", .sym = "Shift_R" },
	.{ .qcode = "meta_l", .sym = "Super_L" },
	.{ .qcode = "logo", .sym = "Super_L" },
	.{ .qcode = "win", .sym = "Super_L" },
	.{ .qcode = "meta", .sym = "Super_L" },
	.{ .qcode = "meta_r", .sym = "Super_R" },
	.{ .qcode = "ret", .sym = "Return" },
	.{ .qcode = "esc", .sym = "Escape" },
	.{ .qcode = "spc", .sym = "space" },
	.{ .qcode = "tab", .sym = "Tab" },
	.{ .qcode = "backspace", .sym = "BackSpace" },
	.{ .qcode = "delete", .sym = "Delete" },
	.{ .qcode = "insert", .sym = "Insert" },
	.{ .qcode = "home", .sym = "Home" },
	.{ .qcode = "end", .sym = "End" },
	.{ .qcode = "pgup", .sym = "Prior" },
	.{ .qcode = "pgdn", .sym = "Next" },
	.{ .qcode = "up", .sym = "Up" },
	.{ .qcode = "down", .sym = "Down" },
	.{ .qcode = "left", .sym = "Left" },
	.{ .qcode = "right", .sym = "Right" },
	.{ .qcode = "minus", .sym = "minus" },
	.{ .qcode = "equal", .sym = "equal" },
	.{ .qcode = "comma", .sym = "comma" },
	.{ .qcode = "dot", .sym = "period" },
	.{ .qcode = "slash", .sym = "slash" },
	.{ .qcode = "semicolon", .sym = "semicolon" },
	.{ .qcode = "apostrophe", .sym = "apostrophe" },
	.{ .qcode = "bracket_left", .sym = "bracketleft" },
	.{ .qcode = "bracket_right", .sym = "bracketright" },
	.{ .qcode = "backslash", .sym = "backslash" },
	.{ .qcode = "grave_accent", .sym = "grave" },
	.{ .qcode = "volumeup", .sym = "XF86AudioRaiseVolume" },
	.{ .qcode = "volumedown", .sym = "XF86AudioLowerVolume" },
	.{ .qcode = "audiomute", .sym = "XF86AudioMute" },
	.{ .qcode = "audionext", .sym = "XF86AudioNext" },
	.{ .qcode = "audioprev", .sym = "XF86AudioPrev" },
	.{ .qcode = "audioplay", .sym = "XF86AudioPlay" },
	.{ .qcode = "audiostop", .sym = "XF86AudioStop" },
	.{ .qcode = "mail", .sym = "XF86Mail" },
	.{ .qcode = "calculator", .sym = "XF86Calculator" },
	.{ .qcode = "forward", .sym = "XF86Forward" },
	.{ .qcode = "print", .sym = "Print" },
	.{ .qcode = "sysrq", .sym = "Sys_Req" },
	.{ .qcode = "compose", .sym = "Multi_key" },
};

pub fn keysym(allocator: std.mem.Allocator, name: []const u8) ![]const u8 {
	const lower = try std.ascii.allocLowerString(allocator, name);
	const qcode = hardwareOf(name) orelse lower;
	for (syms) |entry| if (std.mem.eql(u8, entry.qcode, qcode)) return entry.sym;
	if (qcode.len >= 2 and qcode[0] == 'f' and std.ascii.isDigit(qcode[1])) return std.fmt.allocPrint(allocator, "F{s}", .{qcode[1..]});
	return if (qcode.len == 1) qcode else name;
}

pub fn qcodeOf(allocator: std.mem.Allocator, sym: []const u8) ![]const u8 {
	for (syms) |entry| if (std.mem.eql(u8, entry.sym, sym)) return entry.qcode;
	if (sym.len == 1) if (keyOf(sym[0])) |key| return key.code;
	return std.ascii.allocLowerString(allocator, sym);
}

test "names map to one keysym and back to a qemu key" {
	var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	const cases = [_][3][]const u8{ .{ "Return", "Return", "ret" }, .{ "XF86AudioRaiseVolume", "XF86AudioRaiseVolume", "volumeup" }, .{ "f9", "F9", "f9" }, .{ "A", "a", "a" }, .{ "Ctrl", "Control_L", "ctrl" }, .{ "super", "Super_L", "meta_l" }, .{ "spc", "space", "spc" }, .{ "arrow-right", "Right", "right" }, .{ "ArrowUp", "Up", "up" }, .{ "left_arrow", "Left", "left" }, .{ "Down", "Down", "down" }, .{ "PageDown", "Next", "pgdn" }, .{ "Page_Up", "Prior", "pgup" }, .{ "Del", "Delete", "delete" }, .{ "/", "/", "slash" } };
	for (cases) |case| {
		try std.testing.expectEqualStrings(case[1], try keysym(a, case[0]));
		try std.testing.expectEqualStrings(case[2], try qcodeOf(a, case[1]));
	}
}

test "shifted punctuation carries the shift" {
	try std.testing.expectEqualStrings("1", keyOf('!').?.code);
	try std.testing.expect(keyOf('!').?.shift);
	try std.testing.expectEqualStrings("a", keyOf('A').?.code);
	try std.testing.expect(keyOf('A').?.shift);
}

test "hardware names ignore case and separators" {
	try std.testing.expectEqualStrings("volumeup", hardwareOf("XF86AudioRaiseVolume").?);
	try std.testing.expectEqualStrings("volumeup", hardwareOf("volume-up").?);
	try std.testing.expectEqualStrings("volumedown", hardwareOf("volume_down").?);
	try std.testing.expectEqualStrings("audiomute", hardwareOf("Mute").?);
	try std.testing.expectEqualStrings("meta_l", hardwareOf("Super_L").?);
	try std.testing.expectEqualStrings("ret", hardwareOf("Return").?);
	try std.testing.expectEqualStrings("esc", hardwareOf("Escape").?);
	try std.testing.expectEqualStrings("spc", hardwareOf("Space").?);
	try std.testing.expectEqualStrings("spc", hardwareOf("space").?);
	try std.testing.expect(hardwareOf("a") == null);
	try std.testing.expect(hardwareOf("raisevolumeup") == null);
}

const std = @import("std");
const proc = @import("../../lib/sys/proc.zig");
const sock = @import("../../lib/sys/sock.zig");

const linux = std.os.linux;
const Allocator = std.mem.Allocator;
const Io = std.Io;

pub const magic: u32 = 0x44524759;
pub const version: u8 = 1;
pub const header_len = 22;
pub const cell_len = 12;
pub const default_bg: u32 = 0xffffffff;
pub const cell_w: u16 = 10;
pub const cell_h: u16 = 20;
pub const max_cols = 512;
pub const max_rows = 256;

pub const Header = struct {
	seq: u32,
	cols: u16,
	rows: u16,
	atlas: u8,
	cell_w: u16 = cell_w,
	cell_h: u16 = cell_h,
	bg: u32,
};

pub fn encodeHeader(out: *[header_len]u8, header: Header) void {
	std.mem.writeInt(u32, out[0..4], magic, .little);
	out[4] = version;
	std.mem.writeInt(u32, out[5..9], header.seq, .little);
	std.mem.writeInt(u16, out[9..11], header.cols, .little);
	std.mem.writeInt(u16, out[11..13], header.rows, .little);
	out[13] = header.atlas;
	std.mem.writeInt(u16, out[14..16], header.cell_w, .little);
	std.mem.writeInt(u16, out[16..18], header.cell_h, .little);
	std.mem.writeInt(u32, out[18..22], header.bg, .little);
}

pub fn decodeHeader(bytes: []const u8) ?Header {
	if (bytes.len < header_len) return null;
	if (std.mem.readInt(u32, bytes[0..4], .little) != magic or bytes[4] != version) return null;
	const header: Header = .{
		.seq = std.mem.readInt(u32, bytes[5..9], .little),
		.cols = std.mem.readInt(u16, bytes[9..11], .little),
		.rows = std.mem.readInt(u16, bytes[11..13], .little),
		.atlas = bytes[13],
		.cell_w = std.mem.readInt(u16, bytes[14..16], .little),
		.cell_h = std.mem.readInt(u16, bytes[16..18], .little),
		.bg = std.mem.readInt(u32, bytes[18..22], .little),
	};
	if (header.cols == 0 or header.rows == 0 or header.cols > max_cols or header.rows > max_rows) return null;
	return header;
}

pub fn frameLen(header: Header) usize {
	return header_len + @as(usize, header.cols) * header.rows * cell_len;
}

pub fn socketPath(io: Io, allocator: Allocator) ![]u8 {
	return std.fmt.allocPrint(allocator, "{s}/yudaemond-grid.sock", .{proc.runtimeDir(io, allocator)});
}

pub const Status = struct {
	id: []const u8,
	title: []const u8,
	atlas: []const u8,
	socket: []const u8,
	state: []const u8,
	cols: u16,
	rows: u16,
	seq: u32,
	clients: usize,
};

/// Text rows of a frame, the way a terminal shows it: one line per row, trailing blanks trimmed.
pub fn frameText(allocator: Allocator, frame: []const u8) ![]u8 {
	const header = decodeHeader(frame) orelse return error.BadFrame;
	if (frame.len < frameLen(header)) return error.BadFrame;
	var out: std.Io.Writer.Allocating = .init(allocator);
	errdefer out.deinit();
	var row: usize = 0;
	while (row < header.rows) : (row += 1) {
		var line: std.ArrayListUnmanaged(u8) = .empty;
		defer line.deinit(allocator);
		var wide = false;
		var col: usize = 0;
		while (col < header.cols) : (col += 1) {
			const at = header_len + (row * header.cols + col) * cell_len;
			const cp = std.mem.readInt(u32, frame[at..][0..4], .little);
			const after_wide = wide;
			wide = isWide(cp);
			if (cp == 0) {
				if (!after_wide) try line.append(allocator, ' ');
				continue;
			}
			var utf8: [4]u8 = undefined;
			const n = std.unicode.utf8Encode(@intCast(@min(cp, 0x10ffff)), &utf8) catch {
				try line.append(allocator, '?');
				continue;
			};
			try line.appendSlice(allocator, utf8[0..n]);
		}
		try out.writer.writeAll(std.mem.trimEnd(u8, line.items, " "));
		try out.writer.writeAll("\n");
	}
	return out.toOwnedSlice();
}

fn isWide(cp: u32) bool {
	return (cp >= 0x1100 and cp <= 0x115f) or (cp >= 0x2e80 and cp <= 0xa4cf) or (cp >= 0xac00 and cp <= 0xd7a3) or (cp >= 0xf900 and cp <= 0xfaff) or (cp >= 0xfe30 and cp <= 0xfe4f) or (cp >= 0xff00 and cp <= 0xff60) or (cp >= 0xffe0 and cp <= 0xffe6) or (cp >= 0x1f300 and cp <= 0x1f64f) or (cp >= 0x1f900 and cp <= 0x1f9ff) or (cp >= 0x20000 and cp <= 0x3fffd);
}

test "a grid header round trips and rejects foreign bytes" {
	var bytes: [header_len]u8 = undefined;
	encodeHeader(&bytes, .{ .seq = 7, .cols = 192, .rows = 54, .atlas = 1, .bg = 0x101010 });
	try std.testing.expectEqualStrings("YGRD", bytes[0..4]);
	const header = decodeHeader(&bytes).?;
	try std.testing.expectEqual(@as(u32, 7), header.seq);
	try std.testing.expectEqual(@as(u16, 192), header.cols);
	try std.testing.expectEqual(@as(u16, 54), header.rows);
	try std.testing.expectEqual(@as(u8, 1), header.atlas);
	try std.testing.expectEqual(cell_w, header.cell_w);
	try std.testing.expectEqual(@as(u32, 0x101010), header.bg);
	try std.testing.expectEqual(@as(usize, header_len + 192 * 54 * 12), frameLen(header));

	bytes[4] = 9;
	try std.testing.expect(decodeHeader(&bytes) == null);
	try std.testing.expect(decodeHeader(bytes[0..10]) == null);
}

/// Reads one frame from a grid socket; the caller owns it.
pub fn readFrame(allocator: Allocator, fd: i32) ![]u8 {
	var head: [header_len]u8 = undefined;
	try readExact(fd, &head);
	const header = decodeHeader(&head) orelse return error.BadFrame;
	const frame = try allocator.alloc(u8, frameLen(header));
	errdefer allocator.free(frame);
	@memcpy(frame[0..header_len], &head);
	try readExact(fd, frame[header_len..]);
	return frame;
}

fn readExact(fd: i32, out: []u8) !void {
	var got: usize = 0;
	while (got < out.len) {
		const n = linux.read(fd, out[got..].ptr, out.len - got);
		if (sock.failed(n)) return error.ReadFailed;
		if (n == 0) return error.Closed;
		got += n;
	}
}

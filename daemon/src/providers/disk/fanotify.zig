const std = @import("std");
const linux = std.os.linux;

pub const Event = struct {
	mask: u64,
	pid: i32,
	name: []const u8,
	overflow: bool,
};

pub const Watcher = struct {
	fd: i32,

	pub fn init() !Watcher {
		const flags: linux.fanotify.InitFlags = .{
			.CLOEXEC = true,
			.NONBLOCK = true,
			.CLASS = .NOTIF,
			.REPORT_FID = true,
			.REPORT_DIR_FID = true,
			.REPORT_NAME = true,
			.UNLIMITED_QUEUE = true,
		};
		const event_flags: u32 = @bitCast(std.posix.O{ .ACCMODE = .RDONLY });
		const result = linux.fanotify_init(flags, event_flags);
		if (linux.errno(result) != .SUCCESS) return error.FanotifyUnavailable;
		return .{ .fd = @intCast(result) };
	}

	pub fn close(self: *Watcher) void {
		_ = linux.close(self.fd);
	}

	pub fn mark(self: *Watcher, path: []const u8) !void {
		const z = try std.heap.smp_allocator.allocSentinel(u8, path.len, 0);
		defer std.heap.smp_allocator.free(z);
		@memcpy(z, path);

		const flags: linux.fanotify.MarkFlags = .{ .ADD = true, .FILESYSTEM = true };
		const mask: linux.fanotify.MarkMask = .{
			.CREATE = true,
			.DELETE = true,
			.MOVED_FROM = true,
			.MOVED_TO = true,
			.MODIFY = true,
			.CLOSE_WRITE = true,
			.ONDIR = true,
		};

		var result = linux.fanotify_mark(self.fd, flags, mask, linux.AT.FDCWD, z.ptr);
		if (linux.errno(result) != .SUCCESS) {
			const mount_flags: linux.fanotify.MarkFlags = .{ .ADD = true, .MOUNT = true };
			result = linux.fanotify_mark(self.fd, mount_flags, mask, linux.AT.FDCWD, z.ptr);
		}
		if (linux.errno(result) != .SUCCESS) return error.MarkFailed;
	}

	pub fn markDir(self: *Watcher, path: []const u8) !void {
		const z = try std.heap.smp_allocator.allocSentinel(u8, path.len, 0);
		defer std.heap.smp_allocator.free(z);
		@memcpy(z, path);

		const flags: linux.fanotify.MarkFlags = .{ .ADD = true };
		const mask: linux.fanotify.MarkMask = .{
			.CREATE = true,
			.DELETE = true,
			.MOVED_FROM = true,
			.MOVED_TO = true,
			.MODIFY = true,
			.CLOSE_WRITE = true,
			.EVENT_ON_CHILD = true,
			.ONDIR = true,
		};

		const result = linux.fanotify_mark(self.fd, flags, mask, linux.AT.FDCWD, z.ptr);
		if (linux.errno(result) != .SUCCESS) return error.MarkFailed;
	}

	pub const Batch = struct {
		events: []const Event,
		next: usize = 0,

		pub fn take(self: *Batch) ?Event {
			if (self.next >= self.events.len) return null;
			const event = self.events[self.next];
			self.next += 1;
			return event;
		}
	};

	pub fn read(self: *Watcher, buffer: []align(8) u8) !Batch {
		const count = linux.read(self.fd, buffer.ptr, buffer.len);
		const err = linux.errno(count);
		if (err == .AGAIN) return .{ .events = &.{} };
		if (err != .SUCCESS) return error.ReadFailed;
		if (count == 0) return .{ .events = &.{} };

		var events: std.ArrayList(Event) = .empty;
		errdefer events.deinit(std.heap.smp_allocator);

		var walk: Events = .{ .bytes = buffer[0..count] };
		while (walk.next()) |item| {
			try events.append(std.heap.smp_allocator, .{
				.mask = @bitCast(item.meta.mask),
				.pid = item.meta.pid,
				.name = infoName(item),
				.overflow = item.meta.mask.Q_OVERFLOW,
			});
			if (item.meta.fd >= 0) _ = linux.close(item.meta.fd);
		}

		return .{ .events = try events.toOwnedSlice(std.heap.smp_allocator) };
	}
};

/// Walks a fanotify read buffer one event at a time.
pub const Events = struct {
	bytes: []const u8,
	offset: usize = 0,

	pub const Item = struct {
		meta: *align(1) const linux.fanotify.event_metadata,
		record: []const u8,

		/// The record's info headers after the metadata, each with its offset in `record`.
		pub fn infos(self: Item) Infos {
			return .{ .record = self.record, .at = self.meta.metadata_len };
		}
	};

	pub fn next(self: *Events) ?Item {
		if (self.offset + @sizeOf(linux.fanotify.event_metadata) > self.bytes.len) return null;
		const meta: *align(1) const linux.fanotify.event_metadata = @ptrCast(&self.bytes[self.offset]);
		if (meta.event_len < @sizeOf(linux.fanotify.event_metadata)) return null;
		const record = self.bytes[self.offset..@min(self.bytes.len, self.offset + meta.event_len)];
		self.offset += meta.event_len;
		return .{ .meta = meta, .record = record };
	}
};

pub const Infos = struct {
	record: []const u8,
	at: usize,

	pub const Info = struct { header: *align(1) const linux.fanotify.event_info_header, at: usize };

	pub fn next(self: *Infos) ?Info {
		if (self.at + @sizeOf(linux.fanotify.event_info_header) > self.record.len) return null;
		const header: *align(1) const linux.fanotify.event_info_header = @ptrCast(&self.record[self.at]);
		if (header.len < @sizeOf(linux.fanotify.event_info_header)) return null;
		const info: Info = .{ .header = header, .at = self.at };
		self.at += header.len;
		return info;
	}
};

/// Offset of the `file_handle` inside a DFID or DFID_NAME info.
pub const handle_offset = @sizeOf(linux.fanotify.event_info_header) + @sizeOf(linux.kernel_fsid_t);

pub fn freeBatch(batch: Watcher.Batch) void {
	if (batch.events.len > 0) std.heap.smp_allocator.free(batch.events);
}

fn infoName(item: Events.Item) []const u8 {
	var infos = item.infos();
	while (infos.next()) |info| {
		const end = @min(item.record.len, info.at + info.header.len);
		if (info.header.info_type != .DFID_NAME or info.at + handle_offset + @sizeOf(linux.file_handle) > end) continue;
		const handle: *align(1) const linux.file_handle = @ptrCast(&item.record[info.at + handle_offset]);
		const name_start = info.at + handle_offset + @sizeOf(linux.file_handle) + handle.handle_bytes;
		if (name_start < end) return std.mem.sliceTo(item.record[name_start..end], 0);
	}
	return "";
}

pub fn describe(mask: u64) []const u8 {
	const bits: linux.fanotify.MarkMask = @bitCast(mask);
	if (bits.CREATE) return "create";
	if (bits.DELETE) return "delete";
	if (bits.MOVED_FROM or bits.MOVED_TO) return "move";
	if (bits.CLOSE_WRITE or bits.MODIFY) return "write";
	if (bits.Q_OVERFLOW) return "overflow";
	return "event";
}

test "a fanotify mask describes the change" {
	const create: linux.fanotify.MarkMask = .{ .CREATE = true };
	try std.testing.expectEqualStrings("create", describe(@bitCast(create)));

	const write: linux.fanotify.MarkMask = .{ .MODIFY = true };
	try std.testing.expectEqualStrings("write", describe(@bitCast(write)));
}

test "the event walker finds the name in a DFID_NAME record" {
	const meta_len = @sizeOf(linux.fanotify.event_metadata);
	const name = "hello.txt";
	const info_len = handle_offset + @sizeOf(linux.file_handle) + 4 + name.len + 1;
	var buffer: [meta_len + info_len + 8]u8 align(8) = @splat(0);

	const meta: *align(1) linux.fanotify.event_metadata = @ptrCast(&buffer[0]);
	meta.event_len = meta_len + info_len;
	meta.metadata_len = meta_len;
	meta.vers = 3;
	meta.fd = -1;
	meta.mask = .{ .CREATE = true };

	const header: *align(1) linux.fanotify.event_info_header = @ptrCast(&buffer[meta_len]);
	header.info_type = .DFID_NAME;
	header.len = info_len;
	const handle: *align(1) linux.file_handle = @ptrCast(&buffer[meta_len + handle_offset]);
	handle.handle_bytes = 4;
	@memcpy(buffer[meta_len + handle_offset + @sizeOf(linux.file_handle) + 4 ..][0..name.len], name);

	var events: Events = .{ .bytes = buffer[0 .. meta_len + info_len] };
	const item = events.next() orelse return error.NoEvent;
	try std.testing.expectEqualStrings(name, infoName(item));
	try std.testing.expect(events.next() == null);
}

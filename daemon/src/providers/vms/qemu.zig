const std = @import("std");
const vsock = @import("vsock.zig");

const Allocator = std.mem.Allocator;

pub const Audio = enum { none, pa, alsa };

pub const Config = struct {
	name: []const u8,
	dir: []const u8,
	disk: []const u8,
	dotfiles: []const u8,
	wallpaper_dir: []const u8 = "",
	state: bool = false,
	cores: u32,
	mem_mb: u32,
	cid: u32,
	key_file: []const u8 = "",
	gl: bool,
	vulkan: bool = false,
	audio: Audio = .none,
	audio_index: u8 = 0,
	net: bool = true,
	share_count: usize = 0,
	kernel: []const u8 = "",
	initrd: []const u8 = "",
	cmdline: []const u8 = "",
};

pub fn binary() []const u8 {
	return if (std.c.getenv("YUDAE_QEMU")) |value| std.mem.span(value) else "qemu-system-x86_64";
}

pub fn args(allocator: Allocator, config: Config) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;

	const qmp = try std.fs.path.join(allocator, &.{ config.dir, "qmp.sock" });
	const serial = try std.fs.path.join(allocator, &.{ config.dir, "serial.log" });
	const vfs = try std.fs.path.join(allocator, &.{ config.dir, "virtiofsd.sock" });
	const wall = try std.fs.path.join(allocator, &.{ config.dir, "wallpaper.sock" });

	try list.append(allocator, binary());
	try addPair(allocator, &list, "-name", try std.fmt.allocPrint(allocator, "yudae-{s}", .{config.name}));
	try addPair(allocator, &list, "-machine", "q35,accel=kvm");
	try addPair(allocator, &list, "-rtc", "base=utc,clock=host");
	try list.append(allocator, "-nodefaults");
	try addPair(allocator, &list, "-cpu", "host");
	try addPair(allocator, &list, "-smp", try std.fmt.allocPrint(allocator, "{d}", .{config.cores}));
	try addPair(allocator, &list, "-m", try std.fmt.allocPrint(allocator, "{d}M", .{config.mem_mb}));
	try addPair(allocator, &list, "-object", try std.fmt.allocPrint(allocator, "memory-backend-memfd,id=mem,size={d}M,share=on", .{config.mem_mb}));
	try addPair(allocator, &list, "-numa", "node,memdev=mem");
	try addPair(allocator, &list, "-drive", try std.fmt.allocPrint(allocator, "file={s},if=virtio,format=qcow2,cache=none,aio=io_uring,id=disk0", .{config.disk}));
	switch (config.audio) {
		.alsa => try addPair(allocator, &list, "-audiodev", try std.fmt.allocPrint(allocator, "alsa,id=snd0,out.dev=yudae{d},out.frequency=48000,out.channels=2,out.format=s16", .{config.audio_index})),
		.pa => try addPair(allocator, &list, "-audiodev", "pa,id=snd0"),
		.none => try addPair(allocator, &list, "-audiodev", "none,id=snd0"),
	}
	try addPair(allocator, &list, "-device", "ich9-intel-hda");
	try addPair(allocator, &list, "-device", "hda-output,audiodev=snd0");

	if (config.gl) {
		try addPair(allocator, &list, "-device", if (config.vulkan) "virtio-gpu-gl-pci,xres=2560,yres=1440,max_outputs=1,blob=on,hostmem=4G,venus=on" else "virtio-gpu-gl-pci,xres=2560,yres=1440,max_outputs=1");
	} else {
		try addPair(allocator, &list, "-device", "virtio-gpu-pci,xres=2560,yres=1440,max_outputs=1");
	}

	try addPair(allocator, &list, "-device", "virtio-balloon-pci,free-page-reporting=on,deflate-on-oom=on");
	try addPair(allocator, &list, "-device", try std.fmt.allocPrint(allocator, "vhost-vsock-pci,guest-cid={d}", .{config.cid}));
	if (config.key_file.len > 0) try addPair(allocator, &list, "-fw_cfg", try std.fmt.allocPrint(allocator, "name=opt/io.systemd.credentials/{s},file={s}", .{ vsock.key_name, config.key_file }));
	if (config.dotfiles.len > 0) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=vfs0,path={s}", .{vfs}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=vfs0,tag=dotfiles");
	}
	for (0..config.share_count) |i| {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=share{d},path={s}/share{d}.sock", .{ i, config.dir, i }));
		try addPair(allocator, &list, "-device", try std.fmt.allocPrint(allocator, "vhost-user-fs-pci,chardev=share{d},tag=share{d}", .{ i, i }));
	}

	if (config.wallpaper_dir.len > 0) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=wall0,path={s}", .{wall}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=wall0,tag=wallpaper");
	}
	if (config.state) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=state0,path={s}/state.sock", .{config.dir}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=state0,tag=yudae-state");
	}
	try addPair(allocator, &list, "-vga", "none");
	try addPair(allocator, &list, "-device", "virtio-rng-pci");
	try addPair(allocator, &list, "-device", "virtio-tablet-pci");
	try addPair(allocator, &list, "-device", "virtio-keyboard-pci");
	if (config.net) {
		try addPair(allocator, &list, "-netdev", try std.fmt.allocPrint(allocator, "stream,id=net0,server=off,addr.type=unix,addr.path={s}/passt.sock", .{config.dir}));
		try addPair(allocator, &list, "-device", "virtio-net-pci,netdev=net0");
	}
	try addPair(allocator, &list, "-qmp", try std.fmt.allocPrint(allocator, "unix:{s},server=on,wait=off", .{qmp}));
	try addPair(allocator, &list, "-serial", try std.fmt.allocPrint(allocator, "file:{s}", .{serial}));
	try addPair(allocator, &list, "-monitor", "none");
	try addPair(allocator, &list, "-display", if (config.gl) "egl-headless" else "none");
	if (config.kernel.len > 0) {
		try addPair(allocator, &list, "-kernel", config.kernel);
		try addPair(allocator, &list, "-append", config.cmdline);
		if (config.initrd.len > 0) try addPair(allocator, &list, "-initrd", config.initrd);
	}
	try list.append(allocator, "-no-reboot");

	return list.toOwnedSlice(allocator);
}

fn addPair(allocator: Allocator, list: *std.ArrayList([]const u8), flag: []const u8, value: []const u8) !void {
	try list.append(allocator, flag);
	try list.append(allocator, value);
}

test "vulkan reaches the guest only on the gl card" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var config: Config = .{ .name = "t", .dir = "/r", .disk = "/r/d", .dotfiles = "/d", .cores = 2, .mem_mb = 2048, .cid = 3, .gl = true, .vulkan = true };
	const on = try std.mem.join(a, " ", try args(a, config));
	try std.testing.expect(std.mem.indexOf(u8, on, "virtio-gpu-gl-pci,xres=2560,yres=1440,max_outputs=1,blob=on,hostmem=4G,venus=on") != null);
	config.gl = false;
	const off = try std.mem.join(a, " ", try args(a, config));
	try std.testing.expect(std.mem.indexOf(u8, off, "venus") == null);
	config.net = false;
	try std.testing.expect(std.mem.indexOf(u8, try std.mem.join(a, " ", try args(a, config)), "virtio-net-pci") == null);
	config.share_count = 1;
	const with_share = try std.mem.join(a, " ", try args(a, config));
	try std.testing.expect(std.mem.indexOf(u8, with_share, "socket,id=share0,path=/r/share0.sock") != null);
	try std.testing.expect(std.mem.indexOf(u8, with_share, "vhost-user-fs-pci,chardev=share0,tag=share0") != null);
	config.dotfiles = "";
	try std.testing.expect(std.mem.indexOf(u8, try std.mem.join(a, " ", try args(a, config)), "tag=dotfiles") == null);
}

test "an initrd rides along with a kernel and a disk without one boots from firmware" {
	var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
	defer arena.deinit();
	const a = arena.allocator();
	var config: Config = .{ .name = "t", .dir = "/r", .disk = "/r/d", .dotfiles = "/d", .cores = 2, .mem_mb = 2048, .cid = 3, .gl = false, .kernel = "/i/vmlinuz", .initrd = "/i/initrd", .cmdline = "root=/dev/vda" };
	const direct = try std.mem.join(a, " ", try args(a, config));
	try std.testing.expect(std.mem.indexOf(u8, direct, "-kernel /i/vmlinuz -append root=/dev/vda -initrd /i/initrd") != null);
	config.initrd = "";
	try std.testing.expect(std.mem.indexOf(u8, try std.mem.join(a, " ", try args(a, config)), "-initrd") == null);
	config.kernel = "";
	const disk = try std.mem.join(a, " ", try args(a, config));
	try std.testing.expect(std.mem.indexOf(u8, disk, "-kernel") == null and std.mem.indexOf(u8, disk, "-append") == null);
}

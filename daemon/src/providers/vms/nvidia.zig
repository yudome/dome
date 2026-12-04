const std = @import("std");
const sock = @import("../../primitives/sock.zig");
const proc = @import("../../primitives/proc.zig");
const exec = @import("../../primitives/exec.zig");

const Io = std.Io;
const Allocator = std.mem.Allocator;

pub const Paths = struct {
	qemu: []const u8,
	backend: []const u8,
	userspace: []const u8,
	share: []const u8,
};

pub fn paths(io: Io, allocator: Allocator) !Paths {
	const home = proc.home(io, allocator);
	const installed = "/opt/conduit/bin/qemu-system-x86_64";
	const local = try std.fmt.allocPrint(allocator, "{s}/qemu-linux/install/bin/qemu-system-x86_64", .{home});
	const qemu: []const u8 = if (std.c.getenv("YUDAE_NVIDIA_QEMU")) |value|
		std.mem.span(value)
	else if (proc.exists(io, local))
		local
	else
		installed;
	const backend: []const u8 = if (std.c.getenv("YUDAE_NVIDIA_BACKEND")) |value| std.mem.span(value) else "/opt/conduit/bin/conduit-backend";
	const userspace: []const u8 = if (std.c.getenv("YUDAE_NVIDIA_USERSPACE")) |value| std.mem.span(value) else "/opt/conduit/bin/conduit-userspace";
	const cache = proc.env(io, allocator, "XDG_CACHE_HOME") orelse try std.fmt.allocPrint(allocator, "{s}/.cache", .{home});
	const share = try std.fmt.allocPrint(allocator, "{s}/yudae/nvidia-share", .{cache});
	return .{
		.qemu = qemu,
		.backend = backend,
		.userspace = userspace,
		.share = share,
	};
}

pub const Status = enum { ok, warn, fail };

pub const Check = struct {
	name: []const u8,
	status: Status,
	detail: []const u8,
	fix: []const u8 = "",
};

/// Whether `vm create` picks Conduit: every check the boot depends on passes.
pub fn available(io: Io, allocator: Allocator) bool {
	const list = checks(io, allocator, false) catch return false;
	for (list) |item| if (item.status == .fail) return false;
	return true;
}

/// What the NVIDIA backend needs, for `vm doctor`; `full` adds the slower `nvidia-smi` and firmware probes.
pub fn checks(io: Io, a: Allocator, full: bool) ![]Check {
	var out: std.ArrayList(Check) = .empty;
	const p = try paths(io, a);
	const conduit = "run xmake vm conduit";

	if (full) {
		const gpu = firstLine(smi(io, a, &.{ "nvidia-smi", "--query-gpu=name", "--format=csv,noheader" }));
		try out.append(a, if (gpu.len > 0) .{ .name = "gpu", .status = .ok, .detail = gpu } else .{ .name = "gpu", .status = .fail, .detail = "no NVIDIA GPU", .fix = "use the GL backend" });
	}

	const prefix = std.fs.path.dirname(std.fs.path.dirname(p.backend) orelse "") orelse "";
	const supported = try std.fmt.allocPrint(a, "{s}/share/conduit/supported-drivers.txt", .{prefix});
	const version = std.mem.trim(u8, proc.readFile(io, a, "/sys/module/nvidia/version") catch "", " \t\r\n");
	if (version.len == 0) {
		try out.append(a, .{ .name = "driver", .status = .fail, .detail = "nvidia module not loaded" });
	} else if (proc.readFile(io, a, supported)) |list| {
		try out.append(a, if (listed(list, version)) .{ .name = "driver", .status = .ok, .detail = version } else .{ .name = "driver", .status = .fail, .detail = try std.fmt.allocPrint(a, "{s} has no ABI table", .{version}), .fix = conduit });
	} else |_| {
		try out.append(a, .{ .name = "driver", .status = .fail, .detail = try std.fmt.allocPrint(a, "{s}, Conduit not installed", .{version}), .fix = conduit });
	}

	for ([_][2][]const u8{ .{ "conduit.qemu", p.qemu }, .{ "conduit.backend", p.backend }, .{ "conduit.userspace", p.userspace } }) |pair| {
		try out.append(a, try expect(io, a, pair[0], pair[1], .fail, conduit));
	}
	for ([_][]const u8{ "/dev/nvidia0", "/dev/nvidiactl", "/dev/kvm", "/dev/dri/renderD128", "/usr/lib/virtiofsd", "/usr/bin/passt" }) |path| {
		try out.append(a, try expect(io, a, try std.fmt.allocPrint(a, "host.{s}", .{path}), path, .fail, "load the nvidia and kvm modules or install virtiofsd and passt"));
	}

	const cache = std.fs.path.dirname(std.fs.path.dirname(p.share) orelse "") orelse "";
	const manifest = try std.fmt.allocPrint(a, "{s}/dotfiles/vm/images/current/manifest.json", .{cache});
	if (proc.readFile(io, a, manifest)) |body| {
		try out.append(a, if (std.mem.indexOf(u8, body, "\"conduit-guest\"") != null)
			.{ .name = "golden", .status = .ok, .detail = manifest }
		else
			.{ .name = "golden", .status = .fail, .detail = "golden manifest has no conduit-guest", .fix = "rebuild with xmake vm images on a host with /dev/nvidiactl (vm/mkosi/mkosi.profiles/nvidia.conf)" });
	} else |_| {
		try out.append(a, .{ .name = "golden", .status = .fail, .detail = "no golden image", .fix = "run xmake vm images" });
	}

	if (!full) return out.items;

	const viewer = try std.fmt.allocPrint(a, "{s}/bin/conduit-viewer", .{prefix});
	try out.append(a, try expect(io, a, "conduit.viewer", viewer, .warn, "optional: only the external viewer fallback needs it"));

	const bar1 = barMib(smi(io, a, &.{ "nvidia-smi", "-q" }));
	try out.append(a, if (bar1 == 0)
		.{ .name = "bar1", .status = .warn, .detail = "unknown" }
	else if (bar1 < 1024)
		.{ .name = "bar1", .status = .warn, .detail = try std.fmt.allocPrint(a, "{d}MiB, ReBAR off", .{bar1}), .fix = "enable ReBAR in BIOS for a larger window; 256MiB works but is slower" }
	else
		.{ .name = "bar1", .status = .ok, .detail = try std.fmt.allocPrint(a, "{d}MiB", .{bar1}) });

	const ovmf = firstLine(smi(io, a, &.{ "sh", "-c", "find /usr/share/OVMF /usr/share/edk2 /usr/share/ovmf -name 'OVMF_CODE*.fd' 2>/dev/null | head -1" }));
	try out.append(a, if (ovmf.len > 0) .{ .name = "ovmf", .status = .ok, .detail = ovmf } else .{ .name = "ovmf", .status = .warn, .detail = "no OVMF firmware", .fix = "install ovmf; required for the 64-bit GPU BAR" });
	return out.items;
}

/// `{verdict, gpu, driver, fail, warn, checks}`; the verdict is `nvidia` only when nothing fails.
pub fn report(io: Io, a: Allocator) ![]u8 {
	const list = try checks(io, a, true);
	var fail: usize = 0;
	var warn: usize = 0;
	var gpu: []const u8 = "";
	var driver: []const u8 = "";
	for (list) |item| {
		if (item.status == .fail) fail += 1;
		if (item.status == .warn) warn += 1;
		if (std.mem.eql(u8, item.name, "gpu") and item.status == .ok) gpu = item.detail;
		if (std.mem.eql(u8, item.name, "driver")) driver = item.detail;
	}
	return std.fmt.allocPrint(a, "{f}", .{std.json.fmt(.{ .verdict = if (fail == 0) "nvidia" else "gl", .gpu = gpu, .driver = driver, .fail = fail, .warn = warn, .checks = list }, .{})});
}

fn expect(io: Io, a: Allocator, name: []const u8, path: []const u8, missing: Status, fix: []const u8) !Check {
	if (proc.exists(io, path)) return .{ .name = name, .status = .ok, .detail = path };
	return .{ .name = name, .status = missing, .detail = try std.fmt.allocPrint(a, "missing {s}", .{path}), .fix = fix };
}

/// The command's output, or "" when it fails.
fn smi(io: Io, a: Allocator, argv: []const []const u8) []const u8 {
	const result = exec.run(io, a, argv) catch return "";
	return if (result.code == 0) result.out else "";
}

fn firstLine(text: []const u8) []const u8 {
	var lines = std.mem.tokenizeAny(u8, text, "\r\n");
	return std.mem.trim(u8, lines.next() orelse "", " \t");
}

/// The BAR1 total from `nvidia-smi -q`, in MiB.
fn barMib(text: []const u8) u32 {
	const at = std.mem.indexOf(u8, text, "BAR1 Memory Usage") orelse return 0;
	const total = std.mem.indexOfPos(u8, text, at, "Total") orelse return 0;
	const colon = std.mem.indexOfScalarPos(u8, text, total, ':') orelse return 0;
	var words = std.mem.tokenizeAny(u8, text[colon + 1 ..], " \t");
	return std.fmt.parseInt(u32, words.next() orelse "", 10) catch 0;
}

test "bar1 total is read from the BAR1 block" {
	try std.testing.expectEqual(@as(u32, 256), barMib("FB Memory Usage\n    Total : 8192 MiB\nBAR1 Memory Usage\n    Total : 256 MiB\n"));
	try std.testing.expectEqual(@as(u32, 0), barMib("nothing"));
}

fn listed(list: []const u8, version: []const u8) bool {
	var lines = std.mem.tokenizeAny(u8, list, "\r\n");
	while (lines.next()) |line| {
		if (std.mem.eql(u8, std.mem.trim(u8, line, " \t"), version)) return true;
	}
	return false;
}

test "a driver counts only when its own release is listed" {
	try std.testing.expect(listed("615.71.09\n620.73.04\n", "620.73.04"));
	try std.testing.expect(!listed("620.70.06\n620.73.040\n", "620.73.04"));
	try std.testing.expect(!listed("", "620.73.04"));
}

pub fn ensureShare(io: Io, allocator: Allocator) ![]const u8 {
	const p = try paths(io, allocator);
	const marker = try std.fmt.allocPrint(allocator, "{s}/lib/libEGL_nvidia.so.0", .{p.share});
	if (proc.exists(io, marker)) return p.share;

	try std.Io.Dir.cwd().createDirPath(io, p.share);
	const result = exec.run(io, allocator, &.{ p.userspace, "--stage", p.share, "--caps", "graphics,video,utility,compute" }) catch return error.ShareFailed;
	defer result.deinit(allocator);
	if (result.code != 0) return error.ShareFailed;
	return p.share;
}

pub fn backendArgs(allocator: Allocator, dir: []const u8, backend: []const u8) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;
	try list.append(allocator, backend);
	const socket = try std.fmt.allocPrint(allocator, "{s}/nvgpu.sock", .{dir});
	const display = try std.fmt.allocPrint(allocator, "{s}/display-nvidia.sock", .{dir});
	const console = try std.fmt.allocPrint(allocator, "{s}/console-nvidia.sock", .{dir});
	try addPair(allocator, &list, "--socket", socket);
	try addPair(allocator, &list, "--caps", "graphics,video,utility,compute");
	try addPair(allocator, &list, "--display", "2560x1440@240");
	try addPair(allocator, &list, "--display-socket", display);
	try addPair(allocator, &list, "--console-vnc", console);
	try addPair(allocator, &list, "--window-mib", "auto");
	try addPair(allocator, &list, "--power-socket", try std.fmt.allocPrint(allocator, "{s}/power.sock", .{dir}));
	try list.append(allocator, "--allow-nearest-abi");
	return list.toOwnedSlice(allocator);
}

/// One line to the backend's power socket (keep, hold MS, release), one line back.
pub fn power(dir: []const u8, command: []const u8) bool {
	var path_buffer: [256]u8 = undefined;
	const path = std.fmt.bufPrint(&path_buffer, "{s}/power.sock", .{dir}) catch return false;
	var buffer: [512]u8 = undefined;
	var connection = sock.Connection.connect(path, &buffer) catch return false;
	defer connection.close();
	connection.writeLine(command) catch return false;
	const line = (connection.readLine() catch return false) orelse return false;
	return line.len > 0;
}

pub const Audio = enum { none, pa, alsa };

pub const Config = struct {
	name: []const u8,
	dir: []const u8,
	disk: []const u8,
	dotfiles: []const u8,
	share: []const u8,
	cid: u32,
	cores: u32,
	mem_mb: u32,
	qemu: []const u8,
	wallpaper: bool = false,
	state: bool = false,
	audio: Audio = .none,
	audio_index: u8 = 0,
	pkg: bool = false,
	kernel: []const u8 = "",
	cmdline: []const u8 = "",
};

pub fn args(allocator: Allocator, config: Config) ![]const []const u8 {
	var list: std.ArrayList([]const u8) = .empty;

	const qmp = try std.fmt.allocPrint(allocator, "{s}/qmp.sock", .{config.dir});
	const serial = try std.fmt.allocPrint(allocator, "{s}/serial.log", .{config.dir});
	const vfs = try std.fmt.allocPrint(allocator, "{s}/virtiofsd.sock", .{config.dir});
	const nvfs = try std.fmt.allocPrint(allocator, "{s}/nvidiafsd.sock", .{config.dir});
	const nvgpu = try std.fmt.allocPrint(allocator, "{s}/nvgpu.sock", .{config.dir});
	const mem = try std.fmt.allocPrint(allocator, "memory-backend-memfd,id=mem,size={d}M,share=on", .{config.mem_mb});

	try list.append(allocator, config.qemu);
	try addPair(allocator, &list, "-name", try std.fmt.allocPrint(allocator, "yudae-{s}", .{config.name}));
	try addPair(allocator, &list, "-machine", "q35,accel=kvm,memory-backend=mem");
	try addPair(allocator, &list, "-cpu", "host,host-phys-bits=on");
	try addPair(allocator, &list, "-rtc", "base=utc,clock=host");
	try list.append(allocator, "-nodefaults");
	try addPair(allocator, &list, "-smp", try std.fmt.allocPrint(allocator, "{d}", .{config.cores}));
	try addPair(allocator, &list, "-m", try std.fmt.allocPrint(allocator, "{d}M", .{config.mem_mb}));
	try addPair(allocator, &list, "-object", mem);
	try addPair(allocator, &list, "-drive", try std.fmt.allocPrint(allocator, "file={s},if=virtio,format=qcow2,cache=none,id=disk0", .{config.disk}));
	switch (config.audio) {
		.alsa => try addPair(allocator, &list, "-audiodev", try std.fmt.allocPrint(allocator, "alsa,id=snd0,out.dev=yudae{d},out.frequency=48000,out.channels=2,out.format=s16", .{config.audio_index})),
		.pa => try addPair(allocator, &list, "-audiodev", "pa,id=snd0"),
		.none => try addPair(allocator, &list, "-audiodev", "none,id=snd0"),
	}
	try addPair(allocator, &list, "-device", "ich9-intel-hda");
	try addPair(allocator, &list, "-device", "hda-output,audiodev=snd0");
	try addPair(allocator, &list, "-device", try std.fmt.allocPrint(allocator, "vhost-vsock-pci,guest-cid={d}", .{config.cid}));
	try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=vfs0,path={s}", .{vfs}));
	try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=vfs0,tag=dotfiles");
	try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=nvfs0,path={s}", .{nvfs}));
	try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=nvfs0,tag=nvidia");
	if (config.wallpaper) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=wall0,path={s}/wallpaper.sock", .{config.dir}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=wall0,tag=wallpaper");
	}
	if (config.state) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=state0,path={s}/state.sock", .{config.dir}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=state0,tag=yudae-state");
	}
	if (config.pkg) {
		try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=pkg0,path={s}/hostpkg.sock", .{config.dir}));
		try addPair(allocator, &list, "-device", "vhost-user-fs-pci,chardev=pkg0,tag=hostpkg");
	}
	try addPair(allocator, &list, "-chardev", try std.fmt.allocPrint(allocator, "socket,id=nvgpu,path={s}", .{nvgpu}));
	try addPair(allocator, &list, "-device", "vhost-user-test-device-pci,chardev=nvgpu,virtio-id=45,num_vqs=3,vq_size=256,config_size=4036,class=0x380");
	try addPair(allocator, &list, "-vga", "std");
	try addPair(allocator, &list, "-device", "virtio-rng-pci");
	try addPair(allocator, &list, "-device", "virtio-tablet-pci");
	try addPair(allocator, &list, "-device", "virtio-keyboard-pci");
	try addPair(allocator, &list, "-netdev", try std.fmt.allocPrint(allocator, "stream,id=net0,server=off,addr.type=unix,addr.path={s}/passt.sock", .{config.dir}));
	try addPair(allocator, &list, "-device", "virtio-net-pci,netdev=net0");
	try addPair(allocator, &list, "-qmp", try std.fmt.allocPrint(allocator, "unix:{s},server=on,wait=off", .{qmp}));
	try addPair(allocator, &list, "-serial", try std.fmt.allocPrint(allocator, "file:{s}", .{serial}));
	try addPair(allocator, &list, "-monitor", "none");
	try addPair(allocator, &list, "-display", "none");
	if (config.kernel.len > 0) {
		try addPair(allocator, &list, "-kernel", config.kernel);
		try addPair(allocator, &list, "-append", config.cmdline);
	}
	try list.append(allocator, "-no-reboot");

	return list.toOwnedSlice(allocator);
}

fn addPair(allocator: Allocator, list: *std.ArrayList([]const u8), flag: []const u8, value: []const u8) !void {
	try list.append(allocator, flag);
	try list.append(allocator, value);
}

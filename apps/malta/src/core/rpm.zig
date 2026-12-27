const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const mem = std.mem;
const unpack = @import("unpack.zig");
const pgp = @import("pgp.zig");
const pkg = @import("../translate/pkg.zig");
const needs = @import("../translate/needs.zig");

pub const lead_magic = "\xed\xab\xee\xdb";
const header_magic = "\x8e\xad\xe8\x01";

pub const Tag = struct {
    pub const name = 1000;
    pub const version = 1001;
    pub const release = 1002;
    pub const epoch = 1003;
    pub const summary = 1004;
    pub const size = 1009;
    pub const license = 1014;
    pub const url = 1020;
    pub const arch = 1022;
    pub const prein = 1023;
    pub const postin = 1024;
    pub const preun = 1025;
    pub const postun = 1026;
    pub const provide_name = 1047;
    pub const require_flags = 1048;
    pub const require_name = 1049;
    pub const preinprog = 1085;
    pub const postinprog = 1086;
    pub const preunprog = 1087;
    pub const postunprog = 1088;
    pub const payload_compressor = 1125;
    pub const long_size = 5009;
    pub const payload_digest = 5092;
    pub const payload_digest_algo = 5093;
    pub const sig_rsa = 268;
    pub const sig_sha256 = 273;
    pub const sig_openpgp = 278;
};

const sense_rpmlib = 1 << 24;
const sense_config = 1 << 28;
const sense_missingok = 1 << 19;

pub const Header = struct {
    bytes: []const u8,
    index: []const u8,
    store: []const u8,

    const Item = struct { typ: u32, off: u32, count: u32 };

    pub fn parse(bytes: []const u8) !Header {
        if (bytes.len < 16 or !mem.eql(u8, bytes[0..4], header_magic)) return error.NotAnRpm;
        const n = mem.readInt(u32, bytes[8..12], .big);
        const hsize = mem.readInt(u32, bytes[12..16], .big);
        if (n > 1 << 16 or hsize > 256 << 20 or 16 + @as(u64, n) * 16 + hsize > bytes.len) return error.NotAnRpm;
        const end = 16 + n * 16;
        return .{ .bytes = bytes[0 .. end + hsize], .index = bytes[16..end], .store = bytes[end .. end + hsize] };
    }

    pub fn length(head16: []const u8) !usize {
        if (head16.len < 16 or !mem.eql(u8, head16[0..4], header_magic)) return error.NotAnRpm;
        const n = mem.readInt(u32, head16[8..12], .big);
        const hsize = mem.readInt(u32, head16[12..16], .big);
        if (n > 1 << 16 or hsize > 256 << 20) return error.NotAnRpm;
        return 16 + n * 16 + hsize;
    }

    fn find(h: Header, tag: u32) ?Item {
        var i: usize = 0;
        while (i + 16 <= h.index.len) : (i += 16) {
            const e = h.index[i..][0..16];
            if (mem.readInt(u32, e[0..4], .big) != tag) continue;
            const it: Item = .{ .typ = mem.readInt(u32, e[4..8], .big), .off = mem.readInt(u32, e[8..12], .big), .count = mem.readInt(u32, e[12..16], .big) };
            if (it.off >= h.store.len) return null;
            return it;
        }
        return null;
    }

    pub fn string(h: Header, tag: u32) []const u8 {
        const it = h.find(tag) orelse return "";
        if (it.typ != 6 and it.typ != 8 and it.typ != 9) return "";
        return mem.sliceTo(h.store[it.off..], 0);
    }

    pub fn strings(h: Header, gpa: Allocator, tag: u32) ![]const []const u8 {
        const it = h.find(tag) orelse return &.{};
        if (it.typ != 8 and it.typ != 9 and it.typ != 6) return &.{};
        const out = try gpa.alloc([]const u8, if (it.typ == 6) 1 else it.count);
        var pos: usize = it.off;
        for (out) |*s| {
            if (pos >= h.store.len) return error.NotAnRpm;
            s.* = mem.sliceTo(h.store[pos..], 0);
            pos += s.len + 1;
        }
        return out;
    }

    pub fn ints(h: Header, gpa: Allocator, tag: u32) ![]const u64 {
        const it = h.find(tag) orelse return &.{};
        const w: usize = switch (it.typ) {
            3 => 2,
            4 => 4,
            5 => 8,
            else => return &.{},
        };
        if (it.off + w * @as(u64, it.count) > h.store.len) return error.NotAnRpm;
        const out = try gpa.alloc(u64, it.count);
        for (out, 0..) |*v, i| {
            const b = h.store[it.off + i * w ..];
            v.* = switch (w) {
                2 => mem.readInt(u16, b[0..2], .big),
                4 => mem.readInt(u32, b[0..4], .big),
                else => mem.readInt(u64, b[0..8], .big),
            };
        }
        return out;
    }

    pub fn bin(h: Header, tag: u32) []const u8 {
        const it = h.find(tag) orelse return "";
        if (it.typ != 7 or it.off + @as(u64, it.count) > h.store.len) return "";
        return h.store[it.off..][0..it.count];
    }

    pub fn int(h: Header, gpa: Allocator, tag: u32) ?u64 {
        const v = h.ints(gpa, tag) catch return null;
        return if (v.len > 0) v[0] else null;
    }
};

pub const Opened = struct {
    sig: Header,
    main: Header,
    payload_off: u64,
};

pub fn open(io: Io, gpa: Allocator, path: []const u8) !Opened {
    const f = try Io.Dir.cwd().openFile(io, path, .{});
    defer f.close(io);
    var lead: [96 + 16]u8 = undefined;
    if (try f.readPositionalAll(io, &lead, 0) != lead.len or !mem.eql(u8, lead[0..4], lead_magic)) return error.NotAnRpm;
    const slen = try Header.length(lead[96..]);
    const sig_bytes = try gpa.alloc(u8, slen);
    if (try f.readPositionalAll(io, sig_bytes, 96) != slen) return error.NotAnRpm;
    const main_off = 96 + std.mem.alignForward(u64, slen, 8);
    var mh: [16]u8 = undefined;
    if (try f.readPositionalAll(io, &mh, main_off) != 16) return error.NotAnRpm;
    const mlen = try Header.length(&mh);
    const main_bytes = try gpa.alloc(u8, mlen);
    if (try f.readPositionalAll(io, main_bytes, main_off) != mlen) return error.NotAnRpm;
    return .{ .sig = try Header.parse(sig_bytes), .main = try Header.parse(main_bytes), .payload_off = main_off + mlen };
}

pub fn verifySignature(o: Opened, keyring: []const u8, now: i64) !void {
    const sig = if (o.sig.bin(Tag.sig_rsa).len > 0) o.sig.bin(Tag.sig_rsa) else o.sig.bin(Tag.sig_openpgp);
    if (sig.len == 0) return error.Unsigned;
    try pgp.verify(keyring, sig, o.main.bytes, now);
}

pub fn archVersion(gpa: Allocator, h: Header) ![]const u8 {
    const up = try pkg.verPart(gpa, h.string(Tag.version));
    const rel_raw = h.string(Tag.release);
    var n: usize = 0;
    while (n < rel_raw.len and (std.ascii.isDigit(rel_raw[n]) or rel_raw[n] == '.')) n += 1;
    const rel = mem.trim(u8, rel_raw[0..n], ".");
    const r = if (rel.len == 0) "1" else rel;
    if (h.int(gpa, Tag.epoch)) |e| if (e > 0) return std.fmt.allocPrint(gpa, "{d}:{s}-{s}", .{ e, if (up.len == 0) "0" else up, r });
    return std.fmt.allocPrint(gpa, "{s}-{s}", .{ if (up.len == 0) "0" else up, r });
}

pub fn archArch(a: []const u8) []const u8 {
    if (mem.eql(u8, a, "noarch")) return "any";
    if (mem.eql(u8, a, "i386") or mem.eql(u8, a, "i586")) return "i686";
    return a;
}

pub fn clauses(gpa: Allocator, h: Header) ![]const pkg.Clause {
    return clausesOf(gpa, try h.strings(gpa, Tag.require_name), try h.ints(gpa, Tag.require_flags));
}

pub fn clausesOf(gpa: Allocator, names: []const []const u8, flags: []const u64) ![]const pkg.Clause {
    var out: std.ArrayList(pkg.Clause) = .empty;
    for (names, 0..) |n, i| {
        const fl = if (i < flags.len) flags[i] else 0;
        if (fl & (sense_rpmlib | sense_config | sense_missingok) != 0) continue;
        const parts: []const []const u8 = if (n.len > 0 and n[0] == '(') try needs.parseRich(gpa, n) else &.{n};
        var alts: std.ArrayList(pkg.Want) = .empty;
        for (parts) |p| if (try needs.rpmKeys(gpa, p)) |k| try alts.append(gpa, .{ .raw = p, .keys = k });
        if (alts.items.len == 0) continue;
        var dup = false;
        for (out.items) |c| dup = dup or mem.eql(u8, c.text, n);
        if (!dup) try out.append(gpa, .{ .text = n, .alts = alts.items });
    }
    return out.items;
}

const hooks = [_]pkg.Hook{
    .{ .hook = "pre_install", .script = "prein", .args = "1" },
    .{ .hook = "post_install", .script = "postin", .args = "1" },
    .{ .hook = "pre_upgrade", .script = "prein", .args = "2" },
    .{ .hook = "post_upgrade", .script = "postin", .args = "2" },
    .{ .hook = "pre_remove", .script = "preun", .args = "0" },
    .{ .hook = "post_remove", .script = "postun", .args = "0" },
};

pub fn meta(gpa: Allocator, h: Header) !pkg.Meta {
    var scripts: std.ArrayList(pkg.Script) = .empty;
    const sc = [_][3]u32{ .{ Tag.prein, Tag.preinprog, 0 }, .{ Tag.postin, Tag.postinprog, 1 }, .{ Tag.preun, Tag.preunprog, 2 }, .{ Tag.postun, Tag.postunprog, 3 } };
    const sn = [_][]const u8{ "prein", "postin", "preun", "postun" };
    for (sc) |s| {
        const body = h.string(s[0]);
        const prog = try h.strings(gpa, s[1]);
        if (body.len == 0 and prog.len == 0) continue;
        const interp = if (prog.len > 0) prog[0] else "/bin/sh";
        try scripts.append(gpa, .{ .name = sn[s[2]], .interp = interp, .body = if (body.len == 0) "true\n" else body });
    }
    return .{
        .name = try pkg.archName(gpa, h.string(Tag.name)),
        .version = try archVersion(gpa, h),
        .arch = archArch(h.string(Tag.arch)),
        .desc = h.string(Tag.summary),
        .url = h.string(Tag.url),
        .license = if (h.string(Tag.license).len > 0) h.string(Tag.license) else "custom",
        .size = h.int(gpa, Tag.long_size) orelse h.int(gpa, Tag.size) orelse 0,
        .from = "rpm",
        .clauses = try clauses(gpa, h),
        .scripts = scripts.items,
        .hooks = &hooks,
    };
}

const Hashing = struct {
    in: *Io.Reader,
    hasher: std.crypto.hash.sha2.Sha256 = .init(.{}),
    interface: Io.Reader,

    fn stream(r: *Io.Reader, w: *Io.Writer, limit: Io.Limit) Io.Reader.StreamError!usize {
        const self: *Hashing = @alignCast(@fieldParentPtr("interface", r));
        const dest = limit.slice(try w.writableSliceGreedy(1));
        const n = try self.in.readSliceShort(dest);
        if (n == 0) return error.EndOfStream;
        self.hasher.update(dest[0..n]);
        w.advance(n);
        return n;
    }
};

const Cpio = struct {
    rd: *Io.Reader,
    name: std.ArrayList(u8) = .empty,
    link: std.ArrayList(u8) = .empty,
    gpa: Allocator,
    left: u64 = 0,
    pad: u64 = 0,
    seen: std.AutoHashMapUnmanaged(u64, []const u8) = .empty,
    pending: std.AutoHashMapUnmanaged(u64, std.ArrayList([]const u8)) = .empty,
    queued: std.ArrayList(pkg.Entry) = .empty,
    layout: pkg.Layout = .{},

    fn hex(b: []const u8) !u64 {
        return std.fmt.parseInt(u64, b, 16) catch error.BadPayload;
    }

    pub fn next(self: *Cpio) !?pkg.Entry {
        if (self.queued.pop()) |q| return q;
        while (true) {
            try self.rd.discardAll64(self.left + self.pad);
            self.left = 0;
            self.pad = 0;
            const h = self.rd.takeArray(110) catch return error.BadPayload;
            if (!mem.eql(u8, h[0..6], "070701") and !mem.eql(u8, h[0..6], "070702")) return error.BadPayload;
            const ino = try hex(h[6..14]);
            const mode = try hex(h[14..22]);
            const nlink = try hex(h[38..46]);
            const size = try hex(h[54..62]);
            const namesize = try hex(h[94..102]);
            if (namesize == 0 or namesize > 1 << 16) return error.BadPayload;
            self.name.clearRetainingCapacity();
            try self.name.appendSlice(self.gpa, mem.sliceTo(try self.rd.take(namesize), 0));
            try self.rd.discardAll64((4 - (110 + namesize) % 4) % 4);
            self.left = size;
            self.pad = (4 - size % 4) % 4;
            const name = self.name.items;
            if (mem.eql(u8, name, "TRAILER!!!")) return null;
            const fmt = mode & 0o170000;
            switch (fmt) {
                0o040000 => return .{ .path = name, .kind = .dir, .mode = @intCast(mode & 0o7777) },
                0o120000 => {
                    self.link.clearRetainingCapacity();
                    try self.link.appendSlice(self.gpa, try self.rd.take(size));
                    self.left = 0;
                    return .{ .path = name, .kind = .link, .mode = @intCast(mode & 0o7777), .link = self.link.items };
                },
                0o100000 => {
                    if (nlink > 1 and size == 0) {
                        const gop = try self.pending.getOrPut(self.gpa, ino);
                        if (!gop.found_existing) gop.value_ptr.* = .empty;
                        try gop.value_ptr.append(self.gpa, try self.gpa.dupe(u8, name));
                        continue;
                    }
                    if (self.pending.fetchRemove(ino)) |kv| {
                        const mapped = try pkg.archPath(self.gpa, name, self.layout) orelse continue;
                        const target = try std.fmt.allocPrint(self.gpa, "/{s}", .{mapped});
                        for (kv.value.items) |p| try self.queued.append(self.gpa, .{ .path = p, .kind = .link, .mode = 0o777, .link = target });
                    }
                    return .{ .path = name, .kind = .file, .mode = @intCast(mode & 0o7777), .size = size };
                },
                else => continue,
            }
        }
    }

    pub fn reader(self: *Cpio) *Io.Reader {
        return self.rd;
    }

    pub fn done(self: *Cpio) void {
        self.left = 0;
    }
};

pub fn convert(io: Io, gpa: Allocator, path: []const u8, out_dir: []const u8, layout: pkg.Layout, resolver: anytype) !pkg.Result {
    const o = try open(io, gpa, path);
    const comp = o.main.string(Tag.payload_compressor);
    if (comp.len > 0 and !mem.eql(u8, comp, "zstd") and !mem.eql(u8, comp, "xz") and !mem.eql(u8, comp, "gzip")) return error.UnsupportedCompression;
    const f = try Io.Dir.cwd().openFile(io, path, .{});
    defer f.close(io);
    var rbuf: [64 * 1024]u8 = undefined;
    var fr = f.reader(io, &rbuf);
    try fr.seekTo(o.payload_off);
    var hbuf: [64 * 1024]u8 = undefined;
    var hashing: Hashing = .{ .in = &fr.interface, .interface = .{ .vtable = &.{ .stream = Hashing.stream }, .buffer = &hbuf, .seek = 0, .end = 0 } };
    var st: unpack.Stream = undefined;
    try st.init(gpa, &hashing.interface);
    defer st.deinit();
    var src: Cpio = .{ .rd = st.reader, .gpa = gpa, .layout = layout };
    const result = try pkg.write(io, gpa, out_dir, &src, try meta(gpa, o.main), layout, resolver);
    _ = hashing.interface.discardRemaining() catch {};
    const want = o.main.strings(gpa, Tag.payload_digest) catch &.{};
    const algo = o.main.int(gpa, Tag.payload_digest_algo) orelse 8;
    if (want.len > 0 and algo == 8) {
        var d: [32]u8 = undefined;
        hashing.hasher.final(&d);
        const got = std.fmt.bytesToHex(d, .lower);
        if (!std.ascii.eqlIgnoreCase(&got, want[0])) {
            Io.Dir.cwd().deleteFile(io, result.path) catch {};
            return error.BadChecksum;
        }
    }
    return result;
}

const TestHeader = struct {
    gpa: Allocator,
    index: std.ArrayList(u8) = .empty,
    store: std.ArrayList(u8) = .empty,

    fn entry(self: *TestHeader, tag: u32, typ: u32, count: u32) !void {
        var e: [16]u8 = undefined;
        mem.writeInt(u32, e[0..4], tag, .big);
        mem.writeInt(u32, e[4..8], typ, .big);
        mem.writeInt(u32, e[8..12], @intCast(self.store.items.len), .big);
        mem.writeInt(u32, e[12..16], count, .big);
        try self.index.appendSlice(self.gpa, &e);
    }

    fn str(self: *TestHeader, tag: u32, s: []const u8) !void {
        try self.entry(tag, 6, 1);
        try self.store.appendSlice(self.gpa, s);
        try self.store.append(self.gpa, 0);
    }

    fn strs(self: *TestHeader, tag: u32, list: []const []const u8) !void {
        try self.entry(tag, 8, @intCast(list.len));
        for (list) |s| {
            try self.store.appendSlice(self.gpa, s);
            try self.store.append(self.gpa, 0);
        }
    }

    fn int32s(self: *TestHeader, tag: u32, list: []const u32) !void {
        while (self.store.items.len % 4 != 0) try self.store.append(self.gpa, 0);
        try self.entry(tag, 4, @intCast(list.len));
        for (list) |v| {
            var b: [4]u8 = undefined;
            mem.writeInt(u32, &b, v, .big);
            try self.store.appendSlice(self.gpa, &b);
        }
    }

    fn bytes(self: *TestHeader) ![]u8 {
        var out: std.ArrayList(u8) = .empty;
        try out.appendSlice(self.gpa, header_magic ++ "\x00\x00\x00\x00");
        var nb: [8]u8 = undefined;
        mem.writeInt(u32, nb[0..4], @intCast(self.index.items.len / 16), .big);
        mem.writeInt(u32, nb[4..8], @intCast(self.store.items.len), .big);
        try out.appendSlice(self.gpa, &nb);
        try out.appendSlice(self.gpa, self.index.items);
        try out.appendSlice(self.gpa, self.store.items);
        return out.items;
    }
};

fn testCpio(gpa: Allocator, out: *std.ArrayList(u8), ino: u32, mode: u32, nlink: u32, name: []const u8, data: []const u8) !void {
    try out.print(gpa, "070701{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}{x:0>8}", .{ ino, mode, 0, 0, nlink, 0, data.len, 0, 0, 0, 0, name.len + 1, 0 });
    try out.appendSlice(gpa, name);
    try out.append(gpa, 0);
    while (out.items.len % 4 != 0) try out.append(gpa, 0);
    try out.appendSlice(gpa, data);
    while (out.items.len % 4 != 0) try out.append(gpa, 0);
}

const TestResolver = struct {
    pub fn resolve(_: TestResolver, w: pkg.Want) !?[]const u8 {
        for (w.keys) |k| if (mem.eql(u8, k, "bin:python3")) return "python";
        return null;
    }
    pub fn versionMismatch(_: TestResolver, _: []const u8, _: []const []const u8) !?pkg.VersionMismatch {
        return null;
    }
};

test "a whole rpm converts, keeps links and scripts, and rejects a tampered payload" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(a, ".zig-cache/tmp/{s}", .{tmp.sub_path});

    var cpio: std.ArrayList(u8) = .empty;
    try testCpio(a, &cpio, 1, 0o040755, 2, "./usr/share/demo", "");
    try testCpio(a, &cpio, 2, 0o100755, 1, "./usr/bin/demo", "#!/usr/bin/python3\nprint(1)\n");
    try testCpio(a, &cpio, 3, 0o120777, 1, "./usr/bin/demo-link", "demo");
    try testCpio(a, &cpio, 9, 0o100644, 2, "./usr/sbin/first", "");
    try testCpio(a, &cpio, 9, 0o100644, 2, "./usr/sbin/second", "abc");
    try testCpio(a, &cpio, 0, 0, 1, "TRAILER!!!", "");
    var digest: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(cpio.items, &digest, .{});

    var h: TestHeader = .{ .gpa = a };
    try h.str(Tag.name, "demo");
    try h.str(Tag.version, "1.0");
    try h.str(Tag.release, "2.fc43");
    try h.str(Tag.arch, "x86_64");
    try h.str(Tag.summary, "demo package");
    try h.str(Tag.postin, "echo hi\n");
    try h.strs(Tag.require_name, &.{ "/usr/bin/python3", "libfoo.so.1()(64bit)", "rpmlib(CompressedFileNames)" });
    try h.int32s(Tag.require_flags, &.{ 0, 0, sense_rpmlib });
    try h.strs(Tag.payload_digest, &.{&std.fmt.bytesToHex(digest, .lower)});
    try h.int32s(Tag.payload_digest_algo, &.{8});
    const main = try h.bytes();
    var sig: TestHeader = .{ .gpa = a };
    const sig_bytes = try sig.bytes();

    var file: std.ArrayList(u8) = .empty;
    try file.appendSlice(a, lead_magic);
    try file.appendNTimes(a, 0, 92);
    try file.appendSlice(a, sig_bytes);
    while (file.items.len % 8 != 0) try file.append(a, 0);
    try file.appendSlice(a, main);
    const payload_at = file.items.len;
    try file.appendSlice(a, cpio.items);

    const rpm_path = try std.fmt.allocPrint(a, "{s}/demo.rpm", .{dir});
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = rpm_path, .data = file.items });
    const r = try convert(io, a, rpm_path, dir, .{}, TestResolver{});
    try std.testing.expectEqualStrings("1.0-2", r.version);
    try std.testing.expectEqual(@as(usize, 1), r.depends.len);
    try std.testing.expectEqualStrings("python", r.depends[0]);
    try std.testing.expectEqual(@as(usize, 1), r.unmatched.len);
    try std.testing.expectEqualStrings("libfoo.so.1()(64bit)", r.unmatched[0]);
    try std.testing.expect(r.had_scripts);

    const pf = try Io.Dir.cwd().openFile(io, r.path, .{});
    defer pf.close(io);
    var buf: [4096]u8 = undefined;
    var pr = pf.reader(io, &buf);
    var name_buf: [std.fs.max_path_bytes]u8 = undefined;
    var link_buf: [std.fs.max_path_bytes]u8 = undefined;
    var it: std.tar.Iterator = .init(&pr.interface, .{ .file_name_buffer = &name_buf, .link_name_buffer = &link_buf });
    var seen: usize = 0;
    while (try it.next()) |e| {
        if (mem.eql(u8, e.name, "usr/bin/demo-link")) {
            try std.testing.expectEqualStrings("demo", e.link_name);
            seen += 1;
        }
        if (mem.eql(u8, e.name, "usr/bin/first")) {
            try std.testing.expectEqualStrings("/usr/bin/second", e.link_name);
            seen += 1;
        }
        if (mem.eql(u8, e.name, "usr/bin/second") and e.size == 3) seen += 1;
        if (mem.eql(u8, e.name, "usr/bin/demo") and e.mode & 0o111 != 0) seen += 1;
        if (mem.eql(u8, e.name, ".INSTALL")) seen += 1;
    }
    try std.testing.expectEqual(@as(usize, 5), seen);

    file.items[payload_at + 120] ^= 1;
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = rpm_path, .data = file.items });
    try std.testing.expectError(error.BadChecksum, convert(io, a, rpm_path, dir, .{}, TestResolver{}));
    try std.testing.expectError(error.FileNotFound, Io.Dir.cwd().access(io, r.path, .{}));
}

test "rpm requires become clauses, skipping rpm internals" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var store: std.ArrayList(u8) = .empty;
    var index: std.ArrayList(u8) = .empty;
    const names = "libc.so.6()(64bit)\x00rpmlib(PayloadIsZstd)\x00/bin/sh\x00(gtk3 or gtk4)\x00libc.so.6()(64bit)\x00foo-config\x00";
    const add = struct {
        fn f(idx: *std.ArrayList(u8), gpa: Allocator, tag: u32, typ: u32, off: usize, count: u32) !void {
            var e: [16]u8 = undefined;
            mem.writeInt(u32, e[0..4], tag, .big);
            mem.writeInt(u32, e[4..8], typ, .big);
            mem.writeInt(u32, e[8..12], @intCast(off), .big);
            mem.writeInt(u32, e[12..16], count, .big);
            try idx.appendSlice(gpa, &e);
        }
    }.f;
    try add(&index, a, Tag.require_name, 8, store.items.len, 6);
    try store.appendSlice(a, names);
    try add(&index, a, Tag.require_flags, 4, store.items.len, 6);
    for ([_]u32{ 0, sense_rpmlib, 0, 0, 0, sense_config }) |fl| {
        var b: [4]u8 = undefined;
        mem.writeInt(u32, &b, fl, .big);
        try store.appendSlice(a, &b);
    }
    try add(&index, a, Tag.name, 6, store.items.len, 1);
    try store.appendSlice(a, "Hello-World\x00");
    try add(&index, a, Tag.version, 6, store.items.len, 1);
    try store.appendSlice(a, "1.2~beta\x00");
    try add(&index, a, Tag.release, 6, store.items.len, 1);
    try store.appendSlice(a, "3.fc43\x00");
    var bytes: std.ArrayList(u8) = .empty;
    try bytes.appendSlice(a, header_magic ++ "\x00\x00\x00\x00");
    var nb: [8]u8 = undefined;
    mem.writeInt(u32, nb[0..4], @intCast(index.items.len / 16), .big);
    mem.writeInt(u32, nb[4..8], @intCast(store.items.len), .big);
    try bytes.appendSlice(a, &nb);
    try bytes.appendSlice(a, index.items);
    try bytes.appendSlice(a, store.items);
    const h = try Header.parse(bytes.items);
    try std.testing.expectEqualStrings("Hello-World", h.string(Tag.name));
    const c = try clauses(a, h);
    try std.testing.expectEqual(@as(usize, 3), c.len);
    try std.testing.expectEqualStrings("so:libc.so.6", c[0].alts[0].keys[0]);
    try std.testing.expectEqualStrings("bin:sh", c[1].alts[0].keys[0]);
    try std.testing.expectEqual(@as(usize, 2), c[2].alts.len);
    const m = try meta(a, h);
    try std.testing.expectEqualStrings("hello-world", m.name);
    try std.testing.expectEqualStrings("1.2_beta-3", m.version);
    try std.testing.expectError(error.NotAnRpm, Header.parse("nope"));
}

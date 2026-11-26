const std = @import("std");
const mem = std.mem;
const sha2 = std.crypto.hash.sha2;
const Ed25519 = std.crypto.sign.Ed25519;
const rsa = std.crypto.Certificate.rsa;

pub const Error = error{ Malformed, Unsupported, NoKey, BadSignature, KeyExpired, SignatureExpired, Revoked };

const slack = 60;
const sha1_cutoff = 1547856000;
const ed25519_oid = "\x2b\x06\x01\x04\x01\xda\x47\x0f\x01";

const Cur = struct {
    b: []const u8,
    i: usize = 0,

    fn bytes(c: *Cur, n: usize) Error![]const u8 {
        if (n > c.b.len - c.i) return error.Malformed;
        defer c.i += n;
        return c.b[c.i..][0..n];
    }

    fn int(c: *Cur, comptime T: type) Error!T {
        return mem.readInt(T, (try c.bytes(@sizeOf(T)))[0..@sizeOf(T)], .big);
    }

    fn mpi(c: *Cur) Error![]const u8 {
        return c.bytes((@as(usize, try c.int(u16)) + 7) / 8);
    }
};

const Packet = struct { tag: u8, body: []const u8 };

const Reader = struct {
    buf: []const u8,
    pos: usize = 0,

    fn next(r: *Reader) Error!?Packet {
        if (r.pos >= r.buf.len) return null;
        var c: Cur = .{ .b = r.buf, .i = r.pos };
        const h = try c.int(u8);
        if (h & 0x80 == 0) return error.Malformed;
        var tag: u8 = undefined;
        var len: usize = undefined;
        if (h & 0x40 == 0) {
            tag = (h >> 2) & 0xf;
            len = switch (h & 3) {
                0 => try c.int(u8),
                1 => try c.int(u16),
                2 => try c.int(u32),
                else => c.b.len - c.i,
            };
        } else {
            tag = h & 0x3f;
            while (true) {
                const f = try c.int(u8);
                if (f < 224 or f == 255) {
                    len = try subLen(&c, f);
                    break;
                }
                switch (tag) {
                    8, 9, 11, 18, 20 => _ = try c.bytes(@as(usize, 1) << @intCast(f & 0x1f)),
                    else => return error.Malformed,
                }
            }
        }
        const body = try c.bytes(len);
        r.pos = c.i;
        return .{ .tag = tag, .body = body };
    }
};

fn subLen(c: *Cur, f: u8) Error!usize {
    if (f < 192) return f;
    if (f < 255) return (@as(usize, f - 192) << 8) + try c.int(u8) + 192;
    return try c.int(u32);
}

const Seg = struct { lead: Packet, sigs: []const u8 };

const Segs = struct {
    r: Reader,
    lead: ?Packet = null,

    fn next(s: *Segs) Error!?Seg {
        const lead = s.lead orelse (try s.r.next()) orelse return null;
        const start = s.r.pos;
        while (true) {
            const at = s.r.pos;
            const p = try s.r.next() orelse {
                s.lead = null;
                return .{ .lead = lead, .sigs = s.r.buf[start..at] };
            };
            if (p.tag != 2 and p.tag != 12) {
                s.lead = p;
                return .{ .lead = lead, .sigs = s.r.buf[start..at] };
            }
        }
    }
};

const Key = struct {
    body: []const u8,
    created: u32,
    algo: u8,
    material: []const u8,
    fpr: [20]u8,
    id: u64,

    fn head(k: Key) [3]u8 {
        return .{ 0x99, @intCast(k.body.len >> 8), @truncate(k.body.len) };
    }
};

fn parseKey(body: []const u8) Error!Key {
    var c: Cur = .{ .b = body };
    if (try c.int(u8) != 4) return error.Unsupported;
    if (body.len > 0xffff) return error.Malformed;
    var k: Key = .{ .body = body, .created = try c.int(u32), .algo = try c.int(u8), .material = body[6..], .fpr = undefined, .id = undefined };
    var h = std.crypto.hash.Sha1.init(.{});
    h.update(&k.head());
    h.update(body);
    h.final(&k.fpr);
    k.id = mem.readInt(u64, k.fpr[12..20], .big);
    return k;
}

const Sig = struct {
    typ: u8,
    algo: u8,
    hash: u8,
    hashed: []const u8,
    left: []const u8,
    material: []const u8,
    created: ?u32 = null,
    expires: u32 = 0,
    key_expires: u32 = 0,
    flags: ?u8 = null,
    issuer: ?u64 = null,
    fpr: ?[]const u8 = null,
    embedded: ?[]const u8 = null,
};

fn parseSig(body: []const u8) Error!Sig {
    var c: Cur = .{ .b = body };
    if (try c.int(u8) != 4) return error.Unsupported;
    const typ = try c.int(u8);
    const algo = try c.int(u8);
    const hash = try c.int(u8);
    const sub = try c.bytes(try c.int(u16));
    const hashed = body[0..c.i];
    const unhashed = try c.bytes(try c.int(u16));
    var s: Sig = .{ .typ = typ, .algo = algo, .hash = hash, .hashed = hashed, .left = try c.bytes(2), .material = body[c.i..] };
    try subpackets(&s, sub, true);
    try subpackets(&s, unhashed, false);
    if (s.created == null) return error.Malformed;
    return s;
}

fn subpackets(s: *Sig, area: []const u8, hashed: bool) Error!void {
    var c: Cur = .{ .b = area };
    while (c.i < area.len) {
        const d = try c.bytes(try subLen(&c, try c.int(u8)));
        if (d.len == 0) return error.Malformed;
        const t = d[0] & 0x7f;
        const v = d[1..];
        if (!hashed) {
            if (t == 16 and v.len == 8) s.issuer = mem.readInt(u64, v[0..8], .big);
            if (t == 32) s.embedded = v;
            continue;
        }
        switch (t) {
            2, 3, 9 => {
                if (v.len != 4) return error.Malformed;
                const x = mem.readInt(u32, v[0..4], .big);
                switch (t) {
                    2 => s.created = x,
                    3 => s.expires = x,
                    else => s.key_expires = x,
                }
            },
            16 => s.issuer = if (v.len == 8) mem.readInt(u64, v[0..8], .big) else return error.Malformed,
            27 => s.flags = if (v.len > 0) v[0] else 0,
            32 => s.embedded = v,
            33 => if (v.len == 21 and v[0] == 4) {
                s.fpr = v[1..];
            },
            4, 5, 7, 11, 12, 21, 22, 23, 24, 25, 26, 28, 29, 30, 31, 34, 35, 39 => {},
            else => if (d[0] & 0x80 != 0) return error.Unsupported,
        }
    }
}

fn matches(s: Sig, k: Key) bool {
    if (s.fpr) |f| return mem.eql(u8, f, &k.fpr);
    if (s.issuer) |id| return id == k.id;
    return true;
}

fn digest(s: Sig, parts: []const []const u8, out: *[64]u8) Error![]const u8 {
    var t: [6]u8 = .{ 4, 0xff, 0, 0, 0, 0 };
    mem.writeInt(u32, t[2..6], @intCast(s.hashed.len), .big);
    switch (s.hash) {
        inline 2, 8, 9, 10 => |a| {
            const H = switch (a) {
                2 => std.crypto.hash.Sha1,
                8 => sha2.Sha256,
                9 => sha2.Sha384,
                else => sha2.Sha512,
            };
            var h = H.init(.{});
            if (s.typ == 1) {
                var prev: u8 = 0;
                for (parts) |p| {
                    var i: usize = 0;
                    for (p, 0..) |ch, j| {
                        if (ch == '\n' and (if (j > 0) p[j - 1] else prev) != '\r') {
                            h.update(p[i..j]);
                            h.update("\r\n");
                            i = j + 1;
                        }
                    }
                    h.update(p[i..]);
                    if (p.len > 0) prev = p[p.len - 1];
                }
            } else for (parts) |p| h.update(p);
            h.update(s.hashed);
            h.update(&t);
            h.final(out[0..H.digest_length]);
            return out[0..H.digest_length];
        },
        else => return error.Unsupported,
    }
}

fn derPrefix(hash: u8) []const u8 {
    return switch (hash) {
        2 => "\x30\x21\x30\x09\x06\x05\x2b\x0e\x03\x02\x1a\x05\x00\x04\x14",
        8 => "\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20",
        9 => "\x30\x41\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x02\x05\x00\x04\x30",
        else => "\x30\x51\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x03\x05\x00\x04\x40",
    };
}

fn crypto(k: Key, s: Sig, d: []const u8) Error!void {
    if (s.algo != k.algo) return error.BadSignature;
    var kc: Cur = .{ .b = k.material };
    var sc: Cur = .{ .b = s.material };
    var pk: [32]u8 = undefined;
    var sig: [64]u8 = @splat(0);
    switch (k.algo) {
        1, 3 => {
            const n = try kc.mpi();
            const e = try kc.mpi();
            const m = try sc.mpi();
            if (n.len > 512) return error.Unsupported;
            const key = rsa.PublicKey.fromBytes(e, n) catch return error.Unsupported;
            if (m.len > n.len) return error.BadSignature;
            var buf: [512]u8 = @splat(0);
            @memcpy(buf[n.len - m.len .. n.len], m);
            const x = @TypeOf(key.n).Fe.fromBytes(key.n, buf[0..n.len], .big) catch return error.BadSignature;
            const y = key.n.powPublic(x, key.e) catch return error.BadSignature;
            var got: [512]u8 = undefined;
            y.toBytes(got[0..n.len], .big) catch return error.BadSignature;
            const pre = derPrefix(s.hash);
            const t = pre.len + d.len;
            if (n.len < t + 11) return error.Unsupported;
            buf[0] = 0;
            buf[1] = 1;
            @memset(buf[2 .. n.len - t - 1], 0xff);
            buf[n.len - t - 1] = 0;
            @memcpy(buf[n.len - t ..][0..pre.len], pre);
            @memcpy(buf[n.len - d.len .. n.len], d);
            if (!mem.eql(u8, got[0..n.len], buf[0..n.len])) return error.BadSignature;
            return;
        },
        22 => {
            if (!mem.eql(u8, try kc.bytes(try kc.int(u8)), ed25519_oid)) return error.Unsupported;
            const p = try kc.mpi();
            if (p.len != 33 or p[0] != 0x40) return error.Malformed;
            pk = p[1..33].*;
            const r = try sc.mpi();
            const v = try sc.mpi();
            if (r.len > 32 or v.len > 32) return error.BadSignature;
            @memcpy(sig[32 - r.len .. 32], r);
            @memcpy(sig[64 - v.len ..], v);
        },
        27 => {
            pk = (try kc.bytes(32))[0..32].*;
            sig = (try sc.bytes(64))[0..64].*;
        },
        else => return error.Unsupported,
    }
    const key = Ed25519.PublicKey.fromBytes(pk) catch return error.BadSignature;
    Ed25519.Signature.fromBytes(sig).verify(d, key) catch return error.BadSignature;
}

fn check(s: Sig, k: Key, d: []const u8, now: i64) Error!void {
    if (!mem.eql(u8, d[0..2], s.left)) return error.BadSignature;
    try crypto(k, s, d);
    const t = s.created.?;
    if (t < k.created or t > now + slack) return error.BadSignature;
    if (s.expires != 0 and now >= @as(i64, t) + s.expires) return error.SignatureExpired;
}

fn selfCheck(s: Sig, k: Key, parts: []const []const u8, now: i64) Error!void {
    if (s.hash == 2 and s.created.? >= sha1_cutoff) return error.Unsupported;
    var out: [64]u8 = undefined;
    try check(s, k, try digest(s, parts, &out), now);
}

const Cert = struct { valid: bool = false, created: u32 = 0, expires: u32 = 0, flags: ?u8 = null, cross: bool = false };

fn better(c: *Cert, n: Cert) void {
    if (!c.valid or n.created >= c.created) c.* = n;
}

fn info(s: Sig) Cert {
    return .{ .valid = true, .created = s.created.?, .expires = s.key_expires, .flags = s.flags };
}

fn alive(k: Key, c: Cert, revoked: bool, now: i64) Error!Cert {
    if (revoked) return error.Revoked;
    if (!c.valid) return error.NoKey;
    if (c.expires != 0 and now >= @as(i64, k.created) + c.expires) return error.KeyExpired;
    return c;
}

fn primary(pk: Key, block: []const u8, now: i64) Error!Cert {
    const kh = pk.head();
    var best: Cert = .{};
    var revoked = false;
    var it: Segs = .{ .r = .{ .buf = block } };
    while (try it.next()) |seg| {
        if (seg.lead.tag == 14) break;
        var uh: [5]u8 = .{ if (seg.lead.tag == 17) 0xd1 else 0xb4, 0, 0, 0, 0 };
        mem.writeInt(u32, uh[1..5], @intCast(seg.lead.body.len), .big);
        const parts: []const []const u8 = if (seg.lead.tag == 6) &.{ &kh, pk.body } else &.{ &kh, pk.body, &uh, seg.lead.body };
        var uid: Cert = .{};
        var uid_rev: ?u32 = null;
        var r: Reader = .{ .buf = seg.sigs };
        while (try r.next()) |p| {
            if (p.tag != 2) continue;
            const s = parseSig(p.body) catch continue;
            if (!matches(s, pk)) continue;
            const ok = switch (seg.lead.tag) {
                6 => s.typ == 0x20 or s.typ == 0x1f,
                13, 17 => (s.typ >= 0x10 and s.typ <= 0x13) or s.typ == 0x30,
                else => false,
            };
            if (!ok) continue;
            selfCheck(s, pk, parts, now) catch continue;
            switch (s.typ) {
                0x20 => revoked = true,
                0x30 => uid_rev = @max(uid_rev orelse 0, s.created.?),
                0x1f => better(&best, info(s)),
                else => better(&uid, info(s)),
            }
        }
        if (uid.valid and (uid_rev == null or uid.created > uid_rev.?)) better(&best, uid);
    }
    return alive(pk, best, revoked, now);
}

fn subkey(pk: Key, sk: Key, sigs: []const u8, now: i64) Error!Cert {
    const ph = pk.head();
    const sh = sk.head();
    const parts: []const []const u8 = &.{ &ph, pk.body, &sh, sk.body };
    var best: Cert = .{};
    var revoked = false;
    var r: Reader = .{ .buf = sigs };
    while (try r.next()) |p| {
        if (p.tag != 2) continue;
        const s = parseSig(p.body) catch continue;
        if (!matches(s, pk) or (s.typ != 0x18 and s.typ != 0x28)) continue;
        selfCheck(s, pk, parts, now) catch continue;
        if (s.typ == 0x28) {
            revoked = true;
            continue;
        }
        var c = info(s);
        if (s.embedded) |e| if (parseSig(e)) |b| {
            c.cross = b.typ == 0x19 and matches(b, sk) and if (selfCheck(b, sk, parts, now)) |_| true else |_| false;
        } else |_| {};
        better(&best, c);
    }
    return alive(sk, best, revoked, now);
}

fn tryKey(block: []const u8, sig: Sig, d: []const u8, now: i64) Error!void {
    var it: Segs = .{ .r = .{ .buf = block } };
    const first = (try it.next()).?;
    const pk = parseKey(first.lead.body) catch return error.NoKey;
    var prim: ?Cert = null;
    var err: Error = error.NoKey;
    var seg: ?Seg = first;
    while (seg) |s| : (seg = try it.next()) {
        if (s.lead.tag != 6 and s.lead.tag != 14) continue;
        const k = if (s.lead.tag == 6) pk else parseKey(s.lead.body) catch continue;
        if (!matches(sig, k)) continue;
        if (prim == null) prim = try primary(pk, block, now);
        const c = if (s.lead.tag == 6) prim.? else subkey(pk, k, s.sigs, now) catch |e| {
            err = e;
            continue;
        };
        if (c.flags) |f| if (f & 2 == 0) {
            err = error.BadSignature;
            continue;
        };
        if (s.lead.tag == 14 and !c.cross) {
            err = error.BadSignature;
            continue;
        }
        check(sig, k, d, now) catch |e| {
            err = e;
            continue;
        };
        return;
    }
    return err;
}

fn verifyOne(keyring: []const u8, body: []const u8, data: []const u8, now: i64) Error!void {
    const sig = try parseSig(body);
    if (sig.typ != 0 and sig.typ != 1) return error.BadSignature;
    if (sig.hash < 8 or sig.hash > 10) return error.Unsupported;
    var out: [64]u8 = undefined;
    const d = try digest(sig, &.{data}, &out);
    var err: Error = error.NoKey;
    var r: Reader = .{ .buf = keyring };
    var start: ?usize = null;
    while (true) {
        const at = r.pos;
        const p = try r.next();
        if (p == null or p.?.tag == 6) {
            if (start) |s| {
                if (tryKey(keyring[s..at], sig, d, now)) |_| return else |e| if (err == error.NoKey) {
                    err = e;
                }
            }
            if (p == null) return err;
            start = at;
        }
    }
}

pub fn verify(keyring: []const u8, sigs: []const u8, data: []const u8, now: i64) Error!void {
    var err: Error = error.Malformed;
    var r: Reader = .{ .buf = sigs };
    while (try r.next()) |p| {
        if (p.tag != 2) return error.Malformed;
        if (verifyOne(keyring, p.body, data, now)) |_| return else |e| if (err == error.Malformed or err == error.NoKey) {
            err = e;
        }
    }
    return err;
}

fn line(text: []const u8, pos: *usize) ?[]const u8 {
    if (pos.* >= text.len) return null;
    const end = mem.findScalarPos(u8, text, pos.*, '\n') orelse text.len;
    const l = mem.trimEnd(u8, text[pos.*..end], "\r");
    pos.* = @min(end + 1, text.len + 1);
    return l;
}

fn armorBody(out: []u8, text: []const u8, pos: *usize, end_marker: []const u8) Error![]u8 {
    while (line(text, pos)) |l| if (mem.trim(u8, l, " \t").len == 0) break;
    var n: usize = 0;
    const dec = std.base64.standard.Decoder;
    while (line(text, pos)) |raw| {
        const l = mem.trim(u8, raw, " \t");
        if (mem.startsWith(u8, l, "-----END ")) {
            if (!mem.eql(u8, l, end_marker)) return error.Malformed;
            return out[0..n];
        }
        if (l.len > 0 and l[0] == '=') continue;
        const len = dec.calcSizeForSlice(l) catch return error.Malformed;
        if (n + len > out.len) return error.Malformed;
        dec.decode(out[n..][0..len], l) catch return error.Malformed;
        n += len;
    }
    return error.Malformed;
}

pub fn dearmor(out: []u8, text: []const u8) Error![]u8 {
    var pos: usize = 0;
    var n: usize = 0;
    var any = false;
    while (line(text, &pos)) |raw| {
        const l = mem.trim(u8, raw, " \t");
        if (!mem.startsWith(u8, l, "-----BEGIN PGP ") or !mem.endsWith(u8, l, "-----")) continue;
        var marker: [64]u8 = undefined;
        if (l.len > marker.len) return error.Malformed;
        const end = std.fmt.bufPrint(&marker, "-----END {s}", .{l["-----BEGIN ".len..]}) catch return error.Malformed;
        n += (try armorBody(out[n..], text, &pos, end)).len;
        any = true;
    }
    if (!any) return error.Malformed;
    return out[0..n];
}

pub const Summary = struct { fpr: [20]u8, uid: []const u8, keys: usize };

pub fn summary(keyring: []const u8) Error!Summary {
    var r: Reader = .{ .buf = keyring };
    var out: ?Summary = null;
    var keys: usize = 0;
    while (try r.next()) |p| switch (p.tag) {
        6 => {
            const k = try parseKey(p.body);
            keys += 1;
            if (out == null) out = .{ .fpr = k.fpr, .uid = "", .keys = 0 };
        },
        13 => if (out) |*o| if (o.uid.len == 0) {
            o.uid = p.body;
        },
        else => {},
    };
    var o = out orelse return error.NoKey;
    o.keys = keys;
    return o;
}

pub fn armored(data: []const u8) bool {
    return mem.find(u8, data[0..@min(data.len, 1024)], "-----BEGIN PGP ") != null;
}

pub const Clear = struct { text: []const u8, sig: []const u8 };

pub fn cleartext(out: []u8, input: []const u8) Error!Clear {
    var pos: usize = 0;
    const first = while (line(input, &pos)) |l| {
        if (mem.trim(u8, l, " \t").len > 0) break l;
    } else return error.Malformed;
    if (!mem.eql(u8, mem.trimEnd(u8, first, " \t"), "-----BEGIN PGP SIGNED MESSAGE-----")) return error.Malformed;
    while (line(input, &pos)) |l| {
        if (mem.trim(u8, l, " \t").len == 0) break;
        if (!mem.startsWith(u8, l, "Hash: ")) return error.Malformed;
    }
    var n: usize = 0;
    var started = false;
    while (line(input, &pos)) |raw| {
        if (mem.eql(u8, mem.trimEnd(u8, raw, " \t"), "-----BEGIN PGP SIGNATURE-----")) {
            const text = out[0..n];
            const sig = try armorBody(out[n..], input, &pos, "-----END PGP SIGNATURE-----");
            while (line(input, &pos)) |l| if (mem.trim(u8, l, " \t").len > 0) return error.Malformed;
            return .{ .text = text, .sig = sig };
        }
        var l = mem.trimEnd(u8, raw, " \t");
        if (mem.startsWith(u8, l, "- ")) l = l[2..] else if (mem.startsWith(u8, l, "-")) return error.Malformed;
        if (n + l.len + 1 > out.len) return error.Malformed;
        if (started) {
            out[n] = '\n';
            n += 1;
        }
        started = true;
        @memcpy(out[n..][0..l.len], l);
        n += l.len;
    }
    return error.Malformed;
}

const td = "testdata/pgp/";
const msg = @embedFile(td ++ "data");
const t0 = 1795661232 + 3600;
const day = 86400;

test "valid rsa, ed25519 and subkey signatures" {
    try verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "rsa.sig"), msg, t0);
    try verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "ed.sig"), msg, t0);
    try verify(@embedFile(td ++ "sub.gpg"), @embedFile(td ++ "sub.sig"), msg, t0);
    const ring = @embedFile(td ++ "ed.gpg") ++ @embedFile(td ++ "sub.gpg") ++ @embedFile(td ++ "rsa.gpg");
    try verify(ring, @embedFile(td ++ "sub.sig") ++ @embedFile(td ++ "rsa.sig"), msg, t0);
    try verify(ring, @embedFile(td ++ "exp.sig") ++ @embedFile(td ++ "ed.sig"), msg, t0);
    var big: [2 * 1024 * 1024]u8 = @splat(0);
    try verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "big.sig"), &big, t0);
    big[1000] = 1;
    try std.testing.expectError(error.BadSignature, verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "big.sig"), &big, t0));
}

test "new format headers and partial lengths" {
    const ed = @embedFile(td ++ "ed.sig");
    const rs = @embedFile(td ++ "rsa.sig");
    const n = rs.len - 3;
    const new = [_]u8{ 0xc2, ed.len - 2 } ++ ed[2..].* ++ [_]u8{ 0xc2, 192 + ((n - 192) >> 8), (n - 192) & 0xff } ++ rs[3..].*;
    try verify(@embedFile(td ++ "ed.gpg"), &new, msg, t0);
    try verify(@embedFile(td ++ "rsa.gpg"), &new, msg, t0);
    try std.testing.expectError(error.Malformed, verify(@embedFile(td ++ "ed.gpg"), &([_]u8{ 0xc2, 0xe0 } ++ ed[2..].*), msg, t0));
    try std.testing.expectError(error.Malformed, verify(@embedFile(td ++ "ed.gpg"), ed[0 .. ed.len - 1], msg, t0));
    try std.testing.expectError(error.Malformed, verify(@embedFile(td ++ "ed.gpg"), "", msg, t0));
}

test "rejected signatures" {
    const x = std.testing.expectError;
    try x(error.BadSignature, verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "rsa.sig"), "malta pgp test datA\n", t0));
    try x(error.BadSignature, verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "ed.sig"), "malta pgp test datA\n", t0));
    try x(error.NoKey, verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "rsa.sig"), msg, t0));
    try x(error.NoKey, verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "sub.sig"), msg, t0));
    try verify(@embedFile(td ++ "exp.gpg"), @embedFile(td ++ "exp.sig"), msg, t0);
    try x(error.KeyExpired, verify(@embedFile(td ++ "exp.gpg"), @embedFile(td ++ "exp.sig"), msg, t0 + 2 * day));
    try verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "ed-sigexp.sig"), msg, t0);
    try x(error.SignatureExpired, verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "ed-sigexp.sig"), msg, t0 + 2 * day));
    try x(error.NoKey, verify(@embedFile(td ++ "ed.gpg"), @embedFile(td ++ "ed.sig"), msg, t0 - 2 * day));
    try x(error.Revoked, verify(@embedFile(td ++ "rev.gpg"), @embedFile(td ++ "rev.sig"), msg, t0));
    try x(error.Revoked, verify(@embedFile(td ++ "subrev.gpg"), @embedFile(td ++ "sub.sig"), msg, t0));
    try x(error.Unsupported, verify(@embedFile(td ++ "rsa.gpg"), @embedFile(td ++ "rsa-sha1.sig"), msg, t0));
}

test "armored keys, text signatures and cleartext messages" {
    var kb: [4096]u8 = undefined;
    const key = try dearmor(&kb, @embedFile(td ++ "clear.asc"));
    const data = @embedFile(td ++ "clear-data");
    try verify(key, @embedFile(td ++ "text.sig"), data, t0);
    const crlf = try mem.replaceOwned(u8, std.testing.allocator, data, "\n", "\r\n");
    defer std.testing.allocator.free(crlf);
    try verify(key, @embedFile(td ++ "text.sig"), crlf, t0);
    var cb: [4096]u8 = undefined;
    const c = try cleartext(&cb, @embedFile(td ++ "clear.txt"));
    try std.testing.expect(mem.find(u8, c.text, "Label: Test\nSuite") != null);
    try std.testing.expect(mem.find(u8, c.text, "\n- dashed line\n") != null);
    try verify(key, c.sig, c.text, t0);
    const x = std.testing.expectError;
    var tb: [4096]u8 = undefined;
    const tampered = try mem.replaceOwned(u8, std.testing.allocator, @embedFile(td ++ "clear.txt"), "Suite: stable", "Suite: stabla");
    defer std.testing.allocator.free(tampered);
    const t = try cleartext(&tb, tampered);
    try x(error.BadSignature, verify(key, t.sig, t.text, t0));
    const extra = "Suite: evil\n" ++ @embedFile(td ++ "clear.txt");
    try x(error.Malformed, cleartext(&tb, extra));
    try x(error.Malformed, cleartext(&tb, @embedFile(td ++ "clear.txt") ++ "Suite: evil\n"));
    try x(error.NoKey, verify(@embedFile(td ++ "ed.gpg"), c.sig, c.text, t0));
    try x(error.Malformed, dearmor(&kb, "no armor here"));
    try std.testing.expect(armored(@embedFile(td ++ "clear.asc")) and !armored(@embedFile(td ++ "ed.gpg")));
    const sm = try summary(key);
    try std.testing.expectEqualStrings("43F8E343173AE39931C3A97CC69F27AA9A068CA8", &std.fmt.bytesToHex(sm.fpr, .upper));
    try std.testing.expectEqualStrings("malta clear <clear@example.invalid>", sm.uid);
    try std.testing.expectError(error.NoKey, summary(""));
}

test "real microsoft repository signatures" {
    const now = 1795680000;
    var kb: [4096]u8 = undefined;
    const key = try dearmor(&kb, @embedFile(td ++ "ms.asc"));
    var sb: [2048]u8 = undefined;
    const repomd = @embedFile(td ++ "ms-repomd.xml");
    try verify(key, try dearmor(&sb, @embedFile(td ++ "ms-repomd.xml.asc")), repomd, now);
    var bad = repomd.*;
    bad[100] ^= 1;
    try std.testing.expectError(error.BadSignature, verify(key, try dearmor(&sb, @embedFile(td ++ "ms-repomd.xml.asc")), &bad, now));
    var cb: [8192]u8 = undefined;
    const c = try cleartext(&cb, @embedFile(td ++ "ms-InRelease"));
    try verify(key, c.sig, c.text, now);
    try std.testing.expect(mem.startsWith(u8, c.text, "Origin: microsoft-ubuntu-noble-prod noble\n"));
}

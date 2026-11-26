const std = @import("std");
const Io = std.Io;
const Allocator = std.mem.Allocator;
const runCapture = @import("../ctx.zig").runCapture;

pub const Job = struct {
    path: []const u8,
    out: []const u8,
    sig: bool = false,
    suffix: []const u8 = "",
    size: u64 = 0,
    mark: ?usize = null,
    range: ?[2]u64 = null,
};

pub const Tracker = struct {
    marks: []std.atomic.Value(bool) = &.{},
    finished: std.atomic.Value(usize) = .init(0),
};

fn setMark(track: ?*Tracker, mark: ?usize) void {
    const t = track orelse return;
    const i = mark orelse return;
    if (i < t.marks.len) t.marks[i].store(true, .release);
}

pub const Scores = struct {
    map: std.StringArrayHashMapUnmanaged(u64) = .empty,

    pub fn load(io: Io, gpa: Allocator, file: []const u8) Scores {
        var s: Scores = .{};
        const text = Io.Dir.cwd().readFileAlloc(io, file, gpa, .limited(1 << 20)) catch return s;
        var it = std.mem.tokenizeScalar(u8, text, '\n');
        while (it.next()) |line| {
            const tab = std.mem.findScalar(u8, line, '\t') orelse continue;
            const v = std.fmt.parseInt(u64, line[0..tab], 10) catch continue;
            s.map.put(gpa, line[tab + 1 ..], v) catch return s;
        }
        return s;
    }

    pub fn save(self: *const Scores, io: Io, gpa: Allocator, file: []const u8) void {
        var text: std.ArrayList(u8) = .empty;
        defer text.deinit(gpa);
        var it = self.map.iterator();
        while (it.next()) |e| text.print(gpa, "{d}\t{s}\n", .{ e.value_ptr.*, e.key_ptr.* }) catch return;
        const tmp = std.fmt.allocPrint(gpa, "{s}.{d}.part", .{ file, std.os.linux.getpid() }) catch return;
        defer gpa.free(tmp);
        Io.Dir.cwd().createDirPath(io, std.fs.path.dirname(file) orelse ".") catch return;
        Io.Dir.cwd().writeFile(io, .{ .sub_path = tmp, .data = text.items }) catch return;
        Io.Dir.rename(Io.Dir.cwd(), tmp, Io.Dir.cwd(), file, io) catch {};
    }

    pub fn record(self: *Scores, gpa: Allocator, server: []const u8, speed: u64) void {
        const e = self.map.getOrPut(gpa, server) catch return;
        e.value_ptr.* = if (e.found_existing) (e.value_ptr.* * 3 + speed) / 4 else speed;
    }

    pub fn order(self: *const Scores, gpa: Allocator, servers: []const []const u8) ![]const []const u8 {
        var known: std.ArrayList([]const u8) = .empty;
        var fresh: std.ArrayList([]const u8) = .empty;
        for (servers) |s| try (if (self.map.contains(s)) &known else &fresh).append(gpa, s);
        std.mem.sort([]const u8, known.items, self, struct {
            fn gt(sc: *const Scores, a: []const u8, b: []const u8) bool {
                return sc.map.get(a).? > sc.map.get(b).?;
            }
        }.gt);
        if (fresh.items.len > 0) try known.insert(gpa, @min(1, known.items.len), fresh.orderedRemove(0));
        try known.appendSlice(gpa, fresh.items);
        return known.items;
    }
};

const max_slots = 3;

const Slot = struct {
    server: []const u8,
    batch: usize = 1,
    speed: ?u64 = null,
    dead: bool = false,
};

const Fetch = struct {
    io: Io,
    queue: std.ArrayList(Job),
    slots: []Slot,
    track: ?*Tracker,
    mutex: Io.Mutex = .init,

    fn take(self: *Fetch, slot: *Slot, gpa: Allocator) ?[]Job {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        if (slot.dead or self.queue.items.len == 0) return null;
        const n = @min(slot.batch, self.queue.items.len);
        const jobs = gpa.dupe(Job, self.queue.items[0..n]) catch return null;
        self.queue.replaceRangeAssumeCapacity(0, n, &.{});
        return jobs;
    }

    fn done(self: *Fetch, slot: *Slot, jobs: []const Job, speed: ?u64) void {
        self.mutex.lockUncancelable(self.io);
        defer self.mutex.unlock(self.io);
        const s = speed orelse {
            slot.dead = true;
            self.queue.insertSlice(std.heap.smp_allocator, 0, jobs) catch {};
            return;
        };
        slot.speed = s;
        slot.batch *= 2;
        for (jobs) |j| setMark(self.track, j.mark);
        var best: u64 = 0;
        for (self.slots) |o| if (!o.dead) if (o.speed) |v| {
            best = @max(best, v);
        };
        for (self.slots) |*o| if (!o.dead) if (o.speed) |v| {
            if (v * 3 < best) o.dead = true;
        };
    }

    fn work(self: *Fetch, slot: *Slot) void {
        var arena: std.heap.ArenaAllocator = .init(std.heap.smp_allocator);
        defer arena.deinit();
        while (true) {
            _ = arena.reset(.retain_capacity);
            const jobs = self.take(slot, arena.allocator()) orelse return;
            self.done(slot, jobs, download(self.io, arena.allocator(), slot.server, jobs));
        }
    }
};

pub fn argv(gpa: Allocator, server: []const u8, jobs: []const Job) ![]const []const u8 {
    var a: std.ArrayList([]const u8) = .empty;
    try a.appendSlice(gpa, &.{ "curl", "--parallel" });
    for (jobs, 0..) |j, i| {
        if (i > 0) try a.append(gpa, "--next");
        try a.appendSlice(gpa, &.{ "-fsS", "-L", "-A", "malta/0.1", "-w", "%{size_download}\\n" });
        if (j.range) |r| try a.appendSlice(gpa, &.{ "-r", try std.fmt.allocPrint(gpa, "{d}-{d}", .{ r[0], r[1] }) });
        try a.appendSlice(gpa, &.{ "-o", j.out, try std.fmt.allocPrint(gpa, "{s}/{s}{s}", .{ server, j.path, j.suffix }) });
        if (j.sig) try a.appendSlice(gpa, &.{ "-o", try std.fmt.allocPrint(gpa, "{s}.sig", .{j.out}), try std.fmt.allocPrint(gpa, "{s}/{s}.sig", .{ server, j.path }) });
    }
    return a.items;
}

fn download(io: Io, gpa: Allocator, server: []const u8, jobs: []const Job) ?u64 {
    const start = Io.Timestamp.now(io, .awake);
    const r = runCapture(io, gpa, argv(gpa, server, jobs) catch return null, null, 1 << 16) catch return null;
    if (r.code != 0) return null;
    const ns: u64 = @intCast(@max(1, start.durationTo(Io.Timestamp.now(io, .awake)).toNanoseconds()));
    var bytes: u64 = 0;
    var it = std.mem.tokenizeScalar(u8, r.stdout, '\n');
    while (it.next()) |l| bytes += std.fmt.parseInt(u64, l, 10) catch 0;
    return @intCast(@min(std.math.maxInt(u64), @as(u128, bytes) * std.time.ns_per_s / ns));
}

const split_min: u64 = 32 << 20;
const max_parts: usize = 4;

const Split = struct {
    path: []const u8,
    out: []const u8,
    sig: bool,
    parts: []const []const u8,
    ranges: []const [2]u64,
    mark: ?usize,
};

fn expand(gpa: Allocator, jobs: []const Job, servers: usize, queue: *std.ArrayList(Job), splits: *std.ArrayList(Split)) !void {
    for (jobs) |j| {
        const n = if (j.size >= split_min) @min(servers, max_parts) else 1;
        if (n < 2) {
            try queue.append(gpa, j);
            continue;
        }
        const len = (j.size + n - 1) / n;
        var parts: std.ArrayList([]const u8) = .empty;
        var ranges: std.ArrayList([2]u64) = .empty;
        var start: u64 = 0;
        while (start < j.size) {
            const end = @min(j.size, start + len) - 1;
            const out = try std.fmt.allocPrint(gpa, "{s}.part{d}", .{ j.out, parts.items.len });
            try parts.append(gpa, out);
            try ranges.append(gpa, .{ start, end });
            try queue.append(gpa, .{ .path = j.path, .out = out, .range = .{ start, end } });
            start = end + 1;
        }
        if (j.sig) try queue.append(gpa, .{ .path = j.path, .out = try std.fmt.allocPrint(gpa, "{s}.sig", .{j.out}), .suffix = ".sig" });
        try splits.append(gpa, .{ .path = j.path, .out = j.out, .sig = j.sig, .parts = parts.items, .ranges = ranges.items, .mark = j.mark });
    }
}

pub fn bytesOnDisk(io: Io, path: []const u8) u64 {
    var n = fileBytes(io, path) orelse 0;
    var buf: [std.fs.max_path_bytes]u8 = undefined;
    for (0..max_parts) |i| {
        const p = std.fmt.bufPrint(&buf, "{s}.part{d}", .{ path, i }) catch break;
        n += fileBytes(io, p) orelse break;
    }
    return n;
}

fn fileBytes(io: Io, path: []const u8) ?u64 {
    const f = Io.Dir.cwd().openFile(io, path, .{}) catch return null;
    defer f.close(io);
    const st = f.stat(io) catch return null;
    return st.size;
}

fn concat(io: Io, gpa: Allocator, out: []const u8, parts: []const []const u8) !void {
    const dst = try Io.Dir.cwd().createFile(io, out, .{});
    defer dst.close(io);
    const buf = try gpa.alloc(u8, 1 << 20);
    defer gpa.free(buf);
    var pos: u64 = 0;
    for (parts) |p| {
        const src = try Io.Dir.cwd().openFile(io, p, .{});
        defer src.close(io);
        var off: u64 = 0;
        while (true) {
            const n = try src.readPositionalAll(io, buf, off);
            if (n == 0) break;
            try dst.writePositionalAll(io, buf[0..n], pos);
            off += n;
            pos += n;
        }
    }
}

pub fn fetch(io: Io, gpa: Allocator, scores_file: []const u8, servers: []const []const u8, jobs: []const Job, track: ?*Tracker) !bool {
    defer {
        if (track) |t| _ = t.finished.fetchAdd(1, .monotonic);
    }
    if (jobs.len == 0) return true;
    if (servers.len == 0) return false;
    var scores: Scores = .load(io, gpa, scores_file);
    const order = try scores.order(gpa, servers);
    var queue: std.ArrayList(Job) = .empty;
    var splits: std.ArrayList(Split) = .empty;
    try expand(std.heap.smp_allocator, jobs, order.len, &queue, &splits);
    const k = @min(order.len, queue.items.len, max_slots);
    var f: Fetch = .{ .io = io, .queue = queue, .slots = try gpa.alloc(Slot, k), .track = track };
    defer f.queue.deinit(std.heap.smp_allocator);
    for (f.slots, order[0..k]) |*s, srv| s.* = .{ .server = srv, .batch = if (k == 1) f.queue.items.len else 1 };
    var group: Io.Group = .init;
    for (f.slots) |*s| group.async(io, Fetch.work, .{ &f, s });
    group.await(io) catch {};
    for (f.slots) |s| if (s.speed) |v| scores.record(gpa, s.server, v);
    for (order[k..]) |srv| {
        if (f.queue.items.len == 0) break;
        if (download(io, gpa, srv, f.queue.items)) |v| {
            for (f.queue.items) |j| setMark(track, j.mark);
            scores.record(gpa, srv, v);
            f.queue.clearRetainingCapacity();
        }
    }
    var ok = f.queue.items.len == 0;
    for (splits.items) |s| {
        var good = true;
        for (s.parts, s.ranges) |p, r| {
            const st = Io.Dir.cwd().statFile(io, p, .{}) catch {
                good = false;
                break;
            };
            if (st.size != r[1] - r[0] + 1) {
                good = false;
                break;
            }
        }
        if (good) concat(io, gpa, s.out, s.parts) catch {
            good = false;
        };
        if (!good) {
            for (s.parts) |p| Io.Dir.cwd().deleteFile(io, p) catch {};
            const whole = [_]Job{.{ .path = s.path, .out = s.out, .sig = s.sig }};
            for (order) |srv| {
                if (download(io, gpa, srv, &whole) != null) {
                    good = true;
                    break;
                }
            }
        }
        if (good) setMark(track, s.mark) else ok = false;
        for (s.parts) |p| Io.Dir.cwd().deleteFile(io, p) catch {};
    }
    scores.save(io, gpa, scores_file);
    return ok;
}

pub const Http = struct {
    client: std.http.Client,
    base: []const u8,
    requests: std.atomic.Value(u32) = .init(0),
    bytes: std.atomic.Value(u64) = .init(0),

    pub fn init(io: Io, gpa: Allocator, arena: Allocator, env: ?*const std.process.Environ.Map, base: []const u8) !Http {
        var h: Http = .{ .client = .{ .allocator = gpa, .io = io, .read_buffer_size = 64 * 1024 }, .base = std.mem.trimEnd(u8, base, "/") };
        if (env) |e| try h.client.initDefaultProxies(arena, e);
        return h;
    }

    pub fn deinit(self: *Http) void {
        self.client.deinit();
    }

    pub fn get(self: *Http, path: []const u8, consumer: anytype) !void {
        const io = self.client.io;
        const gpa = self.client.allocator;
        _ = self.requests.fetchAdd(1, .monotonic);
        const url = try std.fmt.allocPrint(gpa, "{s}/{s}", .{ self.base, path });
        defer gpa.free(url);
        const buf = try gpa.alloc(u8, 64 * 1024);
        defer gpa.free(buf);
        if (std.mem.startsWith(u8, url, "file://")) {
            const f = Io.Dir.cwd().openFile(io, url[7..], .{}) catch |e| return if (e == error.FileNotFound) error.NotFound else e;
            defer f.close(io);
            var r = f.reader(io, buf);
            _ = self.bytes.fetchAdd(r.getSize() catch 0, .monotonic);
            return consumer.take(&r.interface);
        }
        var req = try self.client.request(.GET, try std.Uri.parse(url), .{ .headers = .{ .user_agent = .{ .override = "malta/0.1" }, .accept_encoding = .omit } });
        defer req.deinit();
        try req.sendBodiless();
        var resp = try req.receiveHead(buf[0 .. 8 * 1024]);
        if (resp.head.status == .not_found) return error.NotFound;
        if (resp.head.status != .ok) return error.NetworkFailed;
        _ = self.bytes.fetchAdd(resp.head.content_length orelse 0, .monotonic);
        return consumer.take(resp.reader(buf));
    }

    pub fn getAlloc(self: *Http, gpa: Allocator, path: []const u8, limit: usize) ![]u8 {
        var c: struct {
            gpa: Allocator,
            limit: usize,
            out: []u8 = &.{},
            pub fn take(s: *@This(), r: *Io.Reader) !void {
                s.out = try r.allocRemaining(s.gpa, .limited(s.limit));
            }
        } = .{ .gpa = gpa, .limit = limit };
        try self.get(path, &c);
        return c.out;
    }
};

pub fn Queue(comptime T: type) type {
    return struct {
        const Self = @This();
        io: Io,
        gpa: Allocator,
        items: std.ArrayList(T) = .empty,
        busy: usize = 0,
        err: ?anyerror = null,
        mutex: Io.Mutex = .init,
        cond: Io.Condition = .init,

        pub fn push(q: *Self, item: T) !void {
            q.mutex.lockUncancelable(q.io);
            defer q.mutex.unlock(q.io);
            try q.items.append(q.gpa, item);
            q.cond.signal(q.io);
        }

        pub fn run(q: *Self, workers: usize) !void {
            var group: Io.Group = .init;
            for (0..workers) |_| group.concurrent(q.io, work, .{q}) catch break;
            work(q);
            group.await(q.io) catch {};
            q.items.deinit(q.gpa);
            if (q.err) |e| return e;
        }

        fn work(q: *Self) void {
            q.mutex.lockUncancelable(q.io);
            defer q.mutex.unlock(q.io);
            while (true) {
                while (q.items.items.len == 0 and q.busy > 0 and q.err == null) q.cond.waitUncancelable(q.io, &q.mutex);
                if (q.items.items.len == 0 or q.err != null) break;
                const job = q.items.pop().?;
                q.busy += 1;
                q.mutex.unlock(q.io);
                const r = job.work(q);
                q.mutex.lockUncancelable(q.io);
                q.busy -= 1;
                if (r) |_| {} else |e| {
                    if (q.err == null) q.err = e;
                }
                q.cond.broadcast(q.io);
            }
            q.cond.broadcast(q.io);
        }
    };
}

test "order puts the fastest known server first and tries one new server second" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var s: Scores = .{};
    try s.map.put(gpa, "https://slow", 10);
    try s.map.put(gpa, "https://fast", 1000);
    const o = try s.order(gpa, &.{ "https://new1", "https://slow", "https://new2", "https://fast" });
    try std.testing.expectEqualStrings("https://fast", o[0]);
    try std.testing.expectEqualStrings("https://new1", o[1]);
    try std.testing.expectEqualStrings("https://slow", o[2]);
    try std.testing.expectEqualStrings("https://new2", o[3]);
    s.record(gpa, "https://fast", 0);
    try std.testing.expectEqual(@as(u64, 750), s.map.get("https://fast").?);
}

test "fetch switches away from a server that fails and keeps the files" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(gpa, "{s}/.zig-cache/tmp/{s}", .{ try std.process.currentPathAlloc(io, gpa), tmp.sub_path });
    try Io.Dir.cwd().createDirPath(io, try std.fmt.allocPrint(gpa, "{s}/good", .{dir}));
    var jobs: std.ArrayList(Job) = .empty;
    for (0..5) |i| {
        const name = try std.fmt.allocPrint(gpa, "p{d}.pkg", .{i});
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = try std.fmt.allocPrint(gpa, "{s}/good/{s}", .{ dir, name }), .data = name });
        try jobs.append(gpa, .{ .path = name, .out = try std.fmt.allocPrint(gpa, "{s}/{s}", .{ dir, name }) });
    }
    const scores = try std.fmt.allocPrint(gpa, "{s}/scores", .{dir});
    const bad = try std.fmt.allocPrint(gpa, "file://{s}/missing", .{dir});
    const good = try std.fmt.allocPrint(gpa, "file://{s}/good", .{dir});
    try std.testing.expect(try fetch(io, gpa, scores, &.{ bad, good }, jobs.items, null));
    for (jobs.items) |j| {
        const got = try Io.Dir.cwd().readFileAlloc(io, j.out, gpa, .limited(64));
        try std.testing.expectEqualStrings(j.path, got);
    }
    const s = Scores.load(io, gpa, scores);
    try std.testing.expect(s.map.contains(good));
    try std.testing.expect(!s.map.contains(bad));
}

test "expand splits a big job into ranges and keeps the signature apart" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    var queue: std.ArrayList(Job) = .empty;
    var splits: std.ArrayList(Split) = .empty;
    const size = split_min + 10;
    try expand(gpa, &.{.{ .path = "p.pkg", .out = "p", .sig = true, .size = size, .mark = 3 }}, 2, &queue, &splits);
    try std.testing.expectEqual(@as(usize, 3), queue.items.len);
    try std.testing.expectEqual(@as(u64, 0), queue.items[0].range.?[0]);
    try std.testing.expectEqual(size - 1, queue.items[1].range.?[1]);
    try std.testing.expectEqual(@as(usize, 1), splits.items.len);
    try std.testing.expectEqual(@as(?usize, 3), splits.items[0].mark);
    try std.testing.expectEqualStrings(".sig", queue.items[2].suffix);
    try std.testing.expectEqual(@as(?usize, null), queue.items[2].mark);
}

test "concat joins parts in order" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(gpa, "{s}/.zig-cache/tmp/{s}", .{ try std.process.currentPathAlloc(io, gpa), tmp.sub_path });
    try Io.Dir.cwd().createDirPath(io, dir);
    var parts: std.ArrayList([]const u8) = .empty;
    for ([_][]const u8{ "ab", "cd", "ef" }) |data| {
        const p = try std.fmt.allocPrint(gpa, "{s}/part{d}", .{ dir, parts.items.len });
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = p, .data = data });
        try parts.append(gpa, p);
    }
    const out = try std.fmt.allocPrint(gpa, "{s}/out", .{dir});
    try concat(io, gpa, out, parts.items);
    try std.testing.expectEqualStrings("abcdef", try Io.Dir.cwd().readFileAlloc(io, out, gpa, .limited(16)));
}

test "bytesOnDisk counts finished files and pending split parts" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const io = std.testing.io;
    const gpa = arena.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(gpa, "{s}/.zig-cache/tmp/{s}", .{ try std.process.currentPathAlloc(io, gpa), tmp.sub_path });
    try Io.Dir.cwd().createDirPath(io, dir);
    const out = try std.fmt.allocPrint(gpa, "{s}/pkg", .{dir});
    try std.testing.expectEqual(@as(u64, 0), bytesOnDisk(io, out));
    for ([_][]const u8{ "ab", "cde" }, 0..) |data, i| {
        const p = try std.fmt.allocPrint(gpa, "{s}.part{d}", .{ out, i });
        try Io.Dir.cwd().writeFile(io, .{ .sub_path = p, .data = data });
    }
    try std.testing.expectEqual(@as(u64, 5), bytesOnDisk(io, out));
    try Io.Dir.cwd().writeFile(io, .{ .sub_path = out, .data = "abcdefgh" });
    try std.testing.expectEqual(@as(u64, 13), bytesOnDisk(io, out));
}

test "fetch reassembles a big file split across mirrors" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const io = std.testing.io;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = try std.fmt.allocPrint(gpa, "{s}/.zig-cache/tmp/{s}", .{ try std.process.currentPathAlloc(io, gpa), tmp.sub_path });
    try Io.Dir.cwd().createDirPath(io, dir);
    const size = split_min + 4096;
    const f = try Io.Dir.cwd().createFile(io, try std.fmt.allocPrint(gpa, "{s}/big.pkg", .{dir}), .{});
    try f.setLength(io, size);
    f.close(io);
    var marks = [_]std.atomic.Value(bool){.init(false)};
    var track: Tracker = .{ .marks = &marks };
    const out = try std.fmt.allocPrint(gpa, "{s}/out.pkg", .{dir});
    const jobs = [_]Job{.{ .path = "big.pkg", .out = out, .size = size, .mark = 0 }};
    const url = try std.fmt.allocPrint(gpa, "file://{s}", .{dir});
    try std.testing.expect(try fetch(io, gpa, try std.fmt.allocPrint(gpa, "{s}/scores", .{dir}), &.{ url, url }, &jobs, &track));
    try std.testing.expectEqual(size, (try Io.Dir.cwd().statFile(io, out, .{})).size);
    try std.testing.expect(marks[0].load(.acquire));
    try std.testing.expectEqual(@as(usize, 1), track.finished.load(.acquire));
}

test "queue runs jobs that push more jobs and reports the first error" {
    const T = struct {
        n: u32,
        sum: *std.atomic.Value(u32),
        pub fn work(j: @This(), q: *Queue(@This())) !void {
            _ = j.sum.fetchAdd(j.n, .monotonic);
            if (j.n == 99) return error.Boom;
            if (j.n < 4) try q.push(.{ .n = j.n + 1, .sum = j.sum });
        }
    };
    var sum: std.atomic.Value(u32) = .init(0);
    var q: Queue(T) = .{ .io = std.testing.io, .gpa = std.testing.allocator };
    for (0..3) |_| try q.push(.{ .n = 1, .sum = &sum });
    try q.run(4);
    try std.testing.expectEqual(30, sum.load(.monotonic));
    q = .{ .io = std.testing.io, .gpa = std.testing.allocator };
    try q.push(.{ .n = 99, .sum = &sum });
    try std.testing.expectError(error.Boom, q.run(2));
}

test "http reads file urls and reports missing files" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const gpa = arena.allocator();
    const io = std.testing.io;
    var h = try Http.init(io, std.testing.allocator, gpa, null, try std.fmt.allocPrint(gpa, "file://{s}/src/core/", .{try std.process.currentPathAlloc(io, gpa)}));
    defer h.deinit();
    try std.testing.expectEqualStrings(@embedFile("mirrors.zig"), try h.getAlloc(gpa, "mirrors.zig", 1 << 20));
    try std.testing.expectError(error.NotFound, h.getAlloc(gpa, "missing", 10));
    try std.testing.expectError(error.StreamTooLong, h.getAlloc(gpa, "mirrors.zig", 10));
    try std.testing.expectEqual(3, h.requests.load(.monotonic));
}

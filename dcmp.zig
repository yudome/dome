const std = @import("std");
const gv = @import("src/core/gvariant.zig");

pub fn main(init: std.process.Init) !void {
    const a = init.arena.allocator();
    var it = try init.minimal.args.iterateAllocator(a);
    _ = it.next();
    const pa = it.next().?;
    const pb = it.next().?;
    const da = try std.Io.Dir.cwd().readFileAlloc(init.io, pa, a, .limited(1 << 20));
    const db = try std.Io.Dir.cwd().readFileAlloc(init.io, pb, a, .limited(1 << 20));
    const va: gv.Value = .{ .type = "(ssasta{sv})", .data = da };
    const vb: gv.Value = .{ .type = "(ssasta{sv})", .data = db };
    var same = true;
    for (0..4) |i| if (!std.mem.eql(u8, (try va.child(i)).data, (try vb.child(i)).data)) {
        std.debug.print("field {d} differs\n", .{i});
        same = false;
    };
    const ma = try va.child(4);
    const mb = try vb.child(4);
    if (try ma.len() != try mb.len()) {
        std.debug.print("key count {d} vs {d}\n", .{ try ma.len(), try mb.len() });
        same = false;
    }
    for (0..try ma.len()) |i| {
        const e = try ma.child(i);
        const k = try (try e.child(0)).get([]const u8);
        const want = try (try e.child(1)).child(0);
        const got = (try mb.lookup(k)) orelse {
            std.debug.print("missing {s}\n", .{k});
            same = false;
            continue;
        };
        if (!std.mem.eql(u8, want.type, got.type) or !std.mem.eql(u8, want.data, got.data)) {
            std.debug.print("value differs {s}\n", .{k});
            same = false;
        }
    }
    std.debug.print("{s}\n", .{if (same) "DEPLOY SAME CONTENT" else "DEPLOY DIFFERS"});
}

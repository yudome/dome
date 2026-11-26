const std = @import("std");

const frames = [_][]const u8{ "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" };

pub const done = "\x1b[32m✓\x1b[0m";

pub fn frame(n: usize) []const u8 {
    return frames[n % frames.len];
}

test frame {
    try std.testing.expectEqualStrings("⠋", frame(0));
    try std.testing.expectEqualStrings("⠋", frame(frames.len));
}

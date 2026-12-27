const gl = @import("../gl.zig");
const glyph = @import("glyph.zig");
const Text = @import("text.zig").Text;
const Color = gl.Color;

pub const width: f32 = 380;
pub const height: f32 = 128;

pub fn draw(r: *gl.Renderer, text: *Text, win_w: f32, win_h: f32, top_inset: f32, hover: bool, dragging: bool) void {
    const box: gl.Rect = .{ .x = 12, .y = top_inset + 6, .w = win_w - 24, .h = win_h - top_inset - 18 };
    const hot = hover or dragging;
    r.rect(box, Color.white(if (dragging) 0.16 else if (hover) 0.09 else 0.05), 16);
    const icon_box: gl.Rect = .{ .x = box.x, .y = box.y + 4, .w = box.w, .h = box.h * 0.55 };
    text.icon(r, glyph.drop, icon_box, 28, Color.white(if (hot) 1 else 0.8));
    const label: gl.Rect = .{ .x = box.x + 8, .y = box.y + box.h * 0.58, .w = box.w - 16, .h = 22 };
    text.drawFit(r, if (dragging) "Drop to play" else "Drop a file or click to open", label, 13, Color.white(if (hot) 0.95 else 0.7), true);
}

const std = @import("std");
const builtin = @import("builtin");
const c = @import("c");
const assets = @import("assets");
const gl = @import("../gl.zig");

const atlas_size = 1024;

const Glyph = struct {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    left: i16,
    top: i16,
    advance: f32,
};

const Face = struct {
    face: c.FT_Face,
    px: u32 = 0,
};

extern fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: ?*anyopaque) ?*anyopaque;
extern fn CTFontCopyAttribute(font: ?*anyopaque, attribute: ?*anyopaque) ?*anyopaque;
extern fn CFURLGetFileSystemRepresentation(url: ?*anyopaque, resolve: u8, buffer: [*]u8, max: c_long) u8;
extern fn CFRelease(ref: ?*anyopaque) void;
extern var kCTFontURLAttribute: ?*anyopaque;

fn systemFont(buf: *[4096]u8) ?struct { [:0]const u8, c_long } {
    if (builtin.os.tag == .macos) {
        const font = CTFontCreateUIFontForLanguage(2, 13, null) orelse return null;
        defer CFRelease(font);
        const url = CTFontCopyAttribute(font, kCTFontURLAttribute) orelse return null;
        defer CFRelease(url);
        if (CFURLGetFileSystemRepresentation(url, 1, buf, buf.len) == 0) return null;
        const n = std.mem.findScalar(u8, buf, 0) orelse return null;
        return .{ buf[0..n :0], 0 };
    }
    const config = c.FcInitLoadConfigAndFonts() orelse return null;
    defer c.FcConfigDestroy(config);
    const pattern = c.FcNameParse("sans-serif") orelse return null;
    defer c.FcPatternDestroy(pattern);
    _ = c.FcConfigSubstitute(config, pattern, c.FcMatchPattern);
    c.FcDefaultSubstitute(pattern);
    var result: c.FcResult = undefined;
    const match = c.FcFontMatch(config, pattern, &result) orelse return null;
    defer c.FcPatternDestroy(match);
    var file: [*c]c.FcChar8 = null;
    if (c.FcPatternGetString(match, c.FC_FILE, 0, &file) != c.FcResultMatch or file == null) return null;
    var index: c_int = 0;
    _ = c.FcPatternGetInteger(match, c.FC_INDEX, 0, &index);
    const s = std.mem.span(@as([*:0]const u8, @ptrCast(file)));
    if (s.len >= buf.len) return null;
    @memcpy(buf[0..s.len], s);
    buf[s.len] = 0;
    return .{ buf[0..s.len :0], index };
}

fn isIcon(cp: u21) bool {
    return (cp >= 0xE000 and cp <= 0xF8FF) or cp >= 0xF0000;
}

pub const Text = struct {
    gpa: std.mem.Allocator,
    lib: c.FT_Library,
    faces: [2]Face,
    tex: c.GLuint,
    scale: f32 = 1,
    pen_x: u16 = 1,
    pen_y: u16 = 1,
    row_h: u16 = 0,
    glyphs: std.AutoHashMap(u64, Glyph),

    pub fn init(gpa: std.mem.Allocator) !Text {
        var lib: c.FT_Library = null;
        if (c.FT_Init_FreeType(&lib) != 0) return error.FreeType;
        var icons: c.FT_Face = null;
        if (c.FT_New_Memory_Face(lib, assets.font.ptr, @intCast(assets.font.len), 0, &icons) != 0) return error.FreeType;
        var text: c.FT_Face = icons;
        var buf: [4096]u8 = undefined;
        if (systemFont(&buf)) |found| {
            var face: c.FT_Face = null;
            if (c.FT_New_Face(lib, found[0].ptr, found[1], &face) == 0) text = face;
        }
        return .{
            .gpa = gpa,
            .lib = lib,
            .faces = .{ .{ .face = text }, .{ .face = icons } },
            .tex = gl.texture(atlas_size, atlas_size, c.GL_R8, c.GL_RED, null),
            .glyphs = std.AutoHashMap(u64, Glyph).init(gpa),
        };
    }

    pub fn deinit(self: *Text) void {
        self.glyphs.deinit();
        if (self.faces[0].face != self.faces[1].face) _ = c.FT_Done_Face(self.faces[0].face);
        _ = c.FT_Done_Face(self.faces[1].face);
        _ = c.FT_Done_FreeType(self.lib);
    }

    pub fn setScale(self: *Text, scale: f32) void {
        if (scale == self.scale) return;
        self.scale = scale;
        self.reset();
    }

    fn reset(self: *Text) void {
        self.glyphs.clearRetainingCapacity();
        self.pen_x = 1;
        self.pen_y = 1;
        self.row_h = 0;
        const zero = self.gpa.alloc(u8, atlas_size * atlas_size) catch return;
        defer self.gpa.free(zero);
        @memset(zero, 0);
        c.glBindTexture(c.GL_TEXTURE_2D, self.tex);
        c.glPixelStorei(c.GL_UNPACK_ALIGNMENT, 1);
        c.glTexSubImage2D(c.GL_TEXTURE_2D, 0, 0, 0, atlas_size, atlas_size, c.GL_RED, c.GL_UNSIGNED_BYTE, zero.ptr);
    }

    fn get(self: *Text, cp: u21, size: f32) ?Glyph {
        const px: u32 = @intFromFloat(@round(size * self.scale));
        var which: u1 = if (isIcon(cp)) 1 else 0;
        if (which == 0 and c.FT_Get_Char_Index(self.faces[0].face, cp) == 0) which = 1;
        const key = (@as(u64, which) << 63) | (@as(u64, px) << 32) | cp;
        if (self.glyphs.get(key)) |g| return g;
        const f = &self.faces[which];
        if (f.px != px) {
            _ = c.FT_Set_Pixel_Sizes(f.face, 0, px);
            f.px = px;
        }
        if (c.FT_Load_Char(f.face, cp, c.FT_LOAD_RENDER | c.FT_LOAD_TARGET_LIGHT) != 0) return null;
        const slot = f.face.*.glyph;
        const bmp = slot.*.bitmap;
        const w: u16 = @intCast(bmp.width);
        const h: u16 = @intCast(bmp.rows);
        if (self.pen_x + w + 1 >= atlas_size) {
            self.pen_x = 1;
            self.pen_y += self.row_h + 1;
            self.row_h = 0;
        }
        if (self.pen_y + h + 1 >= atlas_size) {
            self.reset();
            return self.get(cp, size);
        }
        const g: Glyph = .{
            .x = self.pen_x,
            .y = self.pen_y,
            .w = w,
            .h = h,
            .left = @intCast(slot.*.bitmap_left),
            .top = @intCast(slot.*.bitmap_top),
            .advance = @as(f32, @floatFromInt(slot.*.advance.x)) / 64.0,
        };
        if (w > 0 and h > 0) {
            c.glBindTexture(c.GL_TEXTURE_2D, self.tex);
            c.glPixelStorei(c.GL_UNPACK_ALIGNMENT, 1);
            c.glPixelStorei(c.GL_UNPACK_ROW_LENGTH, bmp.pitch);
            c.glTexSubImage2D(c.GL_TEXTURE_2D, 0, g.x, g.y, w, h, c.GL_RED, c.GL_UNSIGNED_BYTE, bmp.buffer);
            c.glPixelStorei(c.GL_UNPACK_ROW_LENGTH, 0);
        }
        self.pen_x += w + 1;
        self.row_h = @max(self.row_h, h);
        self.glyphs.put(key, g) catch {};
        return g;
    }

    fn digitCell(self: *Text, size: f32) f32 {
        var w: f32 = 0;
        for ("0123456789") |d| if (self.get(d, size)) |g| {
            w = @max(w, g.advance);
        };
        return w;
    }

    fn advance(cp: u21, g: Glyph, cell: f32) f32 {
        return if (cell > 0 and cp >= '0' and cp <= '9') cell else g.advance;
    }

    pub fn measure(self: *Text, s: []const u8, size: f32, tabular: bool) f32 {
        const cell = if (tabular) self.digitCell(size) else 0;
        var total: f32 = 0;
        var it = std.unicode.Utf8Iterator{ .bytes = s, .i = 0 };
        while (it.nextCodepoint()) |cp| {
            if (self.get(cp, size)) |g| total += advance(cp, g, cell);
        }
        return total / self.scale;
    }

    pub fn width(self: *Text, s: []const u8, size: f32) f32 {
        return self.measure(s, size, false);
    }

    pub fn capHeight(self: *Text, size: f32) f32 {
        const g = self.get('H', size) orelse return size * 0.7;
        return @as(f32, @floatFromInt(g.top)) / self.scale;
    }

    fn quad(self: *Text, r: *gl.Renderer, g: Glyph, x: f32, baseline: f32, col: gl.Color) void {
        if (g.w == 0) return;
        const s = self.scale;
        const px = @round(x * s) + @as(f32, @floatFromInt(g.left));
        const py = @round(baseline * s) - @as(f32, @floatFromInt(g.top));
        const a: f32 = atlas_size;
        r.glyph(self.tex, .{
            .x = px / s,
            .y = py / s,
            .w = @as(f32, @floatFromInt(g.w)) / s,
            .h = @as(f32, @floatFromInt(g.h)) / s,
        }, .{
            @as(f32, @floatFromInt(g.x)) / a,
            @as(f32, @floatFromInt(g.y)) / a,
            @as(f32, @floatFromInt(g.x + g.w)) / a,
            @as(f32, @floatFromInt(g.y + g.h)) / a,
        }, col);
    }

    pub fn draw(self: *Text, r: *gl.Renderer, s: []const u8, x: f32, baseline: f32, size: f32, col: gl.Color, tabular: bool) void {
        const cell = if (tabular) self.digitCell(size) else 0;
        var pen = x * self.scale;
        var it = std.unicode.Utf8Iterator{ .bytes = s, .i = 0 };
        while (it.nextCodepoint()) |cp| {
            const g = self.get(cp, size) orelse continue;
            const adv = advance(cp, g, cell);
            self.quad(r, g, (pen + (adv - g.advance) / 2) / self.scale, baseline, col);
            pen += adv;
        }
    }

    pub fn drawCentered(self: *Text, r: *gl.Renderer, s: []const u8, box: gl.Rect, size: f32, col: gl.Color) void {
        const w = self.width(s, size);
        self.draw(r, s, box.cx() - w / 2, box.cy() + self.capHeight(size) / 2, size, col, false);
    }

    pub fn drawFit(self: *Text, r: *gl.Renderer, s: []const u8, box: gl.Rect, size: f32, col: gl.Color, center: bool) void {
        const base = box.cy() + self.capHeight(size) / 2;
        const full = self.width(s, size);
        if (full <= box.w) {
            self.draw(r, s, if (center) box.cx() - full / 2 else box.x, base, size, col, false);
            return;
        }
        const dots = "…";
        const room = box.w - self.width(dots, size);
        var used: f32 = 0;
        var end: usize = 0;
        var it = std.unicode.Utf8Iterator{ .bytes = s, .i = 0 };
        while (it.nextCodepoint()) |cp| {
            const g = self.get(cp, size) orelse continue;
            if (used + g.advance / self.scale > room) break;
            used += g.advance / self.scale;
            end = it.i;
        }
        self.draw(r, s[0..end], box.x, base, size, col, false);
        self.draw(r, dots, box.x + used, base, size, col, false);
    }

    pub fn icon(self: *Text, r: *gl.Renderer, cp: u21, box: gl.Rect, size: f32, col: gl.Color) void {
        const g = self.get(cp, size) orelse return;
        if (g.w == 0) return;
        const s = self.scale;
        const gw = @as(f32, @floatFromInt(g.w)) / s;
        const gh = @as(f32, @floatFromInt(g.h)) / s;
        const x = @round((box.cx() - gw / 2) * s) / s;
        const y = @round((box.cy() - gh / 2) * s) / s;
        const baseline = y + @as(f32, @floatFromInt(g.top)) / s;
        self.quad(r, g, x - @as(f32, @floatFromInt(g.left)) / s, baseline, col);
    }
};

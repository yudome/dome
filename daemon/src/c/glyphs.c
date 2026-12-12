#include "glyphs.h"

#include <ft2build.h>
#include FT_FREETYPE_H
#include <GLES3/gl3.h>
#include <stdlib.h>
#include <string.h>

#define GY_SLOTS 4096

struct gy_atlas {
	FT_Library lib;
	FT_Face face;
	int pen_x;
	int pen_y;
	int row_h;
	int used;
	int dirty;
	unsigned tex;
	gy_glyph glyphs[GY_SLOTS];
	uint8_t pixels[GY_ATLAS_SIZE * GY_ATLAS_SIZE];
};

static gy_glyph *lookup(gy_atlas *a, uint32_t cp) {
	unsigned i = (cp * 2654435761u) & (GY_SLOTS - 1);
	for (int n = 0; n < GY_SLOTS; n++, i = (i + 1) & (GY_SLOTS - 1)) {
		gy_glyph *g = &a->glyphs[i];
		if (!g->cp || g->cp == cp) return g;
	}
	return NULL;
}

static const gy_glyph *raster(gy_atlas *a, uint32_t cp) {
	if (!cp || a->used >= GY_SLOTS - 1) return NULL;
	gy_glyph *g = lookup(a, cp);
	if (!g) return NULL;
	if (g->cp) return g;
	if (FT_Get_Char_Index(a->face, cp) == 0) return NULL;
	if (FT_Load_Char(a->face, cp, FT_LOAD_RENDER) != 0) return NULL;
	FT_GlyphSlot slot = a->face->glyph;
	FT_Bitmap *b = &slot->bitmap;
	int w = 0, h = 0, x = 0, y = 0;
	if (b->pixel_mode == FT_PIXEL_MODE_GRAY && b->width && b->rows) {
		w = (int)b->width;
		h = (int)b->rows;
		if (a->pen_x + w + 1 > GY_ATLAS_SIZE) {
			a->pen_x = 0;
			a->pen_y += a->row_h + 1;
			a->row_h = 0;
		}
		if (a->pen_y + h + 1 > GY_ATLAS_SIZE) return NULL;
		x = a->pen_x;
		y = a->pen_y;
		for (int row = 0; row < h; row++)
			memcpy(a->pixels + (size_t)(y + row) * GY_ATLAS_SIZE + x, b->buffer + (size_t)row * b->pitch, (size_t)w);
		a->pen_x += w + 1;
		if (h > a->row_h) a->row_h = h;
		a->dirty = 1;
	}
	g->cp = cp;
	g->advance = slot->advance.x / 64.0f;
	g->bearing_x = slot->bitmap_left;
	g->bearing_y = slot->bitmap_top;
	g->uv_x = x;
	g->uv_y = y;
	g->uv_w = w;
	g->uv_h = h;
	a->used++;
	return g;
}

gy_atlas *gy_load(const char *path, int pixel_size) {
	if (!path || !*path || pixel_size <= 0) return NULL;
	gy_atlas *a = calloc(1, sizeof *a);
	if (!a) return NULL;
	if (FT_Init_FreeType(&a->lib) != 0) {
		free(a);
		return NULL;
	}
	if (FT_New_Face(a->lib, path, 0, &a->face) != 0 || FT_Set_Pixel_Sizes(a->face, 0, pixel_size) != 0) {
		if (a->face) FT_Done_Face(a->face);
		FT_Done_FreeType(a->lib);
		free(a);
		return NULL;
	}
	for (uint32_t cp = 32; cp < 127; cp++) raster(a, cp);
	for (uint32_t cp = 160; cp < 256; cp++) raster(a, cp);
	return a;
}

void gy_free(gy_atlas *a) {
	if (!a) return;
	FT_Done_Face(a->face);
	FT_Done_FreeType(a->lib);
	free(a);
}

const gy_glyph *gy_char(gy_atlas *a, uint32_t cp) {
	return a ? raster(a, cp) : NULL;
}

uint32_t gy_utf8(const char **s) {
	const unsigned char *p = (const unsigned char *)*s;
	uint32_t c = p[0];
	int n;
	if (c < 0x80) {
		*s = (const char *)p + 1;
		return c;
	}
	if ((c & 0xe0) == 0xc0) {
		c &= 0x1f;
		n = 1;
	} else if ((c & 0xf0) == 0xe0) {
		c &= 0x0f;
		n = 2;
	} else if ((c & 0xf8) == 0xf0) {
		c &= 0x07;
		n = 3;
	} else {
		*s = (const char *)p + 1;
		return 0xfffd;
	}
	for (int i = 1; i <= n; i++) {
		if ((p[i] & 0xc0) != 0x80) {
			*s = (const char *)p + i;
			return 0xfffd;
		}
		c = (c << 6) | (p[i] & 0x3f);
	}
	*s = (const char *)p + n + 1;
	return c;
}

unsigned gy_upload(gy_atlas *a) {
	if (!a) return 0;
	if (a->tex && !a->dirty) return a->tex;
	if (!a->tex) glGenTextures(1, &a->tex);
	glBindTexture(GL_TEXTURE_2D, a->tex);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
	glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
	glTexImage2D(GL_TEXTURE_2D, 0, GL_R8, GY_ATLAS_SIZE, GY_ATLAS_SIZE, 0, GL_RED, GL_UNSIGNED_BYTE, a->pixels);
	a->dirty = 0;
	return a->tex;
}

#pragma once

#include <stdint.h>

#define GY_ATLAS_SIZE 1024

typedef struct {
	uint32_t cp;
	float advance;
	float bearing_x;
	float bearing_y;
	int uv_x;
	int uv_y;
	int uv_w;
	int uv_h;
} gy_glyph;

typedef struct gy_atlas gy_atlas;

gy_atlas *gy_load(const char *path, int pixel_size);
void gy_free(gy_atlas *a);

const gy_glyph *gy_char(gy_atlas *a, uint32_t cp);
uint32_t gy_utf8(const char **s);

unsigned gy_upload(gy_atlas *a);

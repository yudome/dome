#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct {
	uint8_t r, g, b;
} shot_ink;

typedef struct {
	const char *name;
	int logical_w, logical_h, scale120;
} shot_output;

typedef struct {
	const char *identifier;
	const char *title;
	const char *app_id;
	int output;
	int x, y, w, h;
} shot_window;

typedef struct {
	const shot_output *outputs;
	int n_outputs;
	const shot_window *windows;
	int n_windows;
	int window_mode;
	int font_px;
	const char *font_path;
	shot_ink dim, edge, label, text;
	int dim_alpha;
	int timeout_ms;
} shot_request;

typedef struct {
	uint8_t *px;
	size_t len;
	int w, h;
	int cancelled;
	int window;
	char output[64];
} shot_result;

typedef struct {
	int x, y, w, h;
} shot_rect;

int shot_select(const shot_request *req, shot_result *out, char *err, int errlen);
void shot_free(shot_result *r);

void shot_scale_rect(int x, int y, int w, int h, int scale120, shot_rect *out);
int shot_rect_at(const shot_rect *rects, int n, int x, int y);
int shot_crop_rgba(const uint8_t *bgra, int sw, int sh, shot_rect r, uint8_t *dst);

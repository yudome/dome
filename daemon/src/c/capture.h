#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct {
	uint8_t *px;
	size_t len;
	int w;
	int h;
	int transform;
	uint64_t mark;
} cap_image;

int cap_output(const char *name, int paint_cursors, int timeout_ms, cap_image *out, char *err, int errlen);
int cap_toplevel(const char *identifier, const char *title, const char *app_id, uint64_t since, int wait_ms, int timeout_ms, cap_image *out, char *err, int errlen);
typedef struct cap_live cap_live;

enum { CAP_NOTHING = 0, CAP_PICTURE = 1, CAP_RESIZED = 2, CAP_ENDED = -1 };

cap_live *cap_live_open(const char *name, char *err, int errlen);
const char *cap_live_name(const cap_live *live);
int cap_live_next(cap_live *live, int timeout_ms, cap_image *out);
void cap_live_close(cap_live *live);
void cap_free(cap_image *img);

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
void cap_free(cap_image *img);

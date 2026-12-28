#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct encoder encoder;

struct enc_wish {
	int in_w, in_h;
	int w, h;
	int fps;
	int64_t bitrate;
	int h264;
	int sharp;
};

encoder *enc_open(const struct enc_wish *wish);
const char *enc_name(encoder *e);
int enc_picture(encoder *e, const uint8_t *px, int64_t at, int key, const uint8_t **out, size_t *len, int *is_key);
void enc_bitrate(encoder *e, int64_t bitrate);
void enc_close(encoder *e);

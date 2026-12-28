#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct loud loud;

loud *loud_open(int bitrate);
int loud_next(loud *l, int wait_ms, const uint8_t **bytes, size_t *len, int64_t *at);
int loud_encode(loud *l, const float *samples, const uint8_t **bytes, size_t *len);
loud *loud_quiet(int bitrate);
void loud_close(loud *l);

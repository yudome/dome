#pragma once

#include <stdint.h>
#include <stdio.h>
#include <time.h>

static inline int64_t now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static inline int fail(char *err, int len, const char *msg)
{
	if (err && len > 0) snprintf(err, len, "%s", msg);
	return -1;
}

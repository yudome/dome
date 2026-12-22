#pragma once

#include <stdint.h>

enum vinput_kind { VINPUT_MOVE, VINPUT_BY, VINPUT_DOWN, VINPUT_UP, VINPUT_SCROLL, VINPUT_PRESS, VINPUT_RELEASE, VINPUT_TEXT, VINPUT_WAIT };

struct vinput_op {
	int32_t kind;
	int32_t value;
	double x;
	double y;
	const char *text;
};

struct vinput_area {
	double x;
	double y;
	double w;
	double h;
};

typedef int (*vinput_guard)(void *ctx, int op);

int vinput_run(const struct vinput_op *ops, int count, struct vinput_area area, vinput_guard guard, void *ctx);

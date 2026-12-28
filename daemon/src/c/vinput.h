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

struct vinput;

struct vinput *vinput_open(int *why);
int vinput_key(struct vinput *v, uint32_t code, int down);
int vinput_button(struct vinput *v, uint32_t button, int down);
int vinput_point(struct vinput *v, double x, double y, struct vinput_area area);
int vinput_wheel(struct vinput *v, double x, double y);
int vinput_release(struct vinput *v);
void vinput_close(struct vinput *v);

int vinput_run(const struct vinput_op *ops, int count, struct vinput_area area, vinput_guard guard, void *ctx);

#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum vpointer_kind {
	VPOINTER_MOVE = 0,
	VPOINTER_DOWN = 1,
	VPOINTER_UP = 2,
	VPOINTER_SCROLL = 3,
	VPOINTER_WAIT = 4,
};

struct vpointer_op {
	int32_t kind;
	int32_t x;
	int32_t y;
	int32_t value;
};

int vpointer_run(const struct vpointer_op *ops, int count, uint32_t width, uint32_t height);

#ifdef __cplusplus
}
#endif

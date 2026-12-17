#ifndef LUPA_FEEDBACK_H
#define LUPA_FEEDBACK_H

#include <stddef.h>
#include <stdint.h>

#define LUPA_SOCK_MAGIC 0x6c757061u
#define LUPA_SOCK_VERSION 1u

#define LUPA_FB_ACK 1u
#define LUPA_FB_ERROR 2u
#define LUPA_FB_PHYS_MOVE 3u
#define LUPA_FB_PHYS_BUTTON 4u
#define LUPA_FB_PHYS_AXIS 5u
#define LUPA_FB_PHYS_KEY 6u
#define LUPA_FB_PHYS_FOCUS 7u
#define LUPA_FB_USER_TOUCHED 8u
#define LUPA_FB_CONTROL 9u
#define LUPA_FB_FALLBACK 10u
#define LUPA_FB_CAPTURE_META 11u

#define LUPA_HELLO_FLAG_CAPTURE 1u

#define LUPA_CAPTURE_SCALE_DEFAULT 0.5f
#define LUPA_THUMBNAIL_MS_DEFAULT 5000
#define LUPA_DOUBLE_ESC_MS_DEFAULT 400
#define LUPA_TILE_SIZE 128u
#define LUPA_CAPTURE_POOL_SLOT_BYTES (LUPA_TILE_SIZE * LUPA_TILE_SIZE * 4u)

#define LUPA_ERR_BAD_KIND 1u
#define LUPA_ERR_BAD_AGENT 2u
#define LUPA_ERR_BAD_WINDOW 3u
#define LUPA_ERR_OUT_OF_RANGE 4u
#define LUPA_ERR_BAD_TEXT 5u
#define LUPA_ERR_BAD_FLAGS 6u
#define LUPA_ERR_UNMAPPABLE 7u
#define LUPA_ERR_NO_FOCUS 8u

#define LUPA_CTRL_STOP 1u
#define LUPA_CTRL_KILL 2u

#define LUPA_FALLBACK_NO_POINTER 1u
#define LUPA_FALLBACK_NO_KEYBOARD 2u

typedef struct lupa_hello {
	uint32_t magic;
	uint16_t version;
	uint16_t agent;
	uint16_t color;
	uint16_t reserved;
} lupa_hello;

typedef struct lupa_hello_ack {
	uint32_t magic;
	uint16_t version;
	uint16_t agent;
	uint32_t ok;
} lupa_hello_ack;

typedef struct lupa_feedback {
	uint32_t kind;
	uint16_t agent;
	uint16_t flags;
	uint64_t window;
	uint64_t timestamp_ns;
	uint64_t op_timestamp_ns;
	float x;
	float y;
	uint32_t code;
	uint32_t reserved;
	uint8_t payload[16];
} lupa_feedback;

#ifdef __cplusplus
#define LUPA_FB_STATIC_ASSERT(cond, msg) static_assert(cond, msg)
#else
#define LUPA_FB_STATIC_ASSERT(cond, msg) _Static_assert(cond, msg)
#endif

LUPA_FB_STATIC_ASSERT(sizeof(lupa_hello) == 12, "lupa_hello size");
LUPA_FB_STATIC_ASSERT(sizeof(lupa_hello_ack) == 12, "lupa_hello_ack size");
LUPA_FB_STATIC_ASSERT(sizeof(lupa_feedback) == 64, "lupa_feedback size");
LUPA_FB_STATIC_ASSERT(offsetof(lupa_feedback, timestamp_ns) == 16, "timestamp offset");
LUPA_FB_STATIC_ASSERT(offsetof(lupa_feedback, op_timestamp_ns) == 24, "op_timestamp offset");
LUPA_FB_STATIC_ASSERT(offsetof(lupa_feedback, x) == 32, "x offset");
LUPA_FB_STATIC_ASSERT(offsetof(lupa_feedback, code) == 40, "code offset");
LUPA_FB_STATIC_ASSERT(offsetof(lupa_feedback, payload) == 48, "payload offset");

#endif

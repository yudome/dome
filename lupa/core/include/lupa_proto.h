#ifndef LUPA_PROTO_H
#define LUPA_PROTO_H

#include <stddef.h>
#include <stdint.h>

#define LUPA_OP_MOVE 1u
#define LUPA_OP_BUTTON_DOWN 2u
#define LUPA_OP_BUTTON_UP 3u
#define LUPA_OP_SCROLL 4u
#define LUPA_OP_KEY_DOWN 5u
#define LUPA_OP_KEY_UP 6u
#define LUPA_OP_TEXT 7u
#define LUPA_OP_WAIT 8u
#define LUPA_OP_BARRIER 9u
#define LUPA_OP_CAPTURE 10u

#define LUPA_CAPTURE_FULL 1u
#define LUPA_CAPTURE_THUMBNAIL 2u

#define LUPA_MEDIA_KIND_VIDEO 1u
#define LUPA_MEDIA_KIND_AUDIO 2u
#define LUPA_MEDIA_KIND_SCREEN_TILE 3u
#define LUPA_MEDIA_FLAG_THUMBNAIL 1u
#define LUPA_MEDIA_FLAG_FULL 2u
#define LUPA_MEDIA_FLAG_LAST 4u
#define LUPA_MEDIA_FORMAT_VIDEO_RGBA8 1u
#define LUPA_MEDIA_FORMAT_AUDIO_F32 2u

#define LUPA_POOL_MAGIC 0x6c7570612d706f6full
#define LUPA_POOL_VERSION 1u
#define LUPA_POOL_MAX_SLOTS 64u
#define LUPA_POOL_HEADER_SIZE 64u
#define LUPA_POOL_RELEASED_OFFSET 64u
#define LUPA_POOL_DATA_OFFSET 4096u

typedef struct lupa_input_op {
	uint32_t kind;
	uint16_t agent;
	uint16_t flags;
	uint64_t window;
	uint64_t timestamp_ns;
	float x;
	float y;
	uint32_t code;
	uint32_t reserved;
	uint8_t payload[24];
} lupa_input_op;

typedef struct lupa_media_desc {
	uint32_t kind;
	uint32_t stream_id;
	uint64_t pts_ns;
	uint32_t width;
	uint32_t height;
	uint32_t stride;
	uint32_t format;
	uint32_t channels;
	uint32_t sample_rate;
	uint32_t slot;
	uint32_t byte_len;
	uint32_t frames;
	uint32_t flags;
	uint64_t seq;
} lupa_media_desc;

static inline uint32_t lupa_media_tile_x(const lupa_media_desc *desc) {
	return desc->channels;
}

static inline uint32_t lupa_media_tile_y(const lupa_media_desc *desc) {
	return desc->sample_rate;
}

static inline void lupa_media_set_tile(lupa_media_desc *desc, uint32_t x, uint32_t y) {
	desc->channels = x;
	desc->sample_rate = y;
}

typedef struct lupa_pool_header {
	uint64_t magic;
	uint32_t version;
	uint32_t slot_count;
	uint32_t slot_bytes;
	uint32_t data_offset;
	uint64_t drops;
	uint32_t reserved[8];
} lupa_pool_header;

#ifdef __cplusplus
#define LUPA_STATIC_ASSERT(cond, msg) static_assert(cond, msg)
#else
#define LUPA_STATIC_ASSERT(cond, msg) _Static_assert(cond, msg)
#endif

LUPA_STATIC_ASSERT(sizeof(lupa_input_op) == 64, "lupa_input_op size");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, kind) == 0, "kind offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, agent) == 4, "agent offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, flags) == 6, "flags offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, window) == 8, "window offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, timestamp_ns) == 16, "timestamp_ns offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, x) == 24, "x offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, y) == 28, "y offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, code) == 32, "code offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, reserved) == 36, "reserved offset");
LUPA_STATIC_ASSERT(offsetof(lupa_input_op, payload) == 40, "payload offset");

LUPA_STATIC_ASSERT(sizeof(lupa_media_desc) == 64, "lupa_media_desc size");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, kind) == 0, "media kind offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, stream_id) == 4, "media stream_id offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, pts_ns) == 8, "media pts_ns offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, width) == 16, "media width offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, height) == 20, "media height offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, stride) == 24, "media stride offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, format) == 28, "media format offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, channels) == 32, "media channels offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, sample_rate) == 36, "media sample_rate offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, slot) == 40, "media slot offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, byte_len) == 44, "media byte_len offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, frames) == 48, "media frames offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, flags) == 52, "media flags offset");
LUPA_STATIC_ASSERT(offsetof(lupa_media_desc, seq) == 56, "media seq offset");

LUPA_STATIC_ASSERT(sizeof(lupa_pool_header) == 64, "pool header size");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, magic) == 0, "pool magic offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, version) == 8, "pool version offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, slot_count) == 12, "pool slot_count offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, slot_bytes) == 16, "pool slot_bytes offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, data_offset) == 20, "pool data_offset offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, drops) == 24, "pool drops offset");
LUPA_STATIC_ASSERT(offsetof(lupa_pool_header, reserved) == 32, "pool reserved offset");
LUPA_STATIC_ASSERT(LUPA_POOL_RELEASED_OFFSET + LUPA_POOL_MAX_SLOTS * 8u <= LUPA_POOL_DATA_OFFSET, "pool layout");

#endif

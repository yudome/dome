#define _GNU_SOURCE
#include "loud.h"

#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <libavcodec/avcodec.h>
#include <libavutil/channel_layout.h>
#include <libavutil/opt.h>
#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <spa/param/latency-utils.h>

#define RATE 48000
#define CHANNELS 2
#define PART 480
#define HELD 32

struct loud {
	struct pw_thread_loop *loop;
	struct pw_stream *stream;
	struct spa_hook listener;
	struct spa_latency_info late;
	pthread_mutex_t lock;
	pthread_cond_t some;
	float parts[HELD][PART * CHANNELS];
	int64_t at[HELD];
	int first, count, filled, broken;
	AVCodecContext *ctx;
	AVFrame *frame;
	AVPacket *pkt;
	int64_t pts;
};

static int64_t micros(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (int64_t)t.tv_sec * 1000000 + t.tv_nsec / 1000;
}

static void on_process(void *data) {
	loud *l = data;
	struct pw_buffer *b = pw_stream_dequeue_buffer(l->stream);
	if (!b) return;
	struct spa_data *d = &b->buffer->datas[0];
	if (d->data && d->chunk->size) {
		const float *in = SPA_PTROFF(d->data, d->chunk->offset, const float);
		int frames = (int)(d->chunk->size / (sizeof(float) * CHANNELS));
		int64_t heard = micros() + (int64_t)((l->late.min_quantum * (float)frames + (float)l->late.min_rate) * 1e6f / RATE) + l->late.min_ns / 1000;
		pthread_mutex_lock(&l->lock);
		for (int done = 0; done < frames;) {
			if (l->count == HELD) {
				l->first = (l->first + 1) % HELD;
				l->count--;
			}
			int slot = (l->first + l->count) % HELD;
			int take = frames - done < PART - l->filled ? frames - done : PART - l->filled;
			if (l->filled == 0) l->at[slot] = heard + (int64_t)done * 1000000 / RATE;
			memcpy(l->parts[slot] + l->filled * CHANNELS, in + done * CHANNELS, (size_t)take * CHANNELS * sizeof(float));
			l->filled += take;
			done += take;
			if (l->filled < PART) break;
			l->filled = 0;
			l->count++;
			pthread_cond_signal(&l->some);
		}
		pthread_mutex_unlock(&l->lock);
	}
	pw_stream_queue_buffer(l->stream, b);
}

static void on_state(void *data, enum pw_stream_state old, enum pw_stream_state now, const char *why) {
	(void)old;
	(void)why;
	loud *l = data;
	if (now != PW_STREAM_STATE_ERROR) return;
	pthread_mutex_lock(&l->lock);
	l->broken = 1;
	pthread_cond_signal(&l->some);
	pthread_mutex_unlock(&l->lock);
}

static void on_param(void *data, uint32_t id, const struct spa_pod *param) {
	loud *l = data;
	struct spa_latency_info late;
	if (id == SPA_PARAM_Latency && param && spa_latency_parse(param, &late) >= 0 && late.direction == SPA_DIRECTION_OUTPUT) l->late = late;
}

static const struct pw_stream_events events = {
	PW_VERSION_STREAM_EVENTS,
	.state_changed = on_state,
	.param_changed = on_param,
	.process = on_process,
};

loud *loud_quiet(int bitrate) {
	loud *l = calloc(1, sizeof *l);
	if (!l) return NULL;
	pthread_mutex_init(&l->lock, NULL);
	pthread_condattr_t steady;
	pthread_condattr_init(&steady);
	pthread_condattr_setclock(&steady, CLOCK_MONOTONIC);
	pthread_cond_init(&l->some, &steady);
	pthread_condattr_destroy(&steady);
	const AVCodec *codec = avcodec_find_encoder_by_name("libopus");
	l->ctx = codec ? avcodec_alloc_context3(codec) : NULL;
	l->frame = av_frame_alloc();
	l->pkt = av_packet_alloc();
	if (!l->ctx || !l->frame || !l->pkt) goto fail;
	l->ctx->sample_rate = RATE;
	l->ctx->sample_fmt = AV_SAMPLE_FMT_FLT;
	l->ctx->bit_rate = bitrate;
	av_channel_layout_default(&l->ctx->ch_layout, CHANNELS);
	av_opt_set(l->ctx->priv_data, "application", "lowdelay", 0);
	av_opt_set(l->ctx->priv_data, "frame_duration", "10", 0);
	if (avcodec_open2(l->ctx, codec, NULL) < 0 || l->ctx->frame_size != PART) goto fail;
	l->frame->nb_samples = PART;
	l->frame->format = AV_SAMPLE_FMT_FLT;
	l->frame->sample_rate = RATE;
	if (av_channel_layout_copy(&l->frame->ch_layout, &l->ctx->ch_layout) < 0 || av_frame_get_buffer(l->frame, 0) < 0) goto fail;
	return l;
fail:
	loud_close(l);
	return NULL;
}

loud *loud_open(int bitrate) {
	loud *l = loud_quiet(bitrate);
	if (!l) return NULL;
	pw_init(NULL, NULL);
	l->loop = pw_thread_loop_new("dome-sound", NULL);
	if (!l->loop) goto fail;
	struct pw_properties *props = pw_properties_new(PW_KEY_MEDIA_TYPE, "Audio", PW_KEY_MEDIA_CATEGORY, "Capture", PW_KEY_MEDIA_ROLE, "Screen", PW_KEY_STREAM_CAPTURE_SINK, "true", PW_KEY_NODE_LATENCY, "480/48000", PW_KEY_NODE_NAME, "dome-sound", NULL);
	l->stream = pw_stream_new_simple(pw_thread_loop_get_loop(l->loop), "dome-sound", props, &events, l);
	if (!l->stream) goto fail;
	uint8_t room[1024];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(room, sizeof room);
	const struct spa_pod *params[1] = { spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &SPA_AUDIO_INFO_RAW_INIT(.format = SPA_AUDIO_FORMAT_F32, .rate = RATE, .channels = CHANNELS, .position = { SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR })) };
	if (pw_stream_connect(l->stream, PW_DIRECTION_INPUT, PW_ID_ANY, PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS, params, 1) < 0) goto fail;
	if (pw_thread_loop_start(l->loop) < 0) goto fail;
	return l;
fail:
	loud_close(l);
	return NULL;
}

int loud_encode(loud *l, const float *samples, const uint8_t **bytes, size_t *len) {
	if (av_frame_make_writable(l->frame) < 0) return -1;
	memcpy(l->frame->data[0], samples, sizeof(float) * PART * CHANNELS);
	l->frame->pts = l->pts;
	l->pts += PART;
	if (avcodec_send_frame(l->ctx, l->frame) < 0) return -1;
	av_packet_unref(l->pkt);
	int got = avcodec_receive_packet(l->ctx, l->pkt);
	if (got == AVERROR(EAGAIN)) return 0;
	if (got < 0) return -1;
	*bytes = l->pkt->data;
	*len = (size_t)l->pkt->size;
	return 1;
}

int loud_next(loud *l, int wait_ms, const uint8_t **bytes, size_t *len, int64_t *at) {
	struct timespec until;
	clock_gettime(CLOCK_MONOTONIC, &until);
	until.tv_nsec += (long)(wait_ms % 1000) * 1000000;
	until.tv_sec += wait_ms / 1000 + until.tv_nsec / 1000000000;
	until.tv_nsec %= 1000000000;
	float part[PART * CHANNELS];
	pthread_mutex_lock(&l->lock);
	while (!l->count && !l->broken)
		if (pthread_cond_timedwait(&l->some, &l->lock, &until) == ETIMEDOUT) break;
	int state = l->broken ? -1 : l->count > 0;
	if (state > 0) {
		memcpy(part, l->parts[l->first], sizeof part);
		*at = l->at[l->first];
		l->first = (l->first + 1) % HELD;
		l->count--;
	}
	pthread_mutex_unlock(&l->lock);
	return state > 0 ? loud_encode(l, part, bytes, len) : state;
}

void loud_close(loud *l) {
	if (!l) return;
	if (l->loop) pw_thread_loop_stop(l->loop);
	if (l->stream) pw_stream_destroy(l->stream);
	if (l->loop) pw_thread_loop_destroy(l->loop);
	av_packet_free(&l->pkt);
	av_frame_free(&l->frame);
	avcodec_free_context(&l->ctx);
	pthread_cond_destroy(&l->some);
	pthread_mutex_destroy(&l->lock);
	free(l);
}

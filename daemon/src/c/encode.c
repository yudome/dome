#include "encode.h"

#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/opt.h>
#include <libswscale/swscale.h>

struct encoder {
	struct enc_wish wish;
	AVCodecContext *ctx;
	AVBufferRef *device;
	struct SwsContext *scale;
	AVFrame *in, *plain, *card;
	AVPacket *packet;
};

static const char *const hevc[] = { "hevc_nvenc", "hevc_vaapi", "libx265", NULL };
static const char *const h264[] = { "h264_nvenc", "h264_vaapi", "libx264", NULL };

static void rate(AVCodecContext *ctx, int64_t bitrate, int fps) {
	ctx->bit_rate = bitrate;
	ctx->rc_max_rate = bitrate;
	ctx->rc_buffer_size = (int)(bitrate / fps * 2);
}

static int start(encoder *e, const char *name) {
	const AVCodec *codec = avcodec_find_encoder_by_name(name);
	if (!codec) return -1;
	int nvenc = strstr(name, "nvenc") != NULL, vaapi = strstr(name, "vaapi") != NULL;
	AVCodecContext *ctx = e->ctx = avcodec_alloc_context3(codec);
	if (!ctx) return -1;
	ctx->width = e->wish.w;
	ctx->height = e->wish.h;
	ctx->time_base = (AVRational){ 1, 1000000 };
	ctx->framerate = (AVRational){ e->wish.fps, 1 };
	ctx->gop_size = nvenc ? -1 : 1 << 20;
	ctx->max_b_frames = 0;
	ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
	ctx->pix_fmt = nvenc ? AV_PIX_FMT_BGR0 : vaapi ? AV_PIX_FMT_VAAPI : AV_PIX_FMT_YUV420P;
	ctx->color_range = AVCOL_RANGE_MPEG;
	ctx->colorspace = AVCOL_SPC_BT709;
	ctx->color_primaries = AVCOL_PRI_BT709;
	ctx->color_trc = AVCOL_TRC_BT709;
	rate(ctx, e->wish.bitrate, e->wish.fps);

	if (nvenc) {
		av_opt_set(ctx->priv_data, "preset", e->wish.sharp ? "p4" : "p2", 0);
		av_opt_set(ctx->priv_data, "tune", "ull", 0);
		av_opt_set(ctx->priv_data, "rc", "vbr", 0);
		av_opt_set_int(ctx->priv_data, "delay", 0, 0);
		av_opt_set_int(ctx->priv_data, "zerolatency", 1, 0);
		av_opt_set_int(ctx->priv_data, "forced-idr", 1, 0);
	} else if (!vaapi) {
		av_opt_set(ctx->priv_data, "preset", "ultrafast", 0);
		av_opt_set(ctx->priv_data, "tune", "zerolatency", 0);
		av_opt_set_int(ctx->priv_data, "forced-idr", 1, 0);
		if (!strcmp(name, "libx265")) av_opt_set(ctx->priv_data, "x265-params", "log-level=none", 0);
	} else {
		if (av_hwdevice_ctx_create(&e->device, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) < 0) return -1;
		AVBufferRef *pool = av_hwframe_ctx_alloc(e->device);
		if (!pool) return -1;
		AVHWFramesContext *frames = (AVHWFramesContext *)pool->data;
		frames->format = AV_PIX_FMT_VAAPI;
		frames->sw_format = AV_PIX_FMT_NV12;
		frames->width = e->wish.w;
		frames->height = e->wish.h;
		frames->initial_pool_size = 4;
		int ready = av_hwframe_ctx_init(pool);
		ctx->hw_frames_ctx = ready < 0 ? NULL : av_buffer_ref(pool);
		av_buffer_unref(&pool);
		if (!ctx->hw_frames_ctx) return -1;
		av_opt_set_int(ctx->priv_data, "async_depth", 1, 0);
	}
	if (avcodec_open2(ctx, codec, NULL) < 0) return -1;

	enum AVPixelFormat plain = nvenc ? AV_PIX_FMT_BGR0 : vaapi ? AV_PIX_FMT_NV12 : AV_PIX_FMT_YUV420P;
	if (nvenc && e->wish.w == e->wish.in_w && e->wish.h == e->wish.in_h) return 0;
	e->scale = sws_alloc_context();
	if (!e->scale) return -1;
	e->scale->threads = 4;
	e->scale->flags = SWS_BILINEAR;
	e->plain->format = plain;
	e->plain->width = e->wish.w;
	e->plain->height = e->wish.h;
	if (!nvenc) {
		e->plain->colorspace = AVCOL_SPC_BT709;
		e->plain->color_range = AVCOL_RANGE_MPEG;
	}
	return av_frame_get_buffer(e->plain, 0) < 0 ? -1 : 0;
}

static void stop(encoder *e) {
	avcodec_free_context(&e->ctx);
	av_buffer_unref(&e->device);
	sws_free_context(&e->scale);
	av_frame_unref(e->plain);
}

encoder *enc_open(const struct enc_wish *wish) {
	encoder *e = calloc(1, sizeof *e);
	if (!e) return NULL;
	av_log_set_level(AV_LOG_FATAL);
	e->wish = *wish;
	e->in = av_frame_alloc();
	e->plain = av_frame_alloc();
	e->card = av_frame_alloc();
	e->packet = av_packet_alloc();
	if (e->in && e->plain && e->card && e->packet)
		for (const char *const *name = wish->h264 ? h264 : hevc; *name; name++) {
			if (start(e, *name) == 0) return e;
			stop(e);
		}
	enc_close(e);
	return NULL;
}

const char *enc_name(encoder *e) { return e->ctx->codec->name; }

int enc_picture(encoder *e, const uint8_t *px, int64_t at, int key, const uint8_t **out, size_t *len, int *is_key) {
	AVFrame *send = e->in;
	av_frame_unref(e->in);
	e->in->format = AV_PIX_FMT_BGR0;
	e->in->width = e->wish.in_w;
	e->in->height = e->wish.in_h;
	e->in->data[0] = (uint8_t *)px;
	e->in->linesize[0] = e->wish.in_w * 4;
	if (e->scale) {
		if (av_frame_make_writable(e->plain) < 0 || sws_scale_frame(e->scale, e->plain, e->in) < 0) return -1;
		send = e->plain;
	}
	if (e->ctx->hw_frames_ctx) {
		av_frame_unref(e->card);
		if (av_hwframe_get_buffer(e->ctx->hw_frames_ctx, e->card, 0) < 0 || av_hwframe_transfer_data(e->card, e->plain, 0) < 0) return -1;
		send = e->card;
	}
	send->pts = at;
	send->pict_type = key ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
	av_packet_unref(e->packet);
	if (avcodec_send_frame(e->ctx, send) < 0) return -1;
	int got = avcodec_receive_packet(e->ctx, e->packet);
	if (got == AVERROR(EAGAIN)) return 0;
	if (got < 0) return -1;
	*out = e->packet->data;
	*len = (size_t)e->packet->size;
	*is_key = (e->packet->flags & AV_PKT_FLAG_KEY) != 0;
	return 1;
}

void enc_bitrate(encoder *e, int64_t bitrate) {
	e->wish.bitrate = bitrate;
	rate(e->ctx, bitrate, e->wish.fps);
}

void enc_close(encoder *e) {
	if (!e) return;
	stop(e);
	av_frame_free(&e->in);
	av_frame_free(&e->plain);
	av_frame_free(&e->card);
	av_packet_free(&e->packet);
	free(e);
}

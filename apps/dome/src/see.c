#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>

typedef struct see {
	AVCodecContext *ctx;
	AVPacket *packet;
	AVFrame *frame;
	AVFrame *plain;
	struct SwsContext *scaler;
	enum AVPixelFormat card;
} see;

static enum AVPixelFormat pick(AVCodecContext *ctx, const enum AVPixelFormat *all) {
	const see *s = ctx->opaque;
	enum AVPixelFormat soft = AV_PIX_FMT_NONE;
	for (; *all != AV_PIX_FMT_NONE; all++) {
		if (*all == s->card) return *all;
		const AVPixFmtDescriptor *d = av_pix_fmt_desc_get(*all);
		if (soft == AV_PIX_FMT_NONE && !(d->flags & AV_PIX_FMT_FLAG_HWACCEL)) soft = *all;
	}
	return soft;
}

void see_close(see *s) {
	if (!s) return;
	avcodec_free_context(&s->ctx);
	av_packet_free(&s->packet);
	av_frame_free(&s->frame);
	av_frame_free(&s->plain);
	sws_freeContext(s->scaler);
	free(s);
}

see *see_open(int h264, int soft) {
	static const struct { enum AVHWDeviceType kind; enum AVPixelFormat format; } cards[] = { { AV_HWDEVICE_TYPE_CUDA, AV_PIX_FMT_CUDA }, { AV_HWDEVICE_TYPE_VAAPI, AV_PIX_FMT_VAAPI } };
	const AVCodec *codec = NULL;
	const char *name = h264 ? "h264" : "hevc";
	codec = avcodec_find_decoder_by_name(name);
	see *s = calloc(1, sizeof *s);
	if (!codec || !s) { free(s); return NULL; }
	s->card = AV_PIX_FMT_NONE;
	s->ctx = avcodec_alloc_context3(codec);
	s->packet = av_packet_alloc();
	s->frame = av_frame_alloc();
	s->plain = av_frame_alloc();
	if (!s->ctx || !s->packet || !s->frame || !s->plain) goto bad;
	s->ctx->opaque = s;
	s->ctx->get_format = pick;
	s->ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
	s->ctx->thread_type = FF_THREAD_SLICE;
	s->ctx->thread_count = 4;
	for (size_t i = 0; !soft && i < sizeof cards / sizeof *cards; i++) {
		if (av_hwdevice_ctx_create(&s->ctx->hw_device_ctx, cards[i].kind, NULL, NULL, 0) < 0) continue;
		s->card = cards[i].format;
		break;
	}
	if (avcodec_open2(s->ctx, codec, NULL) < 0) goto bad;
	return s;
bad:
	see_close(s);
	return NULL;
}

int see_show(see *s, const uint8_t *bytes, int len, int *wide, int *high) {
	av_packet_unref(s->packet);
	if (av_new_packet(s->packet, len) < 0) return -1;
	memcpy(s->packet->data, bytes, len);
	if (avcodec_send_packet(s->ctx, s->packet) < 0) return -1;
	int got = 0;
	for (;;) {
		int r = avcodec_receive_frame(s->ctx, s->plain);
		if (r == AVERROR(EAGAIN) || r == AVERROR_EOF) break;
		if (r < 0) return -1;
		av_frame_unref(s->frame);
		av_frame_move_ref(s->frame, s->plain);
		got = 1;
	}
	if (!got) return 0;
	if (s->frame->hw_frames_ctx) {
		if (av_hwframe_transfer_data(s->plain, s->frame, 0) < 0) return -1;
		s->plain->width = s->frame->width;
		s->plain->height = s->frame->height;
		av_frame_unref(s->frame);
		av_frame_move_ref(s->frame, s->plain);
	}
	*wide = s->frame->width & ~1;
	*high = s->frame->height & ~1;
	return *wide > 0 && *high > 0 ? 1 : -1;
}

int see_take(see *s, uint8_t *light, uint8_t *tint, int wide, int high) {
	const AVFrame *f = s->frame;
	if (f->format == AV_PIX_FMT_NV12) {
		for (int y = 0; y < high; y++) memcpy(light + (size_t)y * wide, f->data[0] + (ptrdiff_t)y * f->linesize[0], wide);
		for (int y = 0; y < high / 2; y++) memcpy(tint + (size_t)y * wide, f->data[1] + (ptrdiff_t)y * f->linesize[1], wide);
		return 0;
	}
	s->scaler = sws_getCachedContext(s->scaler, wide, high, f->format, wide, high, AV_PIX_FMT_NV12, SWS_POINT, NULL, NULL, NULL);
	if (!s->scaler) return -1;
	uint8_t *planes[4] = { light, tint };
	int strides[4] = { wide, wide };
	return sws_scale(s->scaler, (const uint8_t *const *)f->data, f->linesize, 0, high, planes, strides) == high ? 0 : -1;
}

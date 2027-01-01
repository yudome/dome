#define _GNU_SOURCE
#include "video.h"

#include <stdlib.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>

struct vdec {
	AVFormatContext *fmt;
	AVCodecContext *ctx;
	AVStream *st;
	int stream;
	AVBufferRef *hw;
	AVPacket *pkt;
	AVFrame *frame;
	int eof;
	double fps;
	double start;
};

static enum AVPixelFormat pick_hw(AVCodecContext *ctx, const enum AVPixelFormat *fmts) {
	(void)ctx;
	for (const enum AVPixelFormat *p = fmts; *p != AV_PIX_FMT_NONE; p++)
		if (*p == AV_PIX_FMT_VAAPI) return *p;
	return fmts[0];
}

vdec *vd_open(const char *path, int hw) {
	vdec *vd = calloc(1, sizeof *vd);
	if (!vd) return NULL;
	av_log_set_level(AV_LOG_FATAL);
	if (avformat_open_input(&vd->fmt, path, NULL, NULL) != 0) goto fail;
	if (avformat_find_stream_info(vd->fmt, NULL) < 0) goto fail;
	const AVCodec *codec = NULL;
	vd->stream = av_find_best_stream(vd->fmt, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
	if (vd->stream < 0 || !codec) goto fail;
	vd->st = vd->fmt->streams[vd->stream];
	vd->ctx = avcodec_alloc_context3(codec);
	if (!vd->ctx || avcodec_parameters_to_context(vd->ctx, vd->st->codecpar) < 0) goto fail;
	if (hw && av_hwdevice_ctx_create(&vd->hw, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) == 0) {
		vd->ctx->hw_device_ctx = av_buffer_ref(vd->hw);
		vd->ctx->get_format = pick_hw;
	}
	vd->ctx->thread_count = 0;
	if (avcodec_open2(vd->ctx, codec, NULL) < 0) goto fail;
	vd->pkt = av_packet_alloc();
	vd->frame = av_frame_alloc();
	if (!vd->pkt || !vd->frame) goto fail;
	vd->start = vd->st->start_time != AV_NOPTS_VALUE ? vd->st->start_time * av_q2d(vd->st->time_base) : 0;
	AVRational rate = vd->st->avg_frame_rate.num ? vd->st->avg_frame_rate : vd->st->r_frame_rate;
	vd->fps = rate.num && rate.den ? av_q2d(rate) : 30;
	return vd;
fail:
	vd_close(vd);
	return NULL;
}

void vd_close(vdec *vd) {
	if (!vd) return;
	av_frame_free(&vd->frame);
	av_packet_free(&vd->pkt);
	avcodec_free_context(&vd->ctx);
	av_buffer_unref(&vd->hw);
	avformat_close_input(&vd->fmt);
	free(vd);
}

double vd_fps(vdec *vd) { return vd->fps; }

int vd_next(vdec *vd, AVFrame **out, double *pts) {
	for (;;) {
		av_frame_unref(vd->frame);
		int r = avcodec_receive_frame(vd->ctx, vd->frame);
		if (r == 0) {
			int64_t ts = vd->frame->best_effort_timestamp;
			*pts = ts == AV_NOPTS_VALUE ? 0 : ts * av_q2d(vd->st->time_base) - vd->start;
			*out = vd->frame;
			return 0;
		}
		if (r == AVERROR_EOF) return 1;
		if (r != AVERROR(EAGAIN)) return -1;
		if (vd->eof) return 1;
		r = av_read_frame(vd->fmt, vd->pkt);
		if (r < 0) {
			vd->eof = 1;
			avcodec_send_packet(vd->ctx, NULL);
			continue;
		}
		if (vd->pkt->stream_index == vd->stream) avcodec_send_packet(vd->ctx, vd->pkt);
		av_packet_unref(vd->pkt);
	}
}

int vd_seek(vdec *vd, double seconds) {
	int64_t ts = (int64_t)((seconds + vd->start) / av_q2d(vd->st->time_base));
	if (av_seek_frame(vd->fmt, vd->stream, ts, AVSEEK_FLAG_BACKWARD) < 0) {
		if (avformat_seek_file(vd->fmt, vd->stream, INT64_MIN, ts, ts, 0) < 0) return -1;
	}
	avcodec_flush_buffers(vd->ctx);
	vd->eof = 0;
	return 0;
}

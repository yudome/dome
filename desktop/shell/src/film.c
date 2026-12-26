#include "video.h"

#include <stdint.h>

#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixfmt.h>
#include <libswscale/swscale.h>

AVFrame *film_frame(vdec *film, double *at, int *end) {
	AVFrame *frame = NULL;
	*end = vd_next(film, &frame, at);
	return *end ? NULL : frame;
}

void film_size(const AVFrame *frame, int *wide, int *high) {
	*wide = frame->width;
	*high = frame->height;
}

int film_paint(AVFrame *frame, uint8_t *rgba, int wide, int high) {
	AVFrame *own = av_frame_alloc();
	if (!own) return -1;
	AVFrame *from = frame;
	int done = -1;
	if (frame->format == AV_PIX_FMT_VAAPI) {
		if (av_hwframe_transfer_data(own, frame, 0) < 0) goto out;
		from = own;
	}
	struct SwsContext *scaler = sws_getContext(from->width, from->height, from->format, wide, high, AV_PIX_FMT_RGB0, SWS_BILINEAR, NULL, NULL, NULL);
	if (!scaler) goto out;
	uint8_t *planes[4] = { rgba };
	int strides[4] = { wide * 4 };
	sws_scale(scaler, (const uint8_t *const *)from->data, from->linesize, 0, from->height, planes, strides);
	sws_freeContext(scaler);
	done = 0;
out:
	av_frame_free(&own);
	return done;
}

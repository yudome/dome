#define _GNU_SOURCE
#include "imgdecode.h"
#include "video.h"

#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <math.h>
#include <emmintrin.h>

#include <turbojpeg.h>
#include <webp/decode.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libswscale/swscale.h>

#define MAX_DIM 16384

void wr_image_free(wr_image *img) {
	free(img->px);
	img->px = NULL;
	img->w = img->h = 0;
}

int wr_jpeg_scale(int w, int h, int want_w, int want_h) {
	int best = 1;
	for (int d = 2; d <= 8; d *= 2) {
		int sw = (w + d - 1) / d;
		int sh = (h + d - 1) / d;
		if (sw >= want_w && sh >= want_h) best = d;
	}
	return best;
}

static int sane(int w, int h) {
	return w > 0 && h > 0 && w <= MAX_DIM && h <= MAX_DIM;
}

static int jpeg_fit_scale(int w, int h, int box) {
	double s = fmin(1.0, (double)box / (w > h ? w : h));
	int tw = w * s < 1 ? 1 : (int)(w * s + 0.5);
	int th = h * s < 1 ? 1 : (int)(h * s + 0.5);
	int best = 1;
	for (int d = 2; d <= 8; d *= 2) {
		if ((w + d - 1) / d >= tw && (h + d - 1) / d >= th) best = d;
	}
	return best;
}

static int decode_jpeg(const uint8_t *data, size_t len, int want_w, int want_h, int fit, wr_image *out) {
	tjhandle tj = tj3Init(TJINIT_DECOMPRESS);
	if (!tj) return -1;
	int rc = -1;
	if (tj3DecompressHeader(tj, data, len) != 0) goto done;
	int w = tj3Get(tj, TJPARAM_JPEGWIDTH);
	int h = tj3Get(tj, TJPARAM_JPEGHEIGHT);
	if (w <= 0 || h <= 0) goto done;
	int d = want_w > 0 ? (fit ? jpeg_fit_scale(w, h, want_w) : wr_jpeg_scale(w, h, want_w, want_h)) : 1;
	tjscalingfactor sf = { 1, d };
	if (tj3SetScalingFactor(tj, sf) != 0) goto done;
	int sw = TJSCALED(w, sf);
	int sh = TJSCALED(h, sf);
	if (!sane(sw, sh)) goto done;
	uint8_t *px = malloc((size_t)sw * sh * 4);
	if (!px) goto done;
	if (tj3Decompress8(tj, data, len, px, sw * 4, TJPF_RGBA) != 0) {
		free(px);
		goto done;
	}
	out->px = px;
	out->w = sw;
	out->h = sh;
	rc = 0;
done:
	tj3Destroy(tj);
	return rc;
}

extern int dome_png_decode(const uint8_t *data, size_t len, uint8_t **px, int *w, int *h);

static int decode_png(const uint8_t *data, size_t len, wr_image *out) {
	uint8_t *px = NULL;
	int w = 0, h = 0;
	if (dome_png_decode(data, len, &px, &w, &h) != 0) return -1;
	out->px = px;
	out->w = w;
	out->h = h;
	return 0;
}

static int decode_webp(const uint8_t *data, size_t len, wr_image *out) {
	int w = 0, h = 0;
	if (!WebPGetInfo(data, len, &w, &h) || !sane(w, h)) return -1;
	uint8_t *px = malloc((size_t)w * h * 4);
	if (!px) return -1;
	if (!WebPDecodeRGBAInto(data, len, px, (size_t)w * h * 4, w * 4)) {
		free(px);
		return -1;
	}
	out->px = px;
	out->w = w;
	out->h = h;
	return 0;
}

static int frame_to_rgba(AVFrame *frame, wr_image *out) {
	if (!sane(frame->width, frame->height)) return -1;
	struct SwsContext *sws = sws_getContext(frame->width, frame->height, frame->format, frame->width, frame->height, AV_PIX_FMT_RGBA, SWS_BILINEAR, NULL, NULL, NULL);
	if (!sws) return -1;
	uint8_t *px = malloc((size_t)frame->width * frame->height * 4);
	if (!px) {
		sws_freeContext(sws);
		return -1;
	}
	uint8_t *dst[4] = { px, NULL, NULL, NULL };
	int stride[4] = { frame->width * 4, 0, 0, 0 };
	sws_scale(sws, (const uint8_t *const *)frame->data, frame->linesize, 0, frame->height, dst, stride);
	sws_freeContext(sws);
	out->px = px;
	out->w = frame->width;
	out->h = frame->height;
	return 0;
}

int wr_decode_at(const char *path, double seconds, wr_image *out) {
	out->px = NULL;
	out->w = out->h = 0;
	vdec *vd = vd_open(path, 0);
	if (!vd) return -1;
	int rc = -1;
	if (seconds <= 0 || vd_seek(vd, seconds) == 0) {
		AVFrame *frame;
		double pts;
		while (vd_next(vd, &frame, &pts) == 0) {
			int64_t ts = frame->best_effort_timestamp;
			if (seconds > 0 && ts != AV_NOPTS_VALUE && pts + 1e-6 < seconds) continue;
			rc = frame_to_rgba(frame, out);
			break;
		}
	}
	vd_close(vd);
	return rc;
}

int wr_is_video(const char *path) {
	const char *dot = strrchr(path, '.');
	if (!dot) return 0;
	return !strcasecmp(dot, ".mp4") || !strcasecmp(dot, ".webm") || !strcasecmp(dot, ".mkv") || !strcasecmp(dot, ".mov");
}

static int decode_file(const char *path, int want_w, int want_h, int fit, wr_image *out) {
	out->px = NULL;
	out->w = out->h = 0;
	if (wr_is_video(path)) return wr_decode_at(path, 0, out);
	int fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0) return -1;
	struct stat st;
	if (fstat(fd, &st) != 0 || st.st_size < 12) {
		close(fd);
		return -1;
	}
	size_t len = (size_t)st.st_size;
	uint8_t *data = mmap(NULL, len, PROT_READ, MAP_PRIVATE, fd, 0);
	close(fd);
	if (data == MAP_FAILED) return -1;
	int rc;
	if (data[0] == 0xff && data[1] == 0xd8)
		rc = decode_jpeg(data, len, want_w, want_h, fit, out);
	else if (!memcmp(data, "\x89PNG", 4))
		rc = decode_png(data, len, out);
	else if (!memcmp(data, "RIFF", 4) && !memcmp(data + 8, "WEBP", 4))
		rc = decode_webp(data, len, out);
	else
		rc = 1;
	munmap(data, len);
	if (rc == 1) rc = wr_decode_at(path, 0, out);
	return rc;
}

int wr_decode(const char *path, int want_w, int want_h, wr_image *out) {
	return decode_file(path, want_w, want_h, 0, out);
}

int wr_cover_scale(const wr_image *img, int w, int h, uint8_t *dst) {
	if (w <= 0 || h <= 0 || !img->px) return -1;
	double s = fmax((double)w / img->w, (double)h / img->h);
	int cw = (int)fmin(img->w, w / s + 0.5);
	int ch = (int)fmin(img->h, h / s + 0.5);
	if (cw < 1) cw = 1;
	if (ch < 1) ch = 1;
	const uint8_t *src[4] = { img->px + ((size_t)((img->h - ch) / 2) * img->w + (img->w - cw) / 2) * 4, NULL, NULL, NULL };
	int sstride[4] = { img->w * 4, 0, 0, 0 };
	uint8_t *dsts[4] = { dst, NULL, NULL, NULL };
	int dstride[4] = { w * 4, 0, 0, 0 };
	struct SwsContext *sws = sws_getContext(cw, ch, AV_PIX_FMT_RGBA, w, h, AV_PIX_FMT_RGBA, SWS_AREA, NULL, NULL, NULL);
	int rc = sws && sws_scale(sws, src, sstride, 0, ch, dsts, dstride) == h ? 0 : -1;
	sws_freeContext(sws);
	return rc;
}

int wr_tile(const char *path, int w, int h, uint8_t *dst) {
	if (w <= 0 || h <= 0) return -1;
	wr_image img;
	if (wr_decode(path, w, h, &img) != 0) return -1;
	int rc = wr_cover_scale(&img, w, h, dst);
	wr_image_free(&img);
	return rc;
}

typedef struct {
	uint32_t *off;
	int *start;
	uint16_t *weights;
} Axis;

static void axis_free(Axis *axis) {
	free(axis->off);
	free(axis->start);
	free(axis->weights);
}

static int axis_build(Axis *axis, int s, int d) {
	axis->off = malloc((size_t)(d + 1) * sizeof(uint32_t));
	axis->start = malloc((size_t)d * sizeof(int));
	axis->weights = malloc((size_t)(s + d + 2) * sizeof(uint16_t));
	if (!axis->off || !axis->start || !axis->weights) {
		axis_free(axis);
		return -1;
	}
	uint32_t pos = 0;
	for (int i = 0; i < d; i++) {
		long lo = (long)i * s;
		long hi = (long)(i + 1) * s;
		int j0 = (int)(lo / d);
		int j1 = (int)((hi - 1) / d);
		axis->start[i] = j0;
		axis->off[i] = pos;
		int sum = 0;
		for (int j = j0; j <= j1; j++) {
			long plo = (long)j * d;
			long phi = (long)(j + 1) * d;
			long ovlo = lo > plo ? lo : plo;
			long ovhi = hi < phi ? hi : phi;
			int w = (int)(((ovhi - ovlo) * 256) / s);
			if (j == j1) w = 256 - sum;
			if (w < 0) w = 0;
			if (w > 256) w = 256;
			axis->weights[pos++] = (uint16_t)w;
			sum += w;
		}
	}
	axis->off[d] = pos;
	return 0;
}

static inline __m128i load_rgba16(const uint8_t *p) {
	uint32_t v;
	memcpy(&v, p, 4);
	return _mm_unpacklo_epi8(_mm_cvtsi32_si128((int)v), _mm_setzero_si128());
}

static void halve_rgba(const uint8_t *src, int sw, int sh, uint8_t *dst) {
	int dw = sw / 2;
	int dh = sh / 2;
	if (dw <= 0 || dh <= 0) return;
	const __m128i zero = _mm_setzero_si128();
	const __m128i two = _mm_set1_epi16(2);
	const int pairs = dw / 2;
	for (int y = 0; y < dh; y++) {
		const uint8_t *r0 = src + (size_t)(2 * y) * sw * 4;
		const uint8_t *r1 = r0 + (size_t)sw * 4;
		uint8_t *out = dst + (size_t)y * dw * 4;
		for (int p = 0; p < pairs; p++) {
			__m128i a = _mm_loadu_si128((const __m128i *)(r0 + (size_t)p * 16));
			__m128i b = _mm_loadu_si128((const __m128i *)(r1 + (size_t)p * 16));
			__m128i alo = _mm_unpacklo_epi8(a, zero);
			__m128i ahi = _mm_unpackhi_epi8(a, zero);
			__m128i blo = _mm_unpacklo_epi8(b, zero);
			__m128i bhi = _mm_unpackhi_epi8(b, zero);
			__m128i ah0 = _mm_add_epi16(alo, _mm_srli_si128(alo, 8));
			__m128i ah1 = _mm_add_epi16(ahi, _mm_srli_si128(ahi, 8));
			__m128i bh0 = _mm_add_epi16(blo, _mm_srli_si128(blo, 8));
			__m128i bh1 = _mm_add_epi16(bhi, _mm_srli_si128(bhi, 8));
			__m128i sums = _mm_add_epi16(_mm_unpacklo_epi64(ah0, ah1), _mm_unpacklo_epi64(bh0, bh1));
			sums = _mm_srli_epi16(_mm_add_epi16(sums, two), 2);
			_mm_storel_epi64((__m128i *)(out + (size_t)p * 8), _mm_packus_epi16(sums, sums));
		}
		if (dw & 1) {
			const uint8_t *a = r0 + (size_t)pairs * 16;
			const uint8_t *b = r1 + (size_t)pairs * 16;
			uint8_t *o = out + (size_t)(dw - 1) * 4;
			for (int c = 0; c < 4; c++) o[c] = (uint8_t)((a[c] + a[4 + c] + b[c] + b[4 + c] + 2) >> 2);
		}
	}
}

static int box_rgba(const uint8_t *src, int sw, int sh, int dw, int dh, uint8_t *dst) {
	Axis hx = { 0 }, vy = { 0 };
	if (axis_build(&hx, sw, dw) != 0) return -1;
	if (axis_build(&vy, sh, dh) != 0) {
		axis_free(&hx);
		return -1;
	}
	__m128i *acc = malloc((size_t)dw * sizeof(__m128i));
	uint8_t *hbuf = malloc((size_t)dw * 4);
	if (!acc || !hbuf) {
		free(acc);
		free(hbuf);
		axis_free(&hx);
		axis_free(&vy);
		return -1;
	}
	const __m128i zero = _mm_setzero_si128();
	const __m128i round = _mm_set1_epi16(128);
	int cached = -1;
	for (int j = 0; j < dh; j++) {
		for (int x = 0; x < dw; x++) acc[x] = zero;
		uint32_t off = vy.off[j];
		uint32_t end = vy.off[j + 1];
		int sy0 = vy.start[j];
		int k = 0;
		for (uint32_t t = off; t < end; t++, k++) {
			int sy = sy0 + k;
			if (sy != cached) {
				const uint8_t *row = src + (size_t)sy * sw * 4;
				for (int x = 0; x < dw; x++) {
					const uint8_t *p = row + (size_t)hx.start[x] * 4;
					uint32_t o0 = hx.off[x];
					uint32_t o1 = hx.off[x + 1];
					const uint16_t *wp = hx.weights + o0;
					__m128i sum = zero;
					for (uint32_t u = 0; u < o1 - o0; u++) {
						sum = _mm_add_epi16(sum, _mm_mullo_epi16(load_rgba16(p), _mm_set1_epi16((short)wp[u])));
						p += 4;
					}
					sum = _mm_srli_epi16(_mm_add_epi16(sum, round), 8);
					uint32_t px = (uint32_t)_mm_cvtsi128_si32(_mm_packus_epi16(sum, sum));
					memcpy(hbuf + (size_t)x * 4, &px, 4);
				}
				cached = sy;
			}
			__m128i wv = _mm_set1_epi16((short)vy.weights[t]);
			for (int x = 0; x < dw; x++)
				acc[x] = _mm_add_epi16(acc[x], _mm_mullo_epi16(load_rgba16(hbuf + (size_t)x * 4), wv));
		}
		uint8_t *out = dst + (size_t)j * dw * 4;
		for (int x = 0; x < dw; x++) {
			__m128i sum = _mm_srli_epi16(_mm_add_epi16(acc[x], round), 8);
			uint32_t px = (uint32_t)_mm_cvtsi128_si32(_mm_packus_epi16(sum, sum));
			memcpy(out + (size_t)x * 4, &px, 4);
		}
	}
	free(acc);
	free(hbuf);
	axis_free(&hx);
	axis_free(&vy);
	return 0;
}

static int save_fit(const wr_image *img, int px, int quality, const char *dest) {
	double s = fmin(1.0, fmin((double)px / img->w, (double)px / img->h));
	int w = img->w * s < 1 ? 1 : (int)(img->w * s + 0.5);
	int h = img->h * s < 1 ? 1 : (int)(img->h * s + 0.5);
	const uint8_t *pixels = img->px;
	uint8_t *work = NULL;
	uint8_t *small = NULL;
	int rc = -1;
	int cw = img->w;
	int ch = img->h;
	while (cw >= 2 * w && ch >= 2 * h) {
		int nw = cw / 2;
		int nh = ch / 2;
		uint8_t *next = malloc((size_t)nw * nh * 4);
		if (!next) goto done;
		halve_rgba(pixels, cw, ch, next);
		free(work);
		work = next;
		pixels = work;
		cw = nw;
		ch = nh;
	}
	if (cw != w || ch != h) {
		small = malloc((size_t)w * h * 4);
		if (!small || box_rgba(pixels, cw, ch, w, h, small) != 0) goto done;
		pixels = small;
	}
	{
		tjhandle tj = tj3Init(TJINIT_COMPRESS);
		unsigned char *jpeg = NULL;
		size_t size = 0;
		if (tj && tj3Set(tj, TJPARAM_QUALITY, quality) == 0 && tj3Set(tj, TJPARAM_SUBSAMP, TJSAMP_420) == 0 &&
		    tj3Compress8(tj, (unsigned char *)pixels, w, w * 4, h, TJPF_RGBA, &jpeg, &size) == 0) {
			char part[4200];
			snprintf(part, sizeof part, "%s.part", dest);
			FILE *f = fopen(part, "wb");
			if (f) {
				int ok = fwrite(jpeg, 1, size, f) == size;
				ok = fclose(f) == 0 && ok;
				if (ok && rename(part, dest) == 0) rc = 0;
				else unlink(part);
			}
		}
		tj3Free(jpeg);
		tj3Destroy(tj);
	}
done:
	free(work);
	free(small);
	return rc;
}

int wr_thumb(const char *path, double seconds, int px, int quality, const char *dest) {
	wr_image img;
	int rc = wr_is_video(path) ? wr_decode_at(path, seconds, &img) : decode_file(path, px, px, 1, &img);
	if (rc != 0) return -1;
	rc = save_fit(&img, px, quality, dest);
	wr_image_free(&img);
	return rc;
}

int wr_thumbs(const char *path, double seconds, int small_px, int large_px, int quality, const char *small_dest, const char *large_dest) {
	if (small_px <= 0 || large_px <= 0 || quality <= 0 || !small_dest || !large_dest) return -1;
	int want = small_px > large_px ? small_px : large_px;
	wr_image img;
	int rc = wr_is_video(path) ? wr_decode_at(path, seconds, &img) : decode_file(path, want, want, 1, &img);
	if (rc != 0) return -1;
	int small = save_fit(&img, small_px, quality, small_dest);
	int large = save_fit(&img, large_px, quality, large_dest);
	wr_image_free(&img);
	return small == 0 && large == 0 ? 0 : -1;
}

int wr_filmstrip(const char *path, int n, int px, const char *prefix, double *times, double *fps, double *duration) {
	AVFormatContext *fmt = NULL;
	AVCodecContext *ctx = NULL;
	AVPacket *pkt = NULL;
	AVFrame *frame = NULL;
	int count = 0;
	av_log_set_level(AV_LOG_FATAL);
	if (avformat_open_input(&fmt, path, NULL, NULL) != 0) return -1;
	if (avformat_find_stream_info(fmt, NULL) < 0) goto done;
	const AVCodec *codec = NULL;
	int index = av_find_best_stream(fmt, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
	if (index < 0 || !codec) goto done;
	AVStream *st = fmt->streams[index];
	ctx = avcodec_alloc_context3(codec);
	if (!ctx || avcodec_parameters_to_context(ctx, st->codecpar) < 0) goto done;
	ctx->skip_frame = AVDISCARD_NONKEY;
	ctx->thread_count = 1;
	if (avcodec_open2(ctx, codec, NULL) < 0) goto done;
	double start = st->start_time != AV_NOPTS_VALUE ? st->start_time * av_q2d(st->time_base) : 0;
	double dur = st->duration > 0 ? st->duration * av_q2d(st->time_base) : fmt->duration > 0 ? fmt->duration / (double)AV_TIME_BASE : 0;
	AVRational rate = st->avg_frame_rate.num ? st->avg_frame_rate : st->r_frame_rate;
	*fps = rate.num && rate.den ? av_q2d(rate) : 30;
	*duration = dur;
	pkt = av_packet_alloc();
	frame = av_frame_alloc();
	if (!pkt || !frame) goto done;
	for (int i = 0; i < n; i++) {
		double want = dur * i / n;
		av_seek_frame(fmt, index, (int64_t)((want + start) / av_q2d(st->time_base)), AVSEEK_FLAG_BACKWARD);
		avcodec_flush_buffers(ctx);
		int got = 0;
		while (!got && av_read_frame(fmt, pkt) >= 0) {
			if (pkt->stream_index == index && avcodec_send_packet(ctx, pkt) == 0 && avcodec_receive_frame(ctx, frame) == 0) got = 1;
			av_packet_unref(pkt);
		}
		if (!got && avcodec_send_packet(ctx, NULL) == 0 && avcodec_receive_frame(ctx, frame) == 0) got = 1;
		if (!got) continue;
		double t = frame->best_effort_timestamp * av_q2d(st->time_base) - start;
		if (count > 0 && fabs(t - times[count - 1]) < 1e-3) {
			av_frame_unref(frame);
			continue;
		}
		wr_image img;
		if (frame_to_rgba(frame, &img) == 0) {
			char dest[4200];
			snprintf(dest, sizeof dest, "%s%02d.jpg", prefix, count);
			if (save_fit(&img, px, 75, dest) == 0) times[count++] = t;
			wr_image_free(&img);
		}
		av_frame_unref(frame);
	}
done:
	av_frame_free(&frame);
	av_packet_free(&pkt);
	avcodec_free_context(&ctx);
	avformat_close_input(&fmt);
	return count;
}

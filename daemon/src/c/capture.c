#define _GNU_SOURCE
#include "capture.h"
#include "wl.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>

#include "ext-image-capture-source-v1-client-protocol.h"
#include "ext-image-copy-capture-v1-client-protocol.h"
#include "ext-foreign-toplevel-list-v1-client-protocol.h"

enum { CAP_MAX_OUTPUTS = 16, CAP_MAX_TOPLEVELS = 64, CAP_QUIET_MS = 50, CAP_DRAWING_MS = 400 };

struct cap;

struct output {
	struct wl_output *wl;
	char name[64];
};

struct thandle {
	struct ext_foreign_toplevel_handle_v1 *wl;
	char identifier[64];
	char title[256];
	char app_id[128];
	int done, closed;
};

struct cap {
	struct wl_display *dpy;
	struct wl_registry *reg;
	struct wl_shm *shm;
	struct ext_output_image_capture_source_manager_v1 *sources;
	struct ext_foreign_toplevel_image_capture_source_manager_v1 *toplevel_sources;
	struct ext_foreign_toplevel_list_v1 *toplevel_list;
	struct ext_image_copy_capture_manager_v1 *copier;
	struct output outs[CAP_MAX_OUTPUTS];
	struct thandle handles[CAP_MAX_TOPLEVELS];
	int n_outs, n_handles;
	int want_toplevel;
	int paint_cursors;
	int width, height;
	uint32_t format;
	int have_size, have_format, done, stopped;
};

struct frame {
	int ready, failed;
	uint32_t transform;
};

static int fail(char *err, int len, const char *msg) {
	if (err && len > 0) snprintf(err, len, "%s", msg);
	return -1;
}

static int64_t now_ms(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void out_geometry(void *data, struct wl_output *wl, int32_t x, int32_t y, int32_t pw, int32_t ph, int32_t sp, const char *make, const char *model, int32_t transform) {
	(void)data; (void)wl; (void)x; (void)y; (void)pw; (void)ph; (void)sp; (void)make; (void)model; (void)transform;
}

static void out_mode(void *data, struct wl_output *wl, uint32_t flags, int32_t width, int32_t height, int32_t refresh) {
	(void)data; (void)wl; (void)flags; (void)width; (void)height; (void)refresh;
}

static void out_done(void *data, struct wl_output *wl) {
	(void)data; (void)wl;
}

static void out_scale(void *data, struct wl_output *wl, int32_t scale) {
	(void)data; (void)wl; (void)scale;
}

static void out_name(void *data, struct wl_output *wl, const char *name) {
	(void)wl;
	struct output *out = data;
	snprintf(out->name, sizeof out->name, "%s", name);
}

static void out_description(void *data, struct wl_output *wl, const char *description) {
	(void)data; (void)wl; (void)description;
}

static const struct wl_output_listener out_listener = { out_geometry, out_mode, out_done, out_scale, out_name, out_description };

static void handle_closed(void *data, struct ext_foreign_toplevel_handle_v1 *handle) {
	(void)handle;
	struct thandle *h = data;
	h->closed = 1;
}

static void handle_done(void *data, struct ext_foreign_toplevel_handle_v1 *handle) {
	(void)handle;
	struct thandle *h = data;
	h->done = 1;
}

static void handle_title(void *data, struct ext_foreign_toplevel_handle_v1 *handle, const char *title) {
	(void)handle;
	struct thandle *h = data;
	snprintf(h->title, sizeof h->title, "%s", title);
}

static void handle_app_id(void *data, struct ext_foreign_toplevel_handle_v1 *handle, const char *app_id) {
	(void)handle;
	struct thandle *h = data;
	snprintf(h->app_id, sizeof h->app_id, "%s", app_id);
}

static void handle_identifier(void *data, struct ext_foreign_toplevel_handle_v1 *handle, const char *identifier) {
	(void)handle;
	struct thandle *h = data;
	snprintf(h->identifier, sizeof h->identifier, "%s", identifier);
}

static const struct ext_foreign_toplevel_handle_v1_listener handle_listener = {
	.closed = handle_closed,
	.done = handle_done,
	.title = handle_title,
	.app_id = handle_app_id,
	.identifier = handle_identifier,
};

static void list_toplevel(void *data, struct ext_foreign_toplevel_list_v1 *list, struct ext_foreign_toplevel_handle_v1 *handle) {
	(void)list;
	struct cap *c = data;
	if (c->n_handles >= CAP_MAX_TOPLEVELS) {
		ext_foreign_toplevel_handle_v1_destroy(handle);
		return;
	}
	struct thandle *h = &c->handles[c->n_handles++];
	h->wl = handle;
	ext_foreign_toplevel_handle_v1_add_listener(handle, &handle_listener, h);
}

static void list_finished(void *data, struct ext_foreign_toplevel_list_v1 *list) {
	(void)list;
	(void)data;
}

static const struct ext_foreign_toplevel_list_v1_listener list_listener = {
	.toplevel = list_toplevel,
	.finished = list_finished,
};

static void reg_global(void *data, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t version) {
	struct cap *c = data;

	if (!strcmp(iface, wl_shm_interface.name)) {
		c->shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
	} else if (!strcmp(iface, ext_output_image_capture_source_manager_v1_interface.name)) {
		c->sources = wl_registry_bind(reg, name, &ext_output_image_capture_source_manager_v1_interface, 1);
	} else if (!strcmp(iface, ext_image_copy_capture_manager_v1_interface.name)) {
		c->copier = wl_registry_bind(reg, name, &ext_image_copy_capture_manager_v1_interface, 1);
	} else if (c->want_toplevel && !strcmp(iface, ext_foreign_toplevel_list_v1_interface.name)) {
		c->toplevel_list = wl_registry_bind(reg, name, &ext_foreign_toplevel_list_v1_interface, 1);
		ext_foreign_toplevel_list_v1_add_listener(c->toplevel_list, &list_listener, c);
	} else if (c->want_toplevel && !strcmp(iface, ext_foreign_toplevel_image_capture_source_manager_v1_interface.name)) {
		c->toplevel_sources = wl_registry_bind(reg, name, &ext_foreign_toplevel_image_capture_source_manager_v1_interface, 1);
	} else if (!strcmp(iface, wl_output_interface.name) && version >= 4 && c->n_outs < CAP_MAX_OUTPUTS) {
		struct output *out = &c->outs[c->n_outs];
		out->wl = wl_registry_bind(reg, name, &wl_output_interface, 4);
		if (!out->wl) return;
		wl_output_add_listener(out->wl, &out_listener, out);
		c->n_outs++;
	}
}

static void reg_remove(void *data, struct wl_registry *reg, uint32_t name) {
	(void)data; (void)reg; (void)name;
}

static const struct wl_registry_listener reg_listener = { reg_global, reg_remove };

static void sess_buffer_size(void *data, struct ext_image_copy_capture_session_v1 *session, uint32_t width, uint32_t height) {
	(void)session;
	struct cap *c = data;
	c->width = (int)width;
	c->height = (int)height;
	c->have_size = width > 0 && height > 0;
}

static void sess_shm_format(void *data, struct ext_image_copy_capture_session_v1 *session, uint32_t format) {
	(void)session;
	struct cap *c = data;

	if (format == WL_SHM_FORMAT_XRGB8888) {
		c->format = format;
		c->have_format = 1;
	} else if (format == WL_SHM_FORMAT_ARGB8888 && !c->have_format) {
		c->format = format;
		c->have_format = 1;
	}
}

static void sess_dmabuf_device(void *data, struct ext_image_copy_capture_session_v1 *session, struct wl_array *device) {
	(void)data; (void)session; (void)device;
}

static void sess_dmabuf_format(void *data, struct ext_image_copy_capture_session_v1 *session, uint32_t format, struct wl_array *modifiers) {
	(void)data; (void)session; (void)format; (void)modifiers;
}

static void sess_done(void *data, struct ext_image_copy_capture_session_v1 *session) {
	(void)session;
	struct cap *c = data;
	c->done = 1;
}

static void sess_stopped(void *data, struct ext_image_copy_capture_session_v1 *session) {
	(void)session;
	struct cap *c = data;
	c->stopped = 1;
}

static const struct ext_image_copy_capture_session_v1_listener sess_listener = {
	sess_buffer_size,
	sess_shm_format,
	sess_dmabuf_device,
	sess_dmabuf_format,
	sess_done,
	sess_stopped,
};

static void frame_transform(void *data, struct ext_image_copy_capture_frame_v1 *frame, uint32_t transform) {
	(void)frame;
	struct frame *f = data;
	f->transform = transform;
}

static void frame_damage(void *data, struct ext_image_copy_capture_frame_v1 *frame, int32_t x, int32_t y, int32_t width, int32_t height) {
	(void)data; (void)frame; (void)x; (void)y; (void)width; (void)height;
}

static void frame_presentation_time(void *data, struct ext_image_copy_capture_frame_v1 *frame, uint32_t sec_hi, uint32_t sec_lo, uint32_t nsec) {
	(void)data; (void)frame; (void)sec_hi; (void)sec_lo; (void)nsec;
}

static void frame_ready(void *data, struct ext_image_copy_capture_frame_v1 *frame) {
	(void)frame;
	struct frame *f = data;
	f->ready = 1;
}

static void frame_failed(void *data, struct ext_image_copy_capture_frame_v1 *frame, uint32_t reason) {
	(void)frame; (void)reason;
	struct frame *f = data;
	f->failed = 1;
}

static const struct ext_image_copy_capture_frame_v1_listener frame_listener = {
	frame_transform,
	frame_damage,
	frame_presentation_time,
	frame_ready,
	frame_failed,
};

static uint64_t mark_of(const uint8_t *px, size_t len) {
	uint64_t mark = 1469598103934665603ull;
	for (size_t i = 0; i + 8 <= len; i += 8) {
		uint64_t part;
		memcpy(&part, px + i, 8);
		mark = (mark ^ part) * 1099511628211ull;
	}
	return mark;
}

static struct ext_image_copy_capture_frame_v1 *ask_frame(struct ext_image_copy_capture_session_v1 *session, struct wl_buffer *buffer, struct frame *f) {
	struct ext_image_copy_capture_frame_v1 *frame = ext_image_copy_capture_session_v1_create_frame(session);
	*f = (struct frame){ 0 };
	ext_image_copy_capture_frame_v1_add_listener(frame, &frame_listener, f);
	ext_image_copy_capture_frame_v1_attach_buffer(frame, buffer);
	return frame;
}

static int64_t earlier(int64_t a, int64_t b) {
	return a < b ? a : b;
}

static int capture_source(struct cap *c, struct ext_image_capture_source_v1 *source, uint64_t since, int wait_ms, cap_image *out, char *err, int errlen, int timeout_ms) {
	struct frame f = { 0 };
	struct ext_image_copy_capture_session_v1 *session = NULL;
	struct ext_image_copy_capture_frame_v1 *frame = NULL;
	struct wl_buffer *buffer = NULL;
	uint8_t *data = NULL;
	size_t len = 0;
	int fd = -1;
	int rc = -1;

	c->have_size = c->have_format = c->done = c->stopped = 0;

	session = ext_image_copy_capture_manager_v1_create_session(c->copier, source, c->paint_cursors ? EXT_IMAGE_COPY_CAPTURE_MANAGER_V1_OPTIONS_PAINT_CURSORS : 0);
	ext_image_copy_capture_session_v1_add_listener(session, &sess_listener, c);

	if (wl_wait(c->dpy, &c->done, timeout_ms) < 0) {
		fail(err, errlen, "capture session did not start");
		goto done;
	}
	if (c->stopped) {
		fail(err, errlen, "capture session stopped");
		goto done;
	}
	if (!c->have_size) {
		fail(err, errlen, "capture source has no size");
		goto done;
	}
	if (!c->have_format) {
		fail(err, errlen, "capture source has no shm format");
		goto done;
	}

	len = (size_t)c->width * (size_t)c->height * 4;
	if (len > INT32_MAX) {
		fail(err, errlen, "capture source is too large");
		goto done;
	}

	fd = memfd_create("yudae-shot", MFD_CLOEXEC);
	if (fd < 0) {
		fail(err, errlen, "no shm memory");
		goto done;
	}
	if (ftruncate(fd, (off_t)len) < 0) {
		fail(err, errlen, "no shm memory");
		goto done;
	}
	data = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (data == MAP_FAILED) {
		data = NULL;
		fail(err, errlen, "no shm mapping");
		goto done;
	}

	struct wl_shm_pool *pool = wl_shm_create_pool(c->shm, fd, (int)len);
	buffer = wl_shm_pool_create_buffer(pool, 0, c->width, c->height, c->width * 4, c->format);
	wl_shm_pool_destroy(pool);
	if (!buffer) {
		fail(err, errlen, "no shm buffer");
		goto done;
	}

	frame = ask_frame(session, buffer, &f);
	ext_image_copy_capture_frame_v1_damage_buffer(frame, 0, 0, c->width, c->height);
	ext_image_copy_capture_frame_v1_capture(frame);

	int64_t end = now_ms() + timeout_ms;
	while (!f.ready && !f.failed) {
		int left = (int)(end - now_ms());
		if (left <= 0 || wl_pump(c->dpy, left) < 0) {
			fail(err, errlen, "capture timed out");
			goto done;
		}
	}
	if (!f.ready) {
		fail(err, errlen, "capture failed");
		goto done;
	}

	uint32_t transform = f.transform;
	uint64_t mark = mark_of(data, len);
	int64_t start = now_ms(), changed = mark != since ? start : 0, drawn = start;
	while (wait_ms > 0) {
		int64_t until = changed ? earlier(drawn + CAP_QUIET_MS, changed + CAP_DRAWING_MS) : start + wait_ms;
		ext_image_copy_capture_frame_v1_destroy(frame);
		frame = ask_frame(session, buffer, &f);
		ext_image_copy_capture_frame_v1_capture(frame);
		while (!f.ready && !f.failed) {
			int left = (int)(until - now_ms());
			if (left <= 0 || wl_pump(c->dpy, left) < 0) break;
		}
		if (!f.ready) break;
		uint64_t next = mark_of(data, len);
		if (next != mark) {
			mark = next;
			drawn = now_ms();
			if (!changed && mark != since) changed = drawn;
		}
		if (now_ms() >= until) break;
	}

	out->px = data;
	out->mark = mark;
	out->len = len;
	out->w = c->width;
	out->h = c->height;
	out->transform = (int)transform;
	data = NULL;
	rc = 0;

done:
	if (data) munmap(data, len);
	if (frame) ext_image_copy_capture_frame_v1_destroy(frame);
	if (buffer) wl_buffer_destroy(buffer);
	if (fd >= 0) close(fd);
	if (session) ext_image_copy_capture_session_v1_destroy(session);
	return rc;
}

static void cap_close(struct cap *c) {
	for (int i = 0; i < c->n_handles; i++)
		if (c->handles[i].wl) ext_foreign_toplevel_handle_v1_destroy(c->handles[i].wl);
	if (c->toplevel_list) ext_foreign_toplevel_list_v1_destroy(c->toplevel_list);
	if (c->toplevel_sources) ext_foreign_toplevel_image_capture_source_manager_v1_destroy(c->toplevel_sources);
	if (c->copier) ext_image_copy_capture_manager_v1_destroy(c->copier);
	if (c->sources) ext_output_image_capture_source_manager_v1_destroy(c->sources);
	if (c->shm) wl_shm_destroy(c->shm);
	for (int i = 0; i < c->n_outs; i++)
		if (c->outs[i].wl) wl_output_release(c->outs[i].wl);
	if (c->reg) wl_registry_destroy(c->reg);
	if (c->dpy) {
		wl_display_flush(c->dpy);
		wl_display_disconnect(c->dpy);
	}
}

static int cap_open(struct cap *c, int want_toplevel, int timeout_ms, char *err, int errlen) {
	c->want_toplevel = want_toplevel;
	c->dpy = wl_connect_any();
	if (!c->dpy) return fail(err, errlen, "no Wayland display");

	c->reg = wl_display_get_registry(c->dpy);
	if (!c->reg) return fail(err, errlen, "no registry");
	wl_registry_add_listener(c->reg, &reg_listener, c);

	if (wl_roundtrip(c->dpy, timeout_ms) < 0 || wl_roundtrip(c->dpy, timeout_ms) < 0) return fail(err, errlen, "compositor did not answer");

	return 0;
}

int cap_output(const char *name, int paint_cursors, int timeout_ms, cap_image *out, char *err, int errlen) {
	struct cap c = { 0 };
	struct ext_image_capture_source_v1 *source = NULL;
	struct output *found = NULL;
	int rc = -1;

	memset(out, 0, sizeof *out);
	if (err && errlen > 0) err[0] = 0;
	if (!name || !name[0]) return fail(err, errlen, "no output name");
	if (timeout_ms <= 0) timeout_ms = 5000;

	c.paint_cursors = paint_cursors != 0;
	if (cap_open(&c, 0, timeout_ms, err, errlen) != 0) goto done;
	if (!c.shm || !c.sources || !c.copier) {
		fail(err, errlen, "compositor lacks ext-image-copy-capture");
		goto done;
	}

	for (int i = 0; i < c.n_outs && !found; i++)
		if (!strcmp(c.outs[i].name, name)) found = &c.outs[i];
	if (!found) {
		fail(err, errlen, "output not found");
		goto done;
	}

	source = ext_output_image_capture_source_manager_v1_create_source(c.sources, found->wl);
	if (!source) {
		fail(err, errlen, "no capture source");
		goto done;
	}
	if (capture_source(&c, source, 0, 0, out, err, errlen, timeout_ms) != 0) goto done;
	rc = 0;

done:
	if (source) ext_image_capture_source_v1_destroy(source);
	cap_close(&c);
	return rc;
}

static int pending_handles(struct cap *c) {
	for (int i = 0; i < c->n_handles; i++)
		if (!c->handles[i].closed && !c->handles[i].done) return 1;
	return 0;
}

static int pick_toplevel(struct cap *c, const char *identifier, const char *title, const char *app_id) {
	if (identifier && identifier[0]) {
		for (int i = 0; i < c->n_handles; i++)
			if (!c->handles[i].closed && !strcmp(c->handles[i].identifier, identifier)) return i;
	}

	if (!title || !title[0]) return -1;

	int found = -1;
	for (int i = 0; i < c->n_handles; i++) {
		if (c->handles[i].closed || strcmp(c->handles[i].title, title)) continue;
		if (app_id && strcmp(c->handles[i].app_id, app_id)) continue;
		if (found >= 0) return -2;
		found = i;
	}
	return found;
}

int cap_toplevel(const char *identifier, const char *title, const char *app_id, uint64_t since, int wait_ms, int timeout_ms, cap_image *out, char *err, int errlen) {
	struct cap c = { 0 };
	struct ext_image_capture_source_v1 *source = NULL;
	int index = -1;
	int rc = -1;

	memset(out, 0, sizeof *out);
	if (err && errlen > 0) err[0] = 0;
	if (timeout_ms <= 0) timeout_ms = 5000;

	if (cap_open(&c, 1, timeout_ms, err, errlen) != 0) goto done;
	if (!c.shm || !c.copier) {
		fail(err, errlen, "compositor lacks ext-image-copy-capture");
		goto done;
	}
	if (!c.toplevel_list || !c.toplevel_sources) {
		fail(err, errlen, "compositor lacks foreign-toplevel capture");
		goto done;
	}

	int64_t end = now_ms() + timeout_ms;
	while (pending_handles(&c)) {
		int left = (int)(end - now_ms());
		if (left <= 0 || wl_pump(c.dpy, left) < 0) {
			fail(err, errlen, "toplevel list timed out");
			goto done;
		}
	}

	index = pick_toplevel(&c, identifier, title, app_id);
	if (index == -2) {
		fail(err, errlen, "toplevel match is ambiguous");
		goto done;
	}
	if (index < 0) {
		fail(err, errlen, "toplevel not found");
		goto done;
	}

	source = ext_foreign_toplevel_image_capture_source_manager_v1_create_source(c.toplevel_sources, c.handles[index].wl);
	if (!source) {
		fail(err, errlen, "no capture source");
		goto done;
	}
	if (capture_source(&c, source, since, wait_ms, out, err, errlen, timeout_ms) != 0) goto done;
	rc = 0;

done:
	if (source) ext_image_capture_source_v1_destroy(source);
	cap_close(&c);
	return rc;
}

void cap_free(cap_image *img) {
	if (!img) return;
	if (img->px) munmap(img->px, img->len);
	img->px = NULL;
	img->len = 0;
	img->w = 0;
	img->h = 0;
	img->transform = 0;
}

struct slot {
	struct wl_buffer *buffer;
	uint8_t *px;
};

struct cap_live {
	struct cap c;
	const struct output *out;
	struct ext_image_capture_source_v1 *source;
	struct ext_image_copy_capture_session_v1 *session;
	struct ext_image_copy_capture_frame_v1 *frame;
	struct frame state;
	struct slot slots[2];
	size_t len;
	int w, h;
	int filling;
};

static void live_drop(cap_live *live) {
	if (live->frame) ext_image_copy_capture_frame_v1_destroy(live->frame);
	live->frame = NULL;
	for (int i = 0; i < 2; i++) {
		if (live->slots[i].buffer) wl_buffer_destroy(live->slots[i].buffer);
		if (live->slots[i].px) munmap(live->slots[i].px, live->len);
		live->slots[i] = (struct slot){ 0 };
	}
}

static int live_fit(cap_live *live) {
	struct cap *c = &live->c;
	live_drop(live);
	live->w = c->width;
	live->h = c->height;
	live->len = (size_t)c->width * (size_t)c->height * 4;
	if (live->len == 0 || live->len > INT32_MAX) return -1;
	for (int i = 0; i < 2; i++) {
		int fd = memfd_create("dome-screen", MFD_CLOEXEC);
		if (fd < 0) return -1;
		void *px = ftruncate(fd, (off_t)live->len) < 0 ? MAP_FAILED : mmap(NULL, live->len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (px == MAP_FAILED) {
			close(fd);
			return -1;
		}
		live->slots[i].px = px;
		struct wl_shm_pool *pool = wl_shm_create_pool(c->shm, fd, (int)live->len);
		live->slots[i].buffer = wl_shm_pool_create_buffer(pool, 0, c->width, c->height, c->width * 4, c->format);
		wl_shm_pool_destroy(pool);
		close(fd);
		if (!live->slots[i].buffer) return -1;
	}
	return 0;
}

static void live_ask(cap_live *live) {
	if (live->frame) ext_image_copy_capture_frame_v1_destroy(live->frame);
	live->frame = ask_frame(live->session, live->slots[live->filling].buffer, &live->state);
	ext_image_copy_capture_frame_v1_damage_buffer(live->frame, 0, 0, live->w, live->h);
	ext_image_copy_capture_frame_v1_capture(live->frame);
	wl_display_flush(live->c.dpy);
}

const char *cap_live_name(const cap_live *live) {
	return live->out->name;
}

cap_live *cap_live_open(const char *name, char *err, int errlen) {
	const int patience = 5000;
	cap_live *live = calloc(1, sizeof *live);
	if (!live) return NULL;
	struct cap *c = &live->c;
	struct output *found = NULL;

	if (cap_open(c, 0, patience, err, errlen) != 0) goto failed;
	if (!c->shm || !c->sources || !c->copier) {
		fail(err, errlen, "compositor lacks ext-image-copy-capture");
		goto failed;
	}
	for (int i = 0; i < c->n_outs && !found; i++)
		if (!name[0] || !strcmp(c->outs[i].name, name)) found = &c->outs[i];
	if (!found) {
		fail(err, errlen, "output not found");
		goto failed;
	}
	live->out = found;
	live->source = ext_output_image_capture_source_manager_v1_create_source(c->sources, found->wl);
	live->session = ext_image_copy_capture_manager_v1_create_session(c->copier, live->source, 0);
	ext_image_copy_capture_session_v1_add_listener(live->session, &sess_listener, c);
	if (wl_wait(c->dpy, &c->done, patience) < 0 || c->stopped || !c->have_size || !c->have_format) {
		fail(err, errlen, "capture session did not start");
		goto failed;
	}
	if (live_fit(live) < 0) {
		fail(err, errlen, "no shm memory");
		goto failed;
	}
	live_ask(live);
	return live;

failed:
	cap_live_close(live);
	return NULL;
}

int cap_live_next(cap_live *live, int timeout_ms, cap_image *out) {
	struct cap *c = &live->c;
	int64_t end = now_ms() + timeout_ms;
	while (!live->state.ready && !live->state.failed && !c->stopped) {
		int left = (int)(end - now_ms());
		if (left <= 0) return CAP_NOTHING;
		if (wl_pump(c->dpy, left) < 0) {
			if (wl_display_get_error(c->dpy)) return CAP_ENDED;
			return CAP_NOTHING;
		}
	}
	if (c->stopped) return CAP_ENDED;
	if (live->state.failed) {
		if (c->width == live->w && c->height == live->h) {
			if (wl_roundtrip(c->dpy, 1000) < 0) return CAP_ENDED;
			if (c->stopped) return CAP_ENDED;
		}
		if (c->width == live->w && c->height == live->h) return CAP_ENDED;
		if (live_fit(live) < 0) return CAP_ENDED;
		live->filling = 0;
		live_ask(live);
		return CAP_RESIZED;
	}
	*out = (cap_image){ .px = live->slots[live->filling].px, .len = live->len, .w = live->w, .h = live->h, .transform = (int)live->state.transform };
	live->filling = !live->filling;
	live_ask(live);
	return CAP_PICTURE;
}

void cap_live_close(cap_live *live) {
	if (!live) return;
	live_drop(live);
	if (live->session) ext_image_copy_capture_session_v1_destroy(live->session);
	if (live->source) ext_image_capture_source_v1_destroy(live->source);
	cap_close(&live->c);
	free(live);
}

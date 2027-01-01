#define _POSIX_C_SOURCE 200809L

#include "wl.h"

#include <dirent.h>
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <wayland-client.h>

int64_t wl_now_ms(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int wl_fail(char *err, int len, const char *msg) {
	if (err && len > 0) snprintf(err, len, "%s", msg);
	return -1;
}

struct wl_display *wl_connect_any(void) {
	if (getenv("WAYLAND_DISPLAY")) return wl_display_connect(NULL);

	const char *dir = getenv("XDG_RUNTIME_DIR");
	DIR *d = dir ? opendir(dir) : NULL;
	if (!d) return NULL;

	struct wl_display *dpy = NULL;
	struct dirent *entry;
	while (!dpy && (entry = readdir(d))) {
		if (strncmp(entry->d_name, "wayland-", 8)) continue;
		if (strchr(entry->d_name + 8, '.') || strchr(entry->d_name + 8, '-')) continue;
		dpy = wl_display_connect(entry->d_name);
	}
	closedir(d);
	return dpy;
}

int wl_pump(struct wl_display *dpy, int timeout_ms) {
	int fd = wl_display_get_fd(dpy);
	struct pollfd pfd = { .fd = fd, .events = POLLIN };
	int64_t end = wl_now_ms() + timeout_ms;

	for (;;) {
		while (wl_display_prepare_read(dpy) != 0)
			if (wl_display_dispatch_pending(dpy) < 0) return -1;

		if (wl_display_flush(dpy) < 0 && errno != EAGAIN) {
			wl_display_cancel_read(dpy);
			return -1;
		}

		int left = (int)(end - wl_now_ms());
		if (left <= 0) {
			wl_display_cancel_read(dpy);
			return -1;
		}

		int ready = poll(&pfd, 1, left);
		if (ready < 0) {
			wl_display_cancel_read(dpy);
			if (errno == EINTR) continue;
			return -1;
		}
		if (ready == 0) {
			wl_display_cancel_read(dpy);
			return -1;
		}
		if (pfd.revents & POLLIN) {
			if (wl_display_read_events(dpy) < 0) return -1;
			if (wl_display_dispatch_pending(dpy) < 0) return -1;
			return 0;
		}
		wl_display_cancel_read(dpy);
		if (pfd.revents & (POLLERR | POLLHUP)) return -1;
	}
}

int wl_wait(struct wl_display *dpy, const int *flag, int timeout_ms) {
	int64_t end = wl_now_ms() + timeout_ms;

	while (!*flag) {
		int left = (int)(end - wl_now_ms());
		if (left <= 0) return -1;
		if (wl_pump(dpy, left) < 0) return -1;
	}

	return 0;
}

static void trip_done(void *data, struct wl_callback *cb, uint32_t serial) {
	(void)cb;
	(void)serial;
	*(int *)data = 1;
}

static const struct wl_callback_listener trip_listener = { trip_done };

int wl_roundtrip(struct wl_display *dpy, int timeout_ms) {
	int done = 0;
	struct wl_callback *cb = wl_display_sync(dpy);
	if (!cb) return -1;
	wl_callback_add_listener(cb, &trip_listener, &done);
	int rc = wl_wait(dpy, &done, timeout_ms);
	wl_callback_destroy(cb);
	return rc;
}

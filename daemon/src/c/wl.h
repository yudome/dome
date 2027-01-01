#pragma once

#include <stdint.h>

struct wl_display;

struct wl_display *wl_connect_any(void);
int64_t wl_now_ms(void);
int wl_fail(char *err, int len, const char *msg);

int wl_pump(struct wl_display *dpy, int timeout_ms);
int wl_wait(struct wl_display *dpy, const int *flag, int timeout_ms);
int wl_roundtrip(struct wl_display *dpy, int timeout_ms);

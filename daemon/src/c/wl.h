#pragma once

struct wl_display;

struct wl_display *wl_connect_any(void);

int wl_pump(struct wl_display *dpy, int timeout_ms);
int wl_wait(struct wl_display *dpy, const int *flag, int timeout_ms);
int wl_roundtrip(struct wl_display *dpy, int timeout_ms);

#pragma once

#include <stdint.h>
#include <wayland-client.h>
#include <EGL/egl.h>
#include <GLES3/gl3.h>

struct wp_viewporter;
struct wp_fractional_scale_manager_v1;
struct wp_cursor_shape_manager_v1;
struct wp_viewport;
struct wp_fractional_scale_v1;
struct wp_cursor_shape_device_v1;
struct xkb_context;
struct xkb_keymap;
struct xkb_state;
struct glw_display;

#define GLW_MAX_OUTPUTS 16
#define GLW_MOD_CTRL 1
#define GLW_MOD_SHIFT 2
#define GLW_MOD_ALT 4

enum { GLW_CURSOR_DEFAULT = 1, GLW_CURSOR_CROSSHAIR = 2 };

typedef struct {
	struct wl_output *wl;
	char name[64];
} glw_output;

typedef struct glw_surface {
	struct glw_display *display;
	struct wl_surface *wl;
	struct wp_viewport *vp;
	struct wp_fractional_scale_v1 *frac;
	struct wl_egl_window *ew;
	EGLSurface es;
	int lw, lh;
	int scale120;
	void *data;
} glw_surface;

typedef struct {
	void *ctx;
	void (*enter)(void *ctx, struct wl_surface *surface, uint32_t serial, double x, double y);
	void (*leave)(void *ctx, struct wl_surface *surface);
	void (*motion)(void *ctx, struct wl_surface *surface, double x, double y);
	void (*button)(void *ctx, struct wl_surface *surface, uint32_t button, int pressed, double x, double y);
	void (*key)(void *ctx, uint32_t sym, uint32_t ch, int mods, int pressed);
	void (*scale)(void *ctx, void *surface_data, int scale120);
	void (*global)(void *ctx, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version);
} glw_listener;

typedef struct glw_display {
	struct wl_display *dpy;
	struct wl_registry *reg;
	struct wl_compositor *comp;
	struct wp_viewporter *viewporter;
	struct wp_fractional_scale_manager_v1 *frac_mgr;
	struct wp_cursor_shape_manager_v1 *cursor_mgr;
	struct wl_seat *seat;
	struct wl_pointer *pointer;
	struct wl_keyboard *keyboard;
	struct wp_cursor_shape_device_v1 *cursor;
	struct wl_surface *pointer_surface;
	struct wl_surface *keyboard_surface;
	struct wl_surface *enter_surface;
	glw_output outs[GLW_MAX_OUTPUTS];
	int n_outs;
	EGLDisplay egl;
	EGLConfig cfg;
	EGLContext ctx;
	glw_listener listener;
	struct xkb_context *xkb;
	struct xkb_keymap *keymap;
	struct xkb_state *xkb_state;
	uint32_t enter_serial;
	double ptr_x, ptr_y;
	int mods;
} glw_display;

int glw_open(glw_display *g, const glw_listener *listener, char *err, int errlen);
void glw_close(glw_display *g);
int glw_pump(glw_display *g, int timeout_ms);

GLuint glw_program(const char *vert, const char *frag);
GLuint glw_texture(int w, int h, const void *pixels);

void glw_log(const char *fmt, ...);
int glw_gl_check(const char *what);

int glw_surface_create(glw_display *g, glw_surface *s, void *data);
int glw_surface_size(glw_display *g, glw_surface *s, int logical_w, int logical_h, int buffer_w, int buffer_h);
int glw_surface_begin(glw_display *g, glw_surface *s);
void glw_surface_swap(glw_display *g, glw_surface *s);
void glw_surface_destroy(glw_display *g, glw_surface *s);

void glw_cursor(glw_display *g, int shape);

#define _GNU_SOURCE
#include "glwin.h"
#include "wl.h"

#include <math.h>
#include <poll.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#include <wayland-client.h>
#include <wayland-egl.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <xkbcommon/xkbcommon.h>

#include "viewporter-client-protocol.h"
#include "fractional-scale-v1-client-protocol.h"
#include "cursor-shape-v1-client-protocol.h"

static FILE *gl_log_file(void) {
	static FILE *file;
	static int tried;
	if (!tried) {
		tried = 1;
		const char *dir = getenv("XDG_RUNTIME_DIR");
		char path[512];
		if (dir && dir[0]) snprintf(path, sizeof path, "%s/yudae-gl.log", dir);
		else snprintf(path, sizeof path, "/tmp/yudae-gl.log");
		file = fopen(path, "a");
		if (file) setvbuf(file, NULL, _IOLBF, 0);
	}
	return file;
}

void glw_log(const char *fmt, ...) {
	va_list args;
	va_start(args, fmt);
	fputs("yudaemond: gl ", stderr);
	vfprintf(stderr, fmt, args);
	fputc('\n', stderr);
	va_end(args);

	FILE *file = gl_log_file();
	if (!file) return;
	va_start(args, fmt);
	fputs("yudaemond: gl ", file);
	vfprintf(file, fmt, args);
	fputc('\n', file);
	va_end(args);
}

int glw_gl_check(const char *what) {
	int errors = 0;
	for (GLenum err = glGetError(); err != GL_NO_ERROR; err = glGetError()) {
		glw_log("%s: gl error 0x%04x", what, (unsigned)err);
		errors++;
	}
	return errors;
}

static void output_geometry(void *data, struct wl_output *wl, int32_t x, int32_t y, int32_t pw, int32_t ph, int32_t subpixel, const char *make, const char *model, int32_t transform) {
	(void)data; (void)wl; (void)x; (void)y; (void)pw; (void)ph; (void)subpixel; (void)make; (void)model; (void)transform;
}

static void output_mode(void *data, struct wl_output *wl, uint32_t flags, int32_t w, int32_t h, int32_t refresh) {
	(void)data; (void)wl; (void)flags; (void)w; (void)h; (void)refresh;
}

static void output_done(void *data, struct wl_output *wl) {
	(void)data; (void)wl;
}

static void output_scale(void *data, struct wl_output *wl, int32_t scale) {
	(void)data; (void)wl; (void)scale;
}

static void output_name(void *data, struct wl_output *wl, const char *name) {
	(void)wl;
	glw_output *out = data;
	snprintf(out->name, sizeof out->name, "%s", name);
}

static void output_description(void *data, struct wl_output *wl, const char *description) {
	(void)data; (void)wl; (void)description;
}

static const struct wl_output_listener output_listener = {
	.geometry = output_geometry,
	.mode = output_mode,
	.done = output_done,
	.scale = output_scale,
	.name = output_name,
	.description = output_description,
};

static void pointer_enter(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *surf, wl_fixed_t sx, wl_fixed_t sy) {
	(void)p;
	glw_display *g = data;
	g->enter_serial = serial;
	g->enter_surface = surf;
	g->pointer_surface = surf;
	g->ptr_x = wl_fixed_to_double(sx);
	g->ptr_y = wl_fixed_to_double(sy);
	if (g->listener.enter) g->listener.enter(g->listener.ctx, surf, serial, g->ptr_x, g->ptr_y);
}

static void pointer_leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *surf) {
	(void)p;
	(void)serial;
	glw_display *g = data;
	if (g->pointer_surface == surf) g->pointer_surface = NULL;
	if (g->listener.leave) g->listener.leave(g->listener.ctx, surf);
}

static void pointer_motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t sx, wl_fixed_t sy) {
	(void)p;
	(void)time;
	glw_display *g = data;
	g->ptr_x = wl_fixed_to_double(sx);
	g->ptr_y = wl_fixed_to_double(sy);
	if (g->listener.motion) g->listener.motion(g->listener.ctx, g->pointer_surface, g->ptr_x, g->ptr_y);
}

static void pointer_button(void *data, struct wl_pointer *p, uint32_t serial, uint32_t time, uint32_t button, uint32_t state) {
	(void)p;
	(void)serial;
	(void)time;
	glw_display *g = data;
	if (g->listener.button) g->listener.button(g->listener.ctx, g->pointer_surface, button, state == WL_POINTER_BUTTON_STATE_PRESSED, g->ptr_x, g->ptr_y);
}

static void pointer_axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis, wl_fixed_t value) {
	(void)data; (void)p; (void)time; (void)axis; (void)value;
}

static void pointer_frame(void *data, struct wl_pointer *p) {
	(void)data;
	(void)p;
}

static void pointer_axis_source(void *data, struct wl_pointer *p, uint32_t axis) {
	(void)data; (void)p; (void)axis;
}

static void pointer_axis_stop(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis) {
	(void)data; (void)p; (void)time; (void)axis;
}

static void pointer_axis_discrete(void *data, struct wl_pointer *p, uint32_t axis, int32_t discrete) {
	(void)data; (void)p; (void)axis; (void)discrete;
}

static const struct wl_pointer_listener pointer_listener = {
	.enter = pointer_enter,
	.leave = pointer_leave,
	.motion = pointer_motion,
	.button = pointer_button,
	.axis = pointer_axis,
	.frame = pointer_frame,
	.axis_source = pointer_axis_source,
	.axis_stop = pointer_axis_stop,
	.axis_discrete = pointer_axis_discrete,
};

static void keyboard_keymap(void *data, struct wl_keyboard *k, uint32_t format, int32_t fd, uint32_t size) {
	(void)k;
	glw_display *g = data;
	if (format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1) {
		close(fd);
		return;
	}
	char *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
	close(fd);
	if (map == MAP_FAILED) return;
	if (g->xkb_state) xkb_state_unref(g->xkb_state);
	if (g->keymap) xkb_keymap_unref(g->keymap);
	g->xkb_state = NULL;
	g->keymap = xkb_keymap_new_from_string(g->xkb, map, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
	munmap(map, size);
	if (!g->keymap) return;
	g->xkb_state = xkb_state_new(g->keymap);
}

static void keyboard_enter(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *surf, struct wl_array *keys) {
	(void)k; (void)serial; (void)keys;
	glw_display *g = data;
	g->keyboard_surface = surf;
}

static void keyboard_leave(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *surf) {
	(void)k; (void)serial;
	glw_display *g = data;
	if (g->keyboard_surface == surf) g->keyboard_surface = NULL;
}

static int mod_flags(struct xkb_state *state) {
	int mods = 0;
	if (xkb_state_mod_name_is_active(state, XKB_MOD_NAME_CTRL, XKB_STATE_MODS_DEPRESSED) > 0) mods |= GLW_MOD_CTRL;
	if (xkb_state_mod_name_is_active(state, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_DEPRESSED) > 0) mods |= GLW_MOD_SHIFT;
	if (xkb_state_mod_name_is_active(state, XKB_MOD_NAME_ALT, XKB_STATE_MODS_DEPRESSED) > 0) mods |= GLW_MOD_ALT;
	return mods;
}

static void keyboard_key(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t time, uint32_t key, uint32_t state) {
	(void)k; (void)serial; (void)time;
	glw_display *g = data;
	if (!g->xkb_state) return;
	const xkb_keycode_t code = key + 8;
	const xkb_keysym_t sym = xkb_state_key_get_one_sym(g->xkb_state, code);
	const uint32_t ch = xkb_state_key_get_utf32(g->xkb_state, code);
	xkb_state_update_key(g->xkb_state, code, state == WL_KEYBOARD_KEY_STATE_PRESSED ? XKB_KEY_DOWN : XKB_KEY_UP);
	g->mods = mod_flags(g->xkb_state);
	if (g->listener.key) g->listener.key(g->listener.ctx, (uint32_t)sym, ch, g->mods, state == WL_KEYBOARD_KEY_STATE_PRESSED);
}

static void keyboard_modifiers(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
	(void)k; (void)serial;
	glw_display *g = data;
	if (!g->xkb_state) return;
	xkb_state_update_mask(g->xkb_state, depressed, latched, locked, 0, 0, group);
	g->mods = mod_flags(g->xkb_state);
}

static void keyboard_repeat(void *data, struct wl_keyboard *k, int32_t rate, int32_t delay) {
	(void)data; (void)k; (void)rate; (void)delay;
}

static const struct wl_keyboard_listener keyboard_listener = {
	.keymap = keyboard_keymap,
	.enter = keyboard_enter,
	.leave = keyboard_leave,
	.key = keyboard_key,
	.modifiers = keyboard_modifiers,
	.repeat_info = keyboard_repeat,
};

static void seat_capabilities(void *data, struct wl_seat *seat, uint32_t caps) {
	glw_display *g = data;
	if ((caps & WL_SEAT_CAPABILITY_POINTER) && !g->pointer) {
		g->pointer = wl_seat_get_pointer(seat);
		wl_pointer_add_listener(g->pointer, &pointer_listener, g);
		if (g->cursor_mgr) g->cursor = wp_cursor_shape_manager_v1_get_pointer(g->cursor_mgr, g->pointer);
	} else if (!(caps & WL_SEAT_CAPABILITY_POINTER) && g->pointer) {
		if (g->cursor) wp_cursor_shape_device_v1_destroy(g->cursor);
		g->cursor = NULL;
		wl_pointer_release(g->pointer);
		g->pointer = NULL;
	}
	if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !g->keyboard) {
		g->keyboard = wl_seat_get_keyboard(seat);
		wl_keyboard_add_listener(g->keyboard, &keyboard_listener, g);
	} else if (!(caps & WL_SEAT_CAPABILITY_KEYBOARD) && g->keyboard) {
		wl_keyboard_release(g->keyboard);
		g->keyboard = NULL;
	}
}

static void seat_name(void *data, struct wl_seat *seat, const char *name) {
	(void)data; (void)seat; (void)name;
}

static const struct wl_seat_listener seat_listener = { .capabilities = seat_capabilities, .name = seat_name };

static void registry_global(void *data, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t version) {
	glw_display *g = data;
	if (!strcmp(iface, wl_compositor_interface.name)) {
		g->comp = wl_registry_bind(reg, name, &wl_compositor_interface, version < 4 ? version : 4);
	} else if (!strcmp(iface, wp_viewporter_interface.name)) {
		g->viewporter = wl_registry_bind(reg, name, &wp_viewporter_interface, 1);
	} else if (!strcmp(iface, wp_fractional_scale_manager_v1_interface.name)) {
		g->frac_mgr = wl_registry_bind(reg, name, &wp_fractional_scale_manager_v1_interface, 1);
	} else if (!strcmp(iface, wp_cursor_shape_manager_v1_interface.name)) {
		g->cursor_mgr = wl_registry_bind(reg, name, &wp_cursor_shape_manager_v1_interface, 1);
	} else if (!strcmp(iface, wl_seat_interface.name)) {
		g->seat = wl_registry_bind(reg, name, &wl_seat_interface, version < 7 ? version : 7);
		wl_seat_add_listener(g->seat, &seat_listener, g);
	} else if (!strcmp(iface, wl_output_interface.name) && version >= 4 && g->n_outs < GLW_MAX_OUTPUTS) {
		glw_output *out = &g->outs[g->n_outs];
		out->wl = wl_registry_bind(reg, name, &wl_output_interface, 4);
		if (!out->wl) return;
		wl_output_add_listener(out->wl, &output_listener, out);
		g->n_outs++;
	} else if (g->listener.global) {
		g->listener.global(g->listener.ctx, reg, name, iface, version);
	}
}

static void registry_remove(void *data, struct wl_registry *reg, uint32_t name) {
	(void)data; (void)reg; (void)name;
}

static const struct wl_registry_listener registry_listener = { .global = registry_global, .global_remove = registry_remove };

static void frac_scale(void *data, struct wp_fractional_scale_v1 *frac, uint32_t scale) {
	(void)frac;
	glw_surface *s = data;
	if ((int)scale <= 0) return;
	s->scale120 = (int)scale;
	if (s->display->listener.scale) s->display->listener.scale(s->display->listener.ctx, s->data, s->scale120);
}

static const struct wp_fractional_scale_v1_listener frac_listener = { .preferred_scale = frac_scale };

static GLuint shader(GLenum type, const char *src) {
	GLuint sh = glCreateShader(type);
	glShaderSource(sh, 1, &src, NULL);
	glCompileShader(sh);
	GLint ok = 0;
	glGetShaderiv(sh, GL_COMPILE_STATUS, &ok);
	if (!ok) {
		char log[1024];
		glGetShaderInfoLog(sh, sizeof log, NULL, log);
		glw_log("shader: %s", log);
		glw_gl_check("shader compile");
		glDeleteShader(sh);
		return 0;
	}
	return sh;
}

GLuint glw_program(const char *vert, const char *frag) {
	GLuint vs = shader(GL_VERTEX_SHADER, vert);
	GLuint fs = shader(GL_FRAGMENT_SHADER, frag);
	if (!vs || !fs) {
		if (vs) glDeleteShader(vs);
		if (fs) glDeleteShader(fs);
		return 0;
	}
	GLuint p = glCreateProgram();
	glAttachShader(p, vs);
	glAttachShader(p, fs);
	glLinkProgram(p);
	glDeleteShader(vs);
	glDeleteShader(fs);
	GLint ok = 0;
	glGetProgramiv(p, GL_LINK_STATUS, &ok);
	if (!ok) {
		char log[1024];
		glGetProgramInfoLog(p, sizeof log, NULL, log);
		glw_log("program link: %s", log);
		glw_gl_check("program link");
		glDeleteProgram(p);
		return 0;
	}
	return p;
}

GLuint glw_texture(int w, int h, const void *pixels) {
	GLuint tex = 0;
	glGenTextures(1, &tex);
	glBindTexture(GL_TEXTURE_2D, tex);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
	glPixelStorei(GL_UNPACK_ALIGNMENT, 4);
	glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
	if (glw_gl_check("texture upload") || !tex)
		glw_log("texture upload: %dx%d tex=%u pixels=%p", w, h, (unsigned)tex, pixels);
	return tex;
}

static int gl_up(glw_display *g) {
	PFNEGLGETPLATFORMDISPLAYEXTPROC get = (PFNEGLGETPLATFORMDISPLAYEXTPROC)eglGetProcAddress("eglGetPlatformDisplayEXT");
	g->egl = get ? get(EGL_PLATFORM_WAYLAND_KHR, g->dpy, NULL) : eglGetDisplay((EGLNativeDisplayType)g->dpy);
	if (g->egl == EGL_NO_DISPLAY || !eglInitialize(g->egl, NULL, NULL)) {
		glw_log("egl init failed 0x%04x", (unsigned)eglGetError());
		return -1;
	}
	eglBindAPI(EGL_OPENGL_ES_API);
	const EGLint attrs[] = {
		EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
		EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT,
		EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8,
		EGL_NONE,
	};
	EGLint n = 0;
	if (!eglChooseConfig(g->egl, attrs, &g->cfg, 1, &n) || n < 1) {
		glw_log("no egl config 0x%04x", (unsigned)eglGetError());
		return -1;
	}
	const EGLint cattrs[] = { EGL_CONTEXT_MAJOR_VERSION, 3, EGL_NONE };
	g->ctx = eglCreateContext(g->egl, g->cfg, EGL_NO_CONTEXT, cattrs);
	if (g->ctx == EGL_NO_CONTEXT) {
		glw_log("no egl context 0x%04x", (unsigned)eglGetError());
		return -1;
	}
	if (!eglMakeCurrent(g->egl, EGL_NO_SURFACE, EGL_NO_SURFACE, g->ctx)) {
		glw_log("egl context current failed 0x%04x", (unsigned)eglGetError());
		return -1;
	}
	return 0;
}

static void gl_down(glw_display *g) {
	if (g->ctx != EGL_NO_CONTEXT) {
		eglMakeCurrent(g->egl, EGL_NO_SURFACE, EGL_NO_SURFACE, g->ctx);
		eglMakeCurrent(g->egl, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
		eglDestroyContext(g->egl, g->ctx);
	}
	if (g->egl != EGL_NO_DISPLAY) {
		eglTerminate(g->egl);
		eglReleaseThread();
	}
	g->ctx = EGL_NO_CONTEXT;
	g->egl = EGL_NO_DISPLAY;
}

static int fail(char *err, int len, const char *msg) {
	if (err && len > 0) snprintf(err, len, "%s", msg);
	return -1;
}

int glw_open(glw_display *g, const glw_listener *listener, char *err, int errlen) {
	memset(g, 0, sizeof *g);
	if (listener) g->listener = *listener;
	g->dpy = wl_connect_any();
	if (!g->dpy) return fail(err, errlen, "no Wayland display");
	g->reg = wl_display_get_registry(g->dpy);
	if (!g->reg) return fail(err, errlen, "no registry");
	wl_registry_add_listener(g->reg, &registry_listener, g);
	if (wl_roundtrip(g->dpy, 5000) < 0 || wl_roundtrip(g->dpy, 5000) < 0) return fail(err, errlen, "compositor did not answer");
	if (!g->comp) return fail(err, errlen, "no compositor");
	if (gl_up(g) != 0) return fail(err, errlen, "no GLES context");
	g->xkb = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
	if (!g->xkb) return fail(err, errlen, "no xkb context");
	return 0;
}

void glw_close(glw_display *g) {
	if (g->cursor) wp_cursor_shape_device_v1_destroy(g->cursor);
	if (g->pointer) wl_pointer_release(g->pointer);
	if (g->keyboard) wl_keyboard_release(g->keyboard);
	if (g->seat) wl_seat_destroy(g->seat);
	gl_down(g);
	if (g->cursor_mgr) wp_cursor_shape_manager_v1_destroy(g->cursor_mgr);
	if (g->frac_mgr) wp_fractional_scale_manager_v1_destroy(g->frac_mgr);
	if (g->viewporter) wp_viewporter_destroy(g->viewporter);
	if (g->comp) wl_compositor_destroy(g->comp);
	for (int i = 0; i < g->n_outs; i++) if (g->outs[i].wl) wl_output_release(g->outs[i].wl);
	if (g->reg) wl_registry_destroy(g->reg);
	if (g->dpy) wl_display_disconnect(g->dpy);
	if (g->xkb_state) xkb_state_unref(g->xkb_state);
	if (g->keymap) xkb_keymap_unref(g->keymap);
	if (g->xkb) xkb_context_unref(g->xkb);
	memset(g, 0, sizeof *g);
}

int glw_pump(glw_display *g, int timeout_ms) {
	return wl_pump(g->dpy, timeout_ms);
}

int glw_surface_create(glw_display *g, glw_surface *s, void *data) {
	memset(s, 0, sizeof *s);
	s->display = g;
	s->data = data;
	s->scale120 = 120;
	s->wl = wl_compositor_create_surface(g->comp);
	if (!s->wl) return -1;
	if (g->viewporter) {
		s->vp = wp_viewporter_get_viewport(g->viewporter, s->wl);
	}
	if (g->frac_mgr) {
		s->frac = wp_fractional_scale_manager_v1_get_fractional_scale(g->frac_mgr, s->wl);
		wp_fractional_scale_v1_add_listener(s->frac, &frac_listener, s);
	}
	s->es = EGL_NO_SURFACE;
	return 0;
}

int glw_surface_size(glw_display *g, glw_surface *s, int logical_w, int logical_h, int buffer_w, int buffer_h) {
	if (!s->wl) return -1;
	if (logical_w < 1) logical_w = 1;
	if (logical_h < 1) logical_h = 1;
	s->lw = logical_w;
	s->lh = logical_h;
	const int scale = s->scale120 > 0 ? s->scale120 : 120;
	if (buffer_w <= 0) buffer_w = (logical_w * scale + 119) / 120;
	if (buffer_h <= 0) buffer_h = (logical_h * scale + 119) / 120;
	if (buffer_w < 1) buffer_w = 1;
	if (buffer_h < 1) buffer_h = 1;
	if (s->vp) wp_viewport_set_destination(s->vp, logical_w, logical_h);
	else wl_surface_set_buffer_scale(s->wl, (scale + 60) / 120);
	if (!s->ew) s->ew = wl_egl_window_create(s->wl, buffer_w, buffer_h);
	else wl_egl_window_resize(s->ew, buffer_w, buffer_h, 0, 0);
	if (!s->ew) return -1;
	if (s->es == EGL_NO_SURFACE) {
		s->es = eglCreateWindowSurface(g->egl, g->cfg, (EGLNativeWindowType)s->ew, NULL);
		if (s->es == EGL_NO_SURFACE) {
			glw_log("egl window surface failed %dx%d 0x%04x", buffer_w, buffer_h, (unsigned)eglGetError());
			return -1;
		}
	}
	return 0;
}

int glw_surface_begin(glw_display *g, glw_surface *s) {
	if (s->es == EGL_NO_SURFACE) return -1;
	return eglMakeCurrent(g->egl, s->es, s->es, g->ctx) ? 0 : -1;
}

void glw_surface_swap(glw_display *g, glw_surface *s) {
	if (s->es != EGL_NO_SURFACE) eglSwapBuffers(g->egl, s->es);
}

void glw_surface_destroy(glw_display *g, glw_surface *s) {
	if (s->es != EGL_NO_SURFACE) {
		eglMakeCurrent(g->egl, EGL_NO_SURFACE, EGL_NO_SURFACE, g->ctx);
		eglDestroySurface(g->egl, s->es);
	}
	if (s->ew) wl_egl_window_destroy(s->ew);
	if (s->frac) wp_fractional_scale_v1_destroy(s->frac);
	if (s->vp) wp_viewport_destroy(s->vp);
	if (s->wl) wl_surface_destroy(s->wl);
	memset(s, 0, sizeof *s);
	s->es = EGL_NO_SURFACE;
}

void glw_cursor(glw_display *g, int shape) {
	if (!g->cursor || !g->enter_serial) return;
	enum wp_cursor_shape_device_v1_shape s = WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_DEFAULT;
	if (shape == GLW_CURSOR_CROSSHAIR) s = WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_CROSSHAIR;
	wp_cursor_shape_device_v1_set_shape(g->cursor, g->enter_serial, s);
}

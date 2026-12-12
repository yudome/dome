#define _GNU_SOURCE
#include "shotlayer.h"
#include "capture.h"
#include "glyphs.h"
#include "glwin.h"

#include <math.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>
#include <EGL/egl.h>
#include <GLES3/gl3.h>

#include "wlr-layer-shell-unstable-v1-client-protocol.h"

#define MAX_VIEWS 8
#define MAX_WINDOWS 256
#define BTN_LEFT 0x110
#define KEY_ESC 0xff1b
#define KEY_SPACE 0x20

struct ov;

struct view {
	struct ov *ov;
	int index;
	char name[64];
	int scale120;
	cap_image img;
	glw_surface gs;
	struct zwlr_layer_surface_v1 *layer;
	int lw, lh;
	int configured;
	int dirty;
	GLuint tex;
};

struct win {
	int output;
	int x, y, w, h;
};

struct ov {
	glw_display gl;
	struct zwlr_layer_shell_v1 *shell;
	GLuint img_prog, solid_prog, text_prog;
	GLuint vao, vbo;
	struct view views[MAX_VIEWS];
	int n_views;
	struct win wins[MAX_WINDOWS];
	int n_wins;
	int mode_window, mode_allowed;
	int done, cancelled, finished_window;
	int finish_view;
	shot_rect finish;
	int ptr_view;
	double ptr_x, ptr_y;
	int drag_active, drag_view;
	int win_press;
	double drag_ax, drag_ay, drag_cx, drag_cy;
	int hover_view;
	shot_rect hover;
	shot_ink dim, edge, label, text;
	int dim_alpha;
	int font_px;
	char font_path[4096];
	gy_atlas *atlas;
	int atlas_px;
	GLuint atlas_tex;
	int64_t deadline;
};

static int64_t now_ms(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static int fail(char *err, int len, const char *msg) {
	if (err && len > 0) snprintf(err, len, "%s", msg);
	return -1;
}

static int scalar(int v, int scale120) {
	return v >= 0 ? (v * scale120 + 60) / 120 : -((-v * scale120 + 60) / 120);
}

static int native(double v, int scale120) {
	if (scale120 <= 0) scale120 = 120;
	return (int)lround(v * scale120 / 120.0);
}

void shot_scale_rect(int x, int y, int w, int h, int scale120, shot_rect *out) {
	if (scale120 <= 0) scale120 = 120;
	out->x = scalar(x, scale120);
	out->y = scalar(y, scale120);
	out->w = scalar(w, scale120);
	out->h = scalar(h, scale120);
}

int shot_rect_at(const shot_rect *rects, int n, int x, int y) {
	for (int i = 0; i < n; i++)
		if (x >= rects[i].x && y >= rects[i].y && x < rects[i].x + rects[i].w && y < rects[i].y + rects[i].h) return i;
	return -1;
}

int shot_crop_rgba(const uint8_t *bgra, int sw, int sh, shot_rect r, uint8_t *dst) {
	if (!bgra || !dst || sw <= 0 || sh <= 0) return -1;
	if (r.x < 0 || r.y < 0 || r.w <= 0 || r.h <= 0 || r.x + r.w > sw || r.y + r.h > sh) return -1;
	for (int y = 0; y < r.h; y++) {
		const uint8_t *src = bgra + ((size_t)(r.y + y) * sw + r.x) * 4;
		uint8_t *out = dst + (size_t)y * r.w * 4;
		for (int x = 0; x < r.w; x++) {
			out[0] = src[2];
			out[1] = src[1];
			out[2] = src[0];
			out[3] = 255;
			src += 4;
			out += 4;
		}
	}
	return 0;
}

static uint32_t ink(const shot_ink *c) {
	return 0xff000000u | (uint32_t)c->r << 16 | (uint32_t)c->g << 8 | c->b;
}

static void clamp_rect(shot_rect *r, int w, int h) {
	if (r->x < 0) {
		r->w += r->x;
		r->x = 0;
	}
	if (r->y < 0) {
		r->h += r->y;
		r->y = 0;
	}
	if (r->x + r->w > w) r->w = w - r->x;
	if (r->y + r->h > h) r->h = h - r->y;
	if (r->w < 0) r->w = 0;
	if (r->h < 0) r->h = 0;
}

static int scissor_overlap(shot_rect r, int w, int h, int *x, int *y, int *rw, int *rh) {
	clamp_rect(&r, w, h);
	if (r.w <= 0 || r.h <= 0) return 0;
	*x = r.x;
	*y = h - (r.y + r.h);
	*rw = r.w;
	*rh = r.h;
	return 1;
}

static const char *pos_vert =
	"#version 300 es\n"
	"layout(location = 0) in vec2 pos;\n"
	"uniform vec2 res;\n"
	"void main() { gl_Position = vec4(pos.x / res.x * 2.0 - 1.0, 1.0 - pos.y / res.y * 2.0, 0.0, 1.0); }\n";

static const char *tex_vert =
	"#version 300 es\n"
	"layout(location = 0) in vec2 pos;\n"
	"layout(location = 1) in vec2 at;\n"
	"uniform vec2 res;\n"
	"out vec2 uv;\n"
	"void main() { uv = at; gl_Position = vec4(pos.x / res.x * 2.0 - 1.0, 1.0 - pos.y / res.y * 2.0, 0.0, 1.0); }\n";

static const char *img_frag =
	"#version 300 es\n"
	"precision highp float;\n"
	"uniform sampler2D img;\n"
	"uniform vec4 dim;\n"
	"in vec2 uv;\n"
	"out vec4 color;\n"
	"void main() { vec3 c = texture(img, uv).bgr; color = vec4(mix(c, dim.rgb, dim.a), 1.0); }\n";

static const char *solid_frag =
	"#version 300 es\n"
	"precision highp float;\n"
	"uniform vec4 color;\n"
	"out vec4 out_color;\n"
	"void main() { out_color = color; }\n";

static const char *text_frag =
	"#version 300 es\n"
	"precision highp float;\n"
	"uniform sampler2D atlas;\n"
	"uniform vec4 color;\n"
	"in vec2 uv;\n"
	"out vec4 out_color;\n"
	"void main() { out_color = vec4(color.rgb, color.a * texture(atlas, uv).r); }\n";

static int gl_programs(struct ov *o) {
	o->img_prog = glw_program(tex_vert, img_frag);
	o->solid_prog = glw_program(pos_vert, solid_frag);
	o->text_prog = glw_program(tex_vert, text_frag);
	if (!o->img_prog || !o->solid_prog || !o->text_prog) return -1;

	glGenVertexArrays(1, &o->vao);
	glGenBuffers(1, &o->vbo);
	glBindVertexArray(o->vao);
	glBindBuffer(GL_ARRAY_BUFFER, o->vbo);
	glEnableVertexAttribArray(0);
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 4 * sizeof(float), (void *)0);
	glEnableVertexAttribArray(1);
	glVertexAttribPointer(1, 2, GL_FLOAT, GL_FALSE, 4 * sizeof(float), (void *)(2 * sizeof(float)));
	return 0;
}

static void gl_programs_free(struct ov *o) {
	if (o->gl.ctx != EGL_NO_CONTEXT) {
		eglMakeCurrent(o->gl.egl, EGL_NO_SURFACE, EGL_NO_SURFACE, o->gl.ctx);
		if (o->img_prog) glDeleteProgram(o->img_prog);
		if (o->solid_prog) glDeleteProgram(o->solid_prog);
		if (o->text_prog) glDeleteProgram(o->text_prog);
		if (o->atlas_tex) glDeleteTextures(1, &o->atlas_tex);
		if (o->vbo) glDeleteBuffers(1, &o->vbo);
		if (o->vao) glDeleteVertexArrays(1, &o->vao);
	}
	if (o->atlas) gy_free(o->atlas);
	o->atlas = NULL;
	o->atlas_tex = 0;
}

static int ensure_surface(struct ov *o, struct view *v) {
	if (v->img.w <= 0 || v->img.h <= 0) return -1;
	if (glw_surface_size(&o->gl, &v->gs, v->lw, v->lh, v->img.w, v->img.h) != 0) return -1;
	if (glw_surface_begin(&o->gl, &v->gs) != 0) return -1;
	if (!v->tex) {
		v->tex = glw_texture(v->img.w, v->img.h, v->img.px);
		if (!v->tex) {
			glw_log("overlay %s has no image texture", v->name);
			return -1;
		}
	}
	return 0;
}

static void draw_quads(struct ov *o, const float *v, int n, GLenum mode) {
	glBindBuffer(GL_ARRAY_BUFFER, o->vbo);
	glBufferData(GL_ARRAY_BUFFER, (GLsizeiptr)n * 4 * sizeof(float), v, GL_DYNAMIC_DRAW);
	glDrawArrays(mode, 0, n);
}

static void draw_image(struct ov *o, struct view *v, float alpha, shot_rect clip) {
	if (!v->tex) return;
	int w = v->img.w, h = v->img.h;
	if (w <= 0 || h <= 0) return;
	int sx = 0, sy = 0, sw = 0, sh = 0;

	if (clip.w > 0 && clip.h > 0) {
		if (!scissor_overlap(clip, w, h, &sx, &sy, &sw, &sh)) return;
		glEnable(GL_SCISSOR_TEST);
		glScissor(sx, sy, sw, sh);
	}

	float verts[] = {
		0, 0, 0, 0,
		(float)w, 0, 1, 0,
		0, (float)h, 0, 1,
		(float)w, 0, 1, 0,
		(float)w, (float)h, 1, 1,
		0, (float)h, 0, 1,
	};
	glUseProgram(o->img_prog);
	glUniform2f(glGetUniformLocation(o->img_prog, "res"), (float)w, (float)h);
	glUniform4f(glGetUniformLocation(o->img_prog, "dim"), o->dim.r / 255.0f, o->dim.g / 255.0f, o->dim.b / 255.0f, alpha);
	glUniform1i(glGetUniformLocation(o->img_prog, "img"), 0);
	glActiveTexture(GL_TEXTURE0);
	glBindTexture(GL_TEXTURE_2D, v->tex);
	draw_quads(o, verts, 6, GL_TRIANGLES);

	if (clip.w > 0 && clip.h > 0) glDisable(GL_SCISSOR_TEST);
}

static void draw_solid(struct ov *o, struct view *v, float x, float y, float w, float h, uint32_t rgba) {
	float verts[] = {
		x, y, 0, 0,
		x + w, y, 0, 0,
		x, y + h, 0, 0,
		x + w, y, 0, 0,
		x + w, y + h, 0, 0,
		x, y + h, 0, 0,
	};
	glUseProgram(o->solid_prog);
	glUniform2f(glGetUniformLocation(o->solid_prog, "res"), (float)v->img.w, (float)v->img.h);
	glUniform4f(glGetUniformLocation(o->solid_prog, "color"),
		((rgba >> 16) & 0xff) / 255.0f, ((rgba >> 8) & 0xff) / 255.0f, (rgba & 0xff) / 255.0f, (rgba >> 24) / 255.0f);
	draw_quads(o, verts, 6, GL_TRIANGLES);
}

static void text_metrics(struct ov *o, const char *text, int *width, int *ascent, int *descent) {
	*width = 0;
	*ascent = 0;
	*descent = 0;
	if (!o->atlas) return;
	const char *p = text;
	while (*p) {
		const gy_glyph *g = gy_char(o->atlas, gy_utf8(&p));
		if (!g) continue;
		*width += (int)lroundf(g->advance);
		if ((int)g->bearing_y > *ascent) *ascent = (int)g->bearing_y;
		if (g->uv_h - (int)g->bearing_y > *descent) *descent = g->uv_h - (int)g->bearing_y;
	}
}

static void draw_text(struct ov *o, struct view *v, int x, int y, const char *text, shot_ink fg) {
	int width = 0, ascent = 0, descent = 0;
	text_metrics(o, text, &width, &ascent, &descent);
	if (!o->atlas || ascent + descent <= 0) return;

	float px = (float)x, py = (float)(y + ascent);
	float verts[6 * 4 * 128];
	int count = 0;
	const char *p = text;
	while (*p && count < (int)(sizeof verts / (6 * 4 * sizeof(float)))) {
		const gy_glyph *g = gy_char(o->atlas, gy_utf8(&p));
		if (!g) continue;
		float gx = px + g->bearing_x, gy = py - g->bearing_y;
		float u0 = (float)g->uv_x / GY_ATLAS_SIZE, v0 = (float)g->uv_y / GY_ATLAS_SIZE;
		float u1 = (float)(g->uv_x + g->uv_w) / GY_ATLAS_SIZE, v1 = (float)(g->uv_y + g->uv_h) / GY_ATLAS_SIZE;
		float q[] = {
			gx, gy, u0, v0,
			gx + g->uv_w, gy, u1, v0,
			gx, gy + g->uv_h, u0, v1,
			gx + g->uv_w, gy, u1, v0,
			gx + g->uv_w, gy + g->uv_h, u1, v1,
			gx, gy + g->uv_h, u0, v1,
		};
		memcpy(verts + count * 4, q, sizeof q);
		count += 6;
		px += g->advance;
	}
	if (count == 0) return;

	o->atlas_tex = gy_upload(o->atlas);
	if (!o->atlas_tex) return;
	glw_gl_check("atlas upload");
	glUseProgram(o->text_prog);
	glUniform2f(glGetUniformLocation(o->text_prog, "res"), (float)v->img.w, (float)v->img.h);
	glUniform4f(glGetUniformLocation(o->text_prog, "color"), fg.r / 255.0f, fg.g / 255.0f, fg.b / 255.0f, 1.0f);
	glUniform1i(glGetUniformLocation(o->text_prog, "atlas"), 0);
	glActiveTexture(GL_TEXTURE0);
	glBindTexture(GL_TEXTURE_2D, o->atlas_tex);
	draw_quads(o, verts, count, GL_TRIANGLES);
}

static void draw_view(struct ov *o, struct view *v) {
	if (ensure_surface(o, v) != 0) return;
	if (glw_surface_begin(&o->gl, &v->gs) != 0) return;

	int w = v->img.w, h = v->img.h;
	int scale = v->scale120 > 0 ? v->scale120 : 120;
	glViewport(0, 0, w, h);
	glClearColor(0, 0, 0, 1);
	glClear(GL_COLOR_BUFFER_BIT);
	glDisable(GL_SCISSOR_TEST);
	glEnable(GL_BLEND);
	glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);

	int have_ptr = o->ptr_view == v->index;
	shot_rect ptr = { 0 };
	if (have_ptr) {
		ptr.x = native(o->ptr_x, v->scale120);
		ptr.y = native(o->ptr_y, v->scale120);
	}

	shot_rect sel = { 0 };
	int have_sel = 0;
	if (o->mode_window) {
		if (o->hover_view == v->index) {
			sel = o->hover;
			have_sel = 1;
		}
	} else if (o->drag_active && o->drag_view == v->index) {
		double x0 = o->drag_ax < o->drag_cx ? o->drag_ax : o->drag_cx;
		double y0 = o->drag_ay < o->drag_cy ? o->drag_ay : o->drag_cy;
		double x1 = o->drag_ax < o->drag_cx ? o->drag_cx : o->drag_ax;
		double y1 = o->drag_ay < o->drag_cy ? o->drag_cy : o->drag_ay;
		int nx0 = native(x0, v->scale120), nx1 = native(x1, v->scale120);
		int ny0 = native(y0, v->scale120), ny1 = native(y1, v->scale120);
		sel = (shot_rect){ nx0, ny0, nx1 - nx0, ny1 - ny0 };
		if (sel.w > 0 && sel.h > 0) have_sel = 1;
	}

	draw_image(o, v, (float)o->dim_alpha / 255.0f, (shot_rect){ 0 });
	if (have_sel) draw_image(o, v, 0, sel);

	int thick = (2 * scale + 60) / 120;
	if (thick < 1) thick = 1;

	if (have_sel) {
		shot_rect r = sel;
		clamp_rect(&r, w, h);
		uint32_t edge = ink(&o->edge);

		float half = thick * 0.5f;
		draw_solid(o, v, r.x - half, r.y - half, r.w + thick, (float)thick, edge);
		draw_solid(o, v, r.x - half, r.y + r.h - half, r.w + thick, (float)thick, edge);
		draw_solid(o, v, r.x - half, r.y - half, (float)thick, r.h + thick, edge);
		draw_solid(o, v, r.x + r.w - half, r.y - half, (float)thick, r.h + thick, edge);
	}

	if (have_ptr) {
		uint32_t cross = (ink(&o->edge) & 0x00ffffffu) | 0xb0000000u;
		draw_solid(o, v, 0, (float)ptr.y - thick * 0.5f, (float)w, (float)thick, cross);
		draw_solid(o, v, (float)ptr.x - thick * 0.5f, 0, (float)thick, (float)h, cross);
	}

	if (have_sel) {
		shot_rect r = sel;
		clamp_rect(&r, w, h);
		char text[64];
		snprintf(text, sizeof text, "%d \xc3\x97 %d", r.w, r.h);
		int font_px = o->font_px * scale / 120;
		if (font_px < 8) font_px = 8;
		if (o->atlas_px != font_px) {
			if (o->atlas) gy_free(o->atlas);
			o->atlas = o->font_path[0] ? gy_load(o->font_path, font_px) : NULL;
			o->atlas_px = font_px;
			o->atlas_tex = 0;
		}
		if (o->atlas) {
			int tw = 0, asc = 0, desc = 0;
			text_metrics(o, text, &tw, &asc, &desc);
			int pad = (6 * scale + 60) / 120;
			if (pad < 4) pad = 4;
			int bw = tw + pad * 2, bh = asc + desc + pad * 2;
			int ax = have_ptr ? ptr.x : r.x;
			int ay = have_ptr ? ptr.y : r.y;
			int tx = ax + pad * 2, ty = ay + pad * 2;
			if (tx + bw > w) tx = ax - bw - pad * 2;
			if (ty + bh > h) ty = ay - bh - pad * 2;
			if (tx < 0) tx = 0;
			if (ty < 0) ty = 0;
			draw_solid(o, v, (float)tx, (float)ty, (float)bw, (float)bh, (ink(&o->label) & 0x00ffffffu) | 0xe0000000u);
			draw_text(o, v, tx + pad, ty + pad, text, o->text);
		}
	}

	glw_gl_check("overlay draw");
	glw_surface_swap(&o->gl, &v->gs);
	v->dirty = 0;
}

static void redraw(struct ov *o) {
	for (int i = 0; i < o->n_views; i++) {
		struct view *v = &o->views[i];
		if (!v->configured || !v->dirty) continue;
		draw_view(o, v);
	}
}

static void mark_all(struct ov *o) {
	for (int i = 0; i < o->n_views; i++) o->views[i].dirty = 1;
}

static struct view *view_for_surface(struct ov *o, struct wl_surface *surf) {
	for (int i = 0; i < o->n_views; i++)
		if (o->views[i].gs.wl == surf) return &o->views[i];
	return NULL;
}

static void set_cursor(struct ov *o) {
	glw_cursor(&o->gl, o->mode_window ? GLW_CURSOR_DEFAULT : GLW_CURSOR_CROSSHAIR);
}

static int win_native(struct view *v, const struct win *w, shot_rect *out) {
	shot_scale_rect(w->x, w->y, w->w, w->h, v->scale120, out);
	clamp_rect(out, v->img.w, v->img.h);
	return out->w > 0 && out->h > 0;
}

static int hover_at(struct ov *o, int view, int nx, int ny, shot_rect *out) {
	int best = -1;
	int best_area = 0;
	struct view *v = &o->views[view];
	for (int i = 0; i < o->n_wins; i++) {
		if (o->wins[i].output != view) continue;
		shot_rect r;
		if (!win_native(v, &o->wins[i], &r)) continue;
		if (nx < r.x || ny < r.y || nx >= r.x + r.w || ny >= r.y + r.h) continue;
		int area = r.w * r.h;
		if (best < 0 || area < best_area) {
			best = i;
			best_area = area;
			*out = r;
		}
	}
	return best;
}

static void update_hover(struct ov *o) {
	o->hover_view = -1;
	if (!o->mode_window || o->ptr_view < 0) return;
	struct view *v = &o->views[o->ptr_view];
	shot_rect p = { 0 };
	p.x = native(o->ptr_x, v->scale120);
	p.y = native(o->ptr_y, v->scale120);
	shot_rect r;
	int index = hover_at(o, o->ptr_view, p.x, p.y, &r);
	if (index >= 0) {
		o->hover_view = o->ptr_view;
		o->hover = r;
	}
}

static void finish_rect(struct ov *o, int view, shot_rect r, int window) {
	struct view *v = &o->views[view];
	clamp_rect(&r, v->img.w, v->img.h);
	if (r.w <= 0 || r.h <= 0) return;
	o->finish_view = view;
	o->finish = r;
	o->finished_window = window;
	o->done = 1;
}

static void pointer_enter(void *data, struct wl_surface *surf, uint32_t serial, double x, double y) {
	(void)serial;
	struct ov *o = data;
	struct view *v = view_for_surface(o, surf);
	if (!v) return;
	o->ptr_view = v->index;
	o->ptr_x = x;
	o->ptr_y = y;
	set_cursor(o);
	update_hover(o);
	mark_all(o);
}

static void pointer_leave(void *data, struct wl_surface *surf) {
	struct ov *o = data;
	if (o->drag_active) return;
	if (o->ptr_view >= 0 && o->views[o->ptr_view].gs.wl == surf) o->ptr_view = -1;
	o->hover_view = -1;
	mark_all(o);
}

static void pointer_motion(void *data, struct wl_surface *surf, double x, double y) {
	struct ov *o = data;
	struct view *v = view_for_surface(o, surf);
	if (!v) return;
	o->ptr_view = v->index;
	o->ptr_x = x;
	o->ptr_y = y;
	if (o->drag_active) {
		if (o->ptr_view != o->drag_view) return;
		if (x < 0) x = 0;
		if (y < 0) y = 0;
		if (x > v->lw) x = v->lw;
		if (y > v->lh) y = v->lh;
		o->ptr_x = x;
		o->ptr_y = y;
		o->drag_cx = x;
		o->drag_cy = y;
	} else if (o->mode_window) {
		update_hover(o);
	}
	mark_all(o);
}

static void pointer_button(void *data, struct wl_surface *surf, uint32_t button, int pressed, double x, double y) {
	struct ov *o = data;
	if (button != BTN_LEFT) return;
	struct view *v = view_for_surface(o, surf);
	if (!v) return;
	o->ptr_view = v->index;
	o->ptr_x = x;
	o->ptr_y = y;

	if (pressed) {
		if (o->mode_window) {
			o->win_press = 1;
			update_hover(o);
			mark_all(o);
			return;
		}
		o->drag_active = 1;
		o->drag_view = o->ptr_view;
		o->drag_ax = o->drag_cx = o->ptr_x;
		o->drag_ay = o->drag_cy = o->ptr_y;
		mark_all(o);
		return;
	}

	if (o->mode_window) {
		if (o->win_press) {
			o->win_press = 0;
			shot_rect p = { 0 };
			p.x = native(o->ptr_x, v->scale120);
			p.y = native(o->ptr_y, v->scale120);
			shot_rect r;
			int index = hover_at(o, o->ptr_view, p.x, p.y, &r);
			if (index >= 0) finish_rect(o, o->ptr_view, r, index);
		}
		return;
	}

	if (!o->drag_active || o->drag_view != o->ptr_view) return;

	double x0 = o->drag_ax < o->drag_cx ? o->drag_ax : o->drag_cx;
	double y0 = o->drag_ay < o->drag_cy ? o->drag_ay : o->drag_cy;
	double x1 = o->drag_ax < o->drag_cx ? o->drag_cx : o->drag_ax;
	double y1 = o->drag_ay < o->drag_cy ? o->drag_cy : o->drag_ay;
	int nx0 = native(x0, v->scale120), nx1 = native(x1, v->scale120);
	int ny0 = native(y0, v->scale120), ny1 = native(y1, v->scale120);
	shot_rect r = { nx0, ny0, nx1 - nx0, ny1 - ny0 };
	o->drag_active = 0;
	if (r.w > 1 && r.h > 1) finish_rect(o, o->drag_view, r, -1);
	else mark_all(o);
}

static void keyboard_key(void *data, uint32_t sym, uint32_t ch, int mods, int pressed) {
	(void)ch;
	(void)mods;
	struct ov *o = data;
	if (!pressed) return;
	if (sym == KEY_ESC) {
		o->cancelled = 1;
		o->done = 1;
	} else if (sym == KEY_SPACE && o->mode_allowed) {
		o->mode_window = !o->mode_window;
		o->drag_active = 0;
		o->win_press = 0;
		update_hover(o);
		set_cursor(o);
		mark_all(o);
	}
}

static void layer_configure(void *data, struct zwlr_layer_surface_v1 *layer, uint32_t serial, uint32_t w, uint32_t h) {
	struct view *v = data;
	zwlr_layer_surface_v1_ack_configure(layer, serial);
	if ((int)w > 0) v->lw = (int)w;
	if ((int)h > 0) v->lh = (int)h;
	v->configured = 1;
	v->dirty = 1;
}

static void layer_closed(void *data, struct zwlr_layer_surface_v1 *layer) {
	(void)layer;
	struct view *v = data;
	v->configured = 0;
}

static const struct zwlr_layer_surface_v1_listener layer_listener = {
	.configure = layer_configure,
	.closed = layer_closed,
};

static void view_scale(void *data, void *surface_data, int scale120) {
	(void)data;
	struct view *v = surface_data;
	if (scale120 > 0) v->scale120 = scale120;
}

static void reg_global(void *data, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t version) {
	struct ov *o = data;
	if (!strcmp(iface, zwlr_layer_shell_v1_interface.name))
		o->shell = wl_registry_bind(reg, name, &zwlr_layer_shell_v1_interface, version < 4 ? version : 4);
}

static glw_output *find_output(struct ov *o, const char *name) {
	for (int i = 0; i < o->gl.n_outs; i++)
		if (!strcmp(o->gl.outs[i].name, name)) return &o->gl.outs[i];
	return NULL;
}

static void view_destroy(struct ov *o, struct view *v) {
	glw_surface_destroy(&o->gl, &v->gs);
	if (v->tex && o->gl.ctx != EGL_NO_CONTEXT) glDeleteTextures(1, &v->tex);
	if (v->layer) zwlr_layer_surface_v1_destroy(v->layer);
	cap_free(&v->img);
	v->tex = 0;
	v->layer = NULL;
}

static int capture_view(struct ov *o, int index, const shot_output *req, char *err, int errlen) {
	struct view *v = &o->views[index];
	char why[128] = "";
	v->ov = o;
	v->index = index;
	snprintf(v->name, sizeof v->name, "%s", req->name);
	v->scale120 = req->scale120 > 0 ? req->scale120 : 120;
	v->lw = req->logical_w > 0 ? req->logical_w : 1;
	v->lh = req->logical_h > 0 ? req->logical_h : 1;
	if (cap_output(req->name, 0, 4000, &v->img, why, sizeof why) != 0 || v->img.transform != 0) {
		snprintf(err, errlen, "cannot capture %s%s%s", req->name, why[0] ? ": " : "", why);
		return -1;
	}
	return 0;
}

static int map_view(struct ov *o, int index) {
	struct view *v = &o->views[index];
	glw_output *out = find_output(o, v->name);
	if (!out) return -1;

	if (glw_surface_create(&o->gl, &v->gs, v) != 0) return -1;
	if (glw_surface_size(&o->gl, &v->gs, v->lw, v->lh, v->img.w, v->img.h) != 0) return -1;

	v->layer = zwlr_layer_shell_v1_get_layer_surface(o->shell, v->gs.wl, out->wl, ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY, "yudae-shot");
	if (!v->layer) return -1;
	zwlr_layer_surface_v1_set_anchor(v->layer,
		ZWLR_LAYER_SURFACE_V1_ANCHOR_TOP | ZWLR_LAYER_SURFACE_V1_ANCHOR_BOTTOM |
		ZWLR_LAYER_SURFACE_V1_ANCHOR_LEFT | ZWLR_LAYER_SURFACE_V1_ANCHOR_RIGHT);
	zwlr_layer_surface_v1_set_exclusive_zone(v->layer, -1);
	zwlr_layer_surface_v1_set_keyboard_interactivity(v->layer, ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_EXCLUSIVE);
	zwlr_layer_surface_v1_add_listener(v->layer, &layer_listener, v);
	wl_surface_commit(v->gs.wl);
	return 0;
}

static int ov_open(struct ov *o, const shot_request *req, char *err, int errlen) {
	const glw_listener listener = {
		.ctx = o,
		.enter = pointer_enter,
		.leave = pointer_leave,
		.motion = pointer_motion,
		.button = pointer_button,
		.key = keyboard_key,
		.scale = view_scale,
		.global = reg_global,
	};
	if (glw_open(&o->gl, &listener, err, errlen) != 0) return -1;
	if (!o->shell) return fail(err, errlen, "compositor lacks layer-shell");

	o->mode_allowed = req->window_mode;
	if (gl_programs(o) != 0) return fail(err, errlen, "no GLES context");
	return 0;
}

static int ov_freeze(struct ov *o, const shot_request *req, char *err, int errlen) {
	o->n_views = req->n_outputs;
	for (int i = 0; i < req->n_outputs; i++)
		if (capture_view(o, i, &req->outputs[i], err, errlen) != 0) return -1;

	for (int i = 0; i < req->n_outputs; i++)
		if (map_view(o, i) != 0) return fail(err, errlen, "cannot map an overlay");

	for (int i = 0; i < req->n_windows && o->n_wins < MAX_WINDOWS; i++) {
		const shot_window *w = &req->windows[i];
		if (w->output < 0 || w->output >= o->n_views || w->w <= 0 || w->h <= 0) continue;
		o->wins[o->n_wins++] = (struct win){ .output = w->output, .x = w->x, .y = w->y, .w = w->w, .h = w->h };
	}
	return 0;
}

static void ov_close(struct ov *o) {
	for (int i = 0; i < o->n_views; i++) view_destroy(o, &o->views[i]);
	gl_programs_free(o);
	if (o->shell) zwlr_layer_shell_v1_destroy(o->shell);
	glw_close(&o->gl);
	memset(o, 0, sizeof *o);
}

int shot_select(const shot_request *req, shot_result *out, char *err, int errlen) {
	struct ov o = { 0 };
	int rc = -1;

	memset(out, 0, sizeof *out);
	if (err && errlen > 0) err[0] = 0;
	if (!req || !req->outputs || req->n_outputs <= 0 || req->n_outputs > MAX_VIEWS) return fail(err, errlen, "no outputs");

	o.dim = req->dim;
	o.edge = req->edge;
	o.label = req->label;
	o.text = req->text;
	o.dim_alpha = req->dim_alpha < 0 ? 0 : req->dim_alpha > 255 ? 255 : req->dim_alpha;
	o.font_px = req->font_px > 0 ? req->font_px : 20;
	o.mode_window = 0;
	o.ptr_view = -1;
	o.hover_view = -1;
	o.finished_window = -1;
	o.deadline = now_ms() + (req->timeout_ms > 0 ? req->timeout_ms : 120000);
	if (req->font_path) snprintf(o.font_path, sizeof o.font_path, "%s", req->font_path);

	if (ov_open(&o, req, err, errlen) != 0) goto done;
	if (ov_freeze(&o, req, err, errlen) != 0) goto done;

	for (;;) {
		int all = 1;
		for (int i = 0; i < o.n_views; i++) if (!o.views[i].configured) all = 0;
		if (all) break;
		int left = (int)(o.deadline - now_ms());
		if (left <= 0 || glw_pump(&o.gl, left) < 0) {
			o.cancelled = 1;
			goto result;
		}
	}

	mark_all(&o);
	redraw(&o);

	while (!o.done) {
		int left = (int)(o.deadline - now_ms());
		if (left <= 0 || glw_pump(&o.gl, left) < 0) {
			o.cancelled = 1;
			break;
		}
		redraw(&o);
	}

result:
	if (o.cancelled) {
		out->cancelled = 1;
		rc = 0;
		goto done;
	}

	struct view *v = &o.views[o.finish_view];
	shot_rect r = o.finish;
	clamp_rect(&r, v->img.w, v->img.h);
	if (r.w <= 0 || r.h <= 0) {
		fail(err, errlen, "empty selection");
		goto done;
	}
	out->px = malloc((size_t)r.w * r.h * 4);
	if (!out->px) {
		fail(err, errlen, "out of memory");
		goto done;
	}
	if (shot_crop_rgba(v->img.px, v->img.w, v->img.h, r, out->px) != 0) {
		free(out->px);
		out->px = NULL;
		fail(err, errlen, "crop failed");
		goto done;
	}
	out->len = (size_t)r.w * r.h * 4;
	out->w = r.w;
	out->h = r.h;
	out->window = o.finished_window;
	snprintf(out->output, sizeof out->output, "%s", v->name);
	rc = 0;

done:
	ov_close(&o);
	if (rc != 0 && out->px) {
		free(out->px);
		out->px = NULL;
		out->len = 0;
	}
	return rc;
}

void shot_free(shot_result *r) {
	if (!r) return;
	free(r->px);
	memset(r, 0, sizeof *r);
}

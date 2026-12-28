#define _GNU_SOURCE

#include "vinput.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xkbcommon/xkbcommon.h>

#include "virtual-keyboard-unstable-v1-client-protocol.h"
#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"

#define MAX_HELD 16
#define UNITS 256.0

struct held {
	int button;
	uint32_t code;
	xkb_mod_mask_t mods;
	xkb_keysym_t sym;
};

struct state {
	struct wl_display *display;
	struct wl_seat *seat;
	struct wl_keyboard *keyboard;
	struct zwlr_virtual_pointer_manager_v1 *pointers;
	struct zwp_virtual_keyboard_manager_v1 *keyboards;
	struct zwlr_virtual_pointer_v1 *pointer;
	struct zwp_virtual_keyboard_v1 *keys;
	struct xkb_context *xkb;
	struct xkb_keymap *layout;
	struct xkb_keymap *map;
	struct held held[MAX_HELD];
	int held_count;
};

static uint32_t now_ms(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint32_t)(ts.tv_sec * 1000 + ts.tv_nsec / 1000000);
}

static void nap(int ms) {
	struct timespec ts = { ms / 1000, (long)(ms % 1000) * 1000000L };
	nanosleep(&ts, NULL);
}

static void keymap(void *data, struct wl_keyboard *keyboard, uint32_t format, int fd, uint32_t size) {
	(void)keyboard;
	struct state *s = data;
	char *text = !s->layout && format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 ? mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0) : MAP_FAILED;
	if (text != MAP_FAILED) {
		struct xkb_keymap *next = xkb_keymap_new_from_buffer(s->xkb, text, strnlen(text, size), XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
		if (next) s->layout = next;
		munmap(text, size);
	}
	close(fd);
}

static void enter(void *d, struct wl_keyboard *k, uint32_t s, struct wl_surface *f, struct wl_array *a) { (void)d, (void)k, (void)s, (void)f, (void)a; }
static void leave(void *d, struct wl_keyboard *k, uint32_t s, struct wl_surface *f) { (void)d, (void)k, (void)s, (void)f; }
static void key(void *d, struct wl_keyboard *k, uint32_t s, uint32_t t, uint32_t c, uint32_t v) { (void)d, (void)k, (void)s, (void)t, (void)c, (void)v; }
static void modifiers(void *d, struct wl_keyboard *k, uint32_t s, uint32_t a, uint32_t b, uint32_t c, uint32_t g) { (void)d, (void)k, (void)s, (void)a, (void)b, (void)c, (void)g; }
static const struct wl_keyboard_listener keyboard_listener = { .keymap = keymap, .enter = enter, .leave = leave, .key = key, .modifiers = modifiers };

static void capabilities(void *data, struct wl_seat *seat, uint32_t caps) {
	struct state *s = data;
	if (!(caps & WL_SEAT_CAPABILITY_KEYBOARD) || s->keyboard) return;
	s->keyboard = wl_seat_get_keyboard(seat);
	wl_keyboard_add_listener(s->keyboard, &keyboard_listener, s);
}
static const struct wl_seat_listener seat_listener = { .capabilities = capabilities };

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
	struct state *s = data;
	if (strcmp(interface, wl_seat_interface.name) == 0 && !s->seat) {
		s->seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
		wl_seat_add_listener(s->seat, &seat_listener, s);
	} else if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0)
		s->pointers = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, version < 2 ? version : 2);
	else if (strcmp(interface, zwp_virtual_keyboard_manager_v1_interface.name) == 0)
		s->keyboards = wl_registry_bind(registry, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
}
static void global_remove(void *data, struct wl_registry *registry, uint32_t name) { (void)data, (void)registry, (void)name; }
static const struct wl_registry_listener registry_listener = { global, global_remove };

static int find(struct xkb_keymap *map, xkb_keysym_t sym, uint32_t *code, xkb_mod_mask_t *mods) {
	for (xkb_level_index_t level = 0; level < 4; level++) {
		for (xkb_keycode_t at = xkb_keymap_min_keycode(map); at <= xkb_keymap_max_keycode(map); at++) {
			if (level >= xkb_keymap_num_levels_for_key(map, at, 0)) continue;
			const xkb_keysym_t *syms;
			if (xkb_keymap_key_get_syms_by_level(map, at, 0, level, &syms) != 1 || syms[0] != sym) continue;
			xkb_mod_mask_t masks[1] = { 0 };
			if (level > 0 && xkb_keymap_key_get_mods_for_level(map, at, 0, level, masks, 1) == 0) continue;
			*code = at - 8;
			*mods = level > 0 ? masks[0] : 0;
			return 1;
		}
	}
	return 0;
}

static xkb_keysym_t next_sym(const char **text) {
	const unsigned char *p = (const unsigned char *)*text;
	uint32_t c = p[0];
	int more = c >= 0xf0 ? 3 : c >= 0xe0 ? 2 : c >= 0xc0 ? 1 : 0;
	if (more) c &= 0x3f >> more;
	for (int i = 1; i <= more; i++) c = c << 6 | (p[i] & 0x3f);
	*text += more + 1;
	if (c == '\n') return XKB_KEY_Return;
	if (c == '\t') return XKB_KEY_Tab;
	return xkb_utf32_to_keysym(c);
}

static xkb_mod_mask_t mask_of(struct xkb_keymap *map, xkb_keysym_t sym) {
	const char *name = NULL;
	if (sym == XKB_KEY_Shift_L || sym == XKB_KEY_Shift_R) name = XKB_MOD_NAME_SHIFT;
	if (sym == XKB_KEY_Control_L || sym == XKB_KEY_Control_R) name = XKB_MOD_NAME_CTRL;
	if (sym == XKB_KEY_Alt_L || sym == XKB_KEY_Alt_R) name = XKB_MOD_NAME_ALT;
	if (sym == XKB_KEY_Super_L || sym == XKB_KEY_Super_R) name = XKB_MOD_NAME_LOGO;
	xkb_mod_index_t index = name ? xkb_keymap_mod_get_index(map, name) : XKB_MOD_INVALID;
	return index == XKB_MOD_INVALID ? 0 : 1u << index;
}

static void send_mods(struct state *s, xkb_mod_mask_t also) {
	for (int i = 0; i < s->held_count; i++) also |= s->held[i].mods;
	zwp_virtual_keyboard_v1_modifiers(s->keys, also, 0, 0, 0);
}

static int use_map(struct state *s, struct xkb_keymap *map) {
	char *text = xkb_keymap_get_as_string(map, XKB_KEYMAP_FORMAT_TEXT_V1);
	int fd = text ? memfd_create("yudae-keymap", MFD_CLOEXEC) : -1;
	size_t size = text ? strlen(text) + 1 : 0;
	int ok = fd >= 0 && write(fd, text, size) == (ssize_t)size;
	if (ok) {
		if (s->keys) zwp_virtual_keyboard_v1_destroy(s->keys);
		s->keys = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(s->keyboards, s->seat);
		zwp_virtual_keyboard_v1_keymap(s->keys, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, (uint32_t)size);
		wl_display_roundtrip(s->display);
		if (s->map != map) {
			xkb_keymap_unref(s->map);
			s->map = xkb_keymap_ref(map);
		}
	}
	if (fd >= 0) close(fd);
	free(text);
	return ok ? 0 : -1;
}

static int spare(struct xkb_keymap *map, xkb_keycode_t *from) {
	for (; *from <= xkb_keymap_max_keycode(map) && *from < 256; (*from)++)
		if (*from > 8 && xkb_keymap_key_get_name(map, *from) && xkb_keymap_num_layouts_for_key(map, *from) == 0) return 1;
	return 0;
}

static xkb_keysym_t named(const char *name) {
	return strlen(name) == 1 ? xkb_utf32_to_keysym((unsigned char)name[0]) : xkb_keysym_from_name(name, XKB_KEYSYM_CASE_INSENSITIVE);
}

static int known(struct state *s, const struct vinput_op *ops, int count) {
	uint32_t code;
	xkb_mod_mask_t mods;
	for (int i = 0; i < count; i++) {
		if (ops[i].kind == VINPUT_PRESS && !find(s->layout, named(ops[i].text), &code, &mods)) return -4;
		if (ops[i].kind != VINPUT_TEXT) continue;
		for (const char *at = ops[i].text; *at;) if (next_sym(&at) == XKB_KEY_NoSymbol) return -4;
	}
	return 0;
}

static int prepare(struct state *s, const char *text, const char **end) {
	xkb_keysym_t extra[256];
	xkb_keycode_t slot[256];
	int extras = 0, missing = 0;
	xkb_keycode_t free_code = xkb_keymap_min_keycode(s->layout);
	uint32_t code;
	xkb_mod_mask_t mods;
	const char *at = text;
	while (*at) {
		const char *next = at;
		xkb_keysym_t sym = next_sym(&next);
		int have = find(s->layout, sym, &code, &mods);
		for (int i = 0; i < extras; i++) have |= extra[i] == sym;
		if (!have) {
			if (!spare(s->layout, &free_code)) break;
			slot[extras] = free_code++;
			extra[extras++] = sym;
			missing |= !find(s->map, sym, &code, &mods);
		}
		at = next;
	}
	*end = at;
	if (at == text) return -6;
	if (!missing) return 0;
	if (s->held_count > 0) return -6;
	char *base = xkb_keymap_get_as_string(s->layout, XKB_KEYMAP_FORMAT_TEXT_V1);
	char *symbols = base ? strstr(base, "xkb_symbols") : NULL;
	char *open = symbols ? strchr(symbols, '{') : NULL;
	char *body = NULL;
	size_t size;
	FILE *out = open ? open_memstream(&body, &size) : NULL;
	int rc = -1;
	if (out) {
		fwrite(base, 1, (size_t)(open + 1 - base), out);
		for (int i = 0; i < extras; i++) {
			char name[64];
			xkb_keysym_get_name(extra[i], name, sizeof(name));
			fprintf(out, "\nkey <%s> {[%s]};", xkb_keymap_key_get_name(s->layout, slot[i]), name);
		}
		fputs(open + 1, out);
		fclose(out);
		struct xkb_keymap *map = xkb_keymap_new_from_string(s->xkb, body, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
		if (map) rc = use_map(s, map);
		xkb_keymap_unref(map);
	}
	free(body);
	free(base);
	return rc;
}

static void tap(struct state *s, uint32_t code, xkb_mod_mask_t mods) {
	if (mods) send_mods(s, mods);
	zwp_virtual_keyboard_v1_key(s->keys, now_ms(), code, WL_KEYBOARD_KEY_STATE_PRESSED);
	zwp_virtual_keyboard_v1_key(s->keys, now_ms(), code, WL_KEYBOARD_KEY_STATE_RELEASED);
	if (mods) send_mods(s, 0);
	wl_display_flush(s->display);
}

static int type(struct state *s, const char *text, vinput_guard guard, void *ctx, int op) {
	int sent = 0;
	const char *end = text;
	for (const char *at = text; *at;) {
		if (at == end) {
			if (sent > 0) nap(30);
			int rc = prepare(s, at, &end);
			if (rc != 0) return rc;
		}
		if (sent++ % 16 == 0) {
			int stop = guard ? guard(ctx, op) : 0;
			if (stop) return stop;
		}
		uint32_t code;
		xkb_mod_mask_t mods;
		if (!find(s->map, next_sym(&at), &code, &mods)) return -4;
		tap(s, code, mods);
		nap(4);
	}
	return 0;
}

static void drop(struct state *s, int index) {
	struct held was = s->held[index];
	memmove(&s->held[index], &s->held[index + 1], (size_t)(s->held_count - index - 1) * sizeof(was));
	s->held_count--;
	if (was.button) {
		zwlr_virtual_pointer_v1_button(s->pointer, now_ms(), (uint32_t)was.button, WL_POINTER_BUTTON_STATE_RELEASED);
		zwlr_virtual_pointer_v1_frame(s->pointer);
	} else {
		zwp_virtual_keyboard_v1_key(s->keys, now_ms(), was.code, WL_KEYBOARD_KEY_STATE_RELEASED);
		send_mods(s, 0);
	}
}

static int step(struct state *s, const struct vinput_op *op, struct vinput_area area, vinput_guard guard, void *ctx, int index) {
	switch (op->kind) {
	case VINPUT_MOVE:
		if (op->x < area.x || op->y < area.y || op->x >= area.x + area.w || op->y >= area.y + area.h) return -5;
		zwlr_virtual_pointer_v1_motion_absolute(s->pointer, now_ms(), (uint32_t)((op->x - area.x) * UNITS), (uint32_t)((op->y - area.y) * UNITS), (uint32_t)(area.w * UNITS), (uint32_t)(area.h * UNITS));
		zwlr_virtual_pointer_v1_frame(s->pointer);
		return 0;
	case VINPUT_BY:
		zwlr_virtual_pointer_v1_motion(s->pointer, now_ms(), wl_fixed_from_double(op->x), wl_fixed_from_double(op->y));
		zwlr_virtual_pointer_v1_frame(s->pointer);
		return 0;
	case VINPUT_DOWN:
		if (s->held_count == MAX_HELD) return -1;
		s->held[s->held_count++] = (struct held){ .button = op->value };
		zwlr_virtual_pointer_v1_button(s->pointer, now_ms(), (uint32_t)op->value, WL_POINTER_BUTTON_STATE_PRESSED);
		zwlr_virtual_pointer_v1_frame(s->pointer);
		return 0;
	case VINPUT_UP:
		for (int i = s->held_count - 1; i >= 0; i--) if (s->held[i].button == op->value) return drop(s, i), 0;
		return 0;
	case VINPUT_SCROLL:
		zwlr_virtual_pointer_v1_axis_source(s->pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
		if (op->y != 0) zwlr_virtual_pointer_v1_axis_discrete(s->pointer, now_ms(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_double(op->y * 15), (int32_t)op->y);
		if (op->x != 0) zwlr_virtual_pointer_v1_axis_discrete(s->pointer, now_ms(), WL_POINTER_AXIS_HORIZONTAL_SCROLL, wl_fixed_from_double(op->x * 15), (int32_t)op->x);
		zwlr_virtual_pointer_v1_frame(s->pointer);
		return 0;
	case VINPUT_PRESS: {
		struct held next = { .sym = named(op->text) };
		xkb_mod_mask_t level;
		if (s->held_count == MAX_HELD || !find(s->map, next.sym, &next.code, &level)) return -4;
		next.mods = level | mask_of(s->layout, next.sym);
		s->held[s->held_count++] = next;
		send_mods(s, 0);
		zwp_virtual_keyboard_v1_key(s->keys, now_ms(), next.code, WL_KEYBOARD_KEY_STATE_PRESSED);
		return 0;
	}
	case VINPUT_RELEASE: {
		xkb_keysym_t sym = named(op->text);
		for (int i = s->held_count - 1; i >= 0; i--) if (!s->held[i].button && s->held[i].sym == sym) return drop(s, i), 0;
		return 0;
	}
	case VINPUT_TEXT:
		return type(s, op->text, guard, ctx, index);
	case VINPUT_WAIT:
		for (int left = op->value; left > 0; left -= 20) {
			int stop = guard ? guard(ctx, index) : 0;
			if (stop) return stop;
			nap(left < 20 ? left : 20);
		}
		return 0;
	}
	return -1;
}

static int join(struct state *s) {
	s->display = wl_display_connect(NULL);
	if (!s->display) return -1;
	s->xkb = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
	struct wl_registry *registry = wl_display_get_registry(s->display);
	wl_registry_add_listener(registry, &registry_listener, s);
	for (int i = 0; i < 3; i++) wl_display_roundtrip(s->display);
	if (!s->xkb || !s->seat || !s->pointers || !s->keyboards) return -2;
	if (!s->layout) s->layout = xkb_keymap_new_from_names(s->xkb, NULL, XKB_KEYMAP_COMPILE_NO_FLAGS);
	return s->layout ? 0 : -1;
}

static void leave_seat(struct state *s) {
	if (!s->display) return;
	while (s->held_count > 0) drop(s, s->held_count - 1);
	wl_display_roundtrip(s->display);
	if (s->keys) zwp_virtual_keyboard_v1_destroy(s->keys);
	if (s->pointer) zwlr_virtual_pointer_v1_destroy(s->pointer);
	wl_display_roundtrip(s->display);
	xkb_keymap_unref(s->map);
	xkb_keymap_unref(s->layout);
	xkb_context_unref(s->xkb);
	wl_display_disconnect(s->display);
}

int vinput_run(const struct vinput_op *ops, int count, struct vinput_area area, vinput_guard guard, void *ctx) {
	struct state s = { 0 };
	int rc = join(&s);
	if (rc != 0) goto done;
	rc = known(&s, ops, count);
	if (rc != 0) goto done;
	rc = -1;
	s.pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(s.pointers, s.seat);
	for (int i = 0; i < count && !s.keys; i++) {
		if (ops[i].kind != VINPUT_PRESS && ops[i].kind != VINPUT_TEXT) continue;
		if (use_map(&s, s.layout) != 0) goto done;
	}
	rc = 0;
	for (int i = 0; i < count && rc == 0; i++) {
		if (guard && ops[i].kind != VINPUT_WAIT) rc = guard(ctx, i);
		if (rc == 0) rc = step(&s, &ops[i], area, guard, ctx, i);
		if (wl_display_roundtrip(s.display) < 0 && rc == 0) rc = -3;
	}
done:
	leave_seat(&s);
	return rc;
}

struct vinput {
	struct state s;
	struct xkb_state *mods;
	uint8_t down[256];
};

static void tell_mods(struct vinput *v) {
	zwp_virtual_keyboard_v1_modifiers(v->s.keys, xkb_state_serialize_mods(v->mods, XKB_STATE_MODS_DEPRESSED), xkb_state_serialize_mods(v->mods, XKB_STATE_MODS_LATCHED), xkb_state_serialize_mods(v->mods, XKB_STATE_MODS_LOCKED), xkb_state_serialize_layout(v->mods, XKB_STATE_LAYOUT_EFFECTIVE));
}

static int sent(struct vinput *v) {
	return wl_display_roundtrip(v->s.display) < 0 ? -3 : 0;
}

struct vinput *vinput_open(int *why) {
	struct vinput *v = calloc(1, sizeof(*v));
	if (!v) return NULL;
	*why = join(&v->s);
	if (*why == 0) {
		v->s.pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(v->s.pointers, v->s.seat);
		if (use_map(&v->s, v->s.layout) != 0) *why = -1;
		v->mods = xkb_state_new(v->s.layout);
		if (!v->mods) *why = -1;
	}
	if (*why == 0) return v;
	vinput_close(v);
	return NULL;
}

int vinput_key(struct vinput *v, uint32_t code, int down) {
	if (code >= sizeof(v->down) || v->down[code] == !!down) return 0;
	v->down[code] = !!down;
	zwp_virtual_keyboard_v1_key(v->s.keys, now_ms(), code, down ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED);
	if (xkb_state_update_key(v->mods, code + 8, down ? XKB_KEY_DOWN : XKB_KEY_UP)) tell_mods(v);
	return sent(v);
}

int vinput_button(struct vinput *v, uint32_t button, int down) {
	struct vinput_op op = { .kind = down ? VINPUT_DOWN : VINPUT_UP, .value = (int32_t)button };
	int rc = step(&v->s, &op, (struct vinput_area){ 0 }, NULL, NULL, 0);
	return rc ? rc : sent(v);
}

int vinput_point(struct vinput *v, double x, double y, struct vinput_area area) {
	struct vinput_op op = { .kind = VINPUT_MOVE, .x = x, .y = y };
	int rc = step(&v->s, &op, area, NULL, NULL, 0);
	return rc ? rc : sent(v);
}

int vinput_wheel(struct vinput *v, double x, double y) {
	zwlr_virtual_pointer_v1_axis_source(v->s.pointer, WL_POINTER_AXIS_SOURCE_CONTINUOUS);
	if (y != 0) zwlr_virtual_pointer_v1_axis(v->s.pointer, now_ms(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_double(y));
	if (x != 0) zwlr_virtual_pointer_v1_axis(v->s.pointer, now_ms(), WL_POINTER_AXIS_HORIZONTAL_SCROLL, wl_fixed_from_double(x));
	zwlr_virtual_pointer_v1_frame(v->s.pointer);
	return sent(v);
}

int vinput_release(struct vinput *v) {
	for (uint32_t code = 0; code < sizeof(v->down); code++) vinput_key(v, code, 0);
	while (v->s.held_count > 0) drop(&v->s, v->s.held_count - 1);
	return sent(v);
}

void vinput_close(struct vinput *v) {
	if (v->mods) vinput_release(v);
	leave_seat(&v->s);
	xkb_state_unref(v->mods);
	free(v);
}

#define _POSIX_C_SOURCE 200809L

#include <string.h>
#include <time.h>
#include <wayland-client.h>

#include "vpointer.h"
#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"

struct state {
	struct wl_seat *seat;
	struct zwlr_virtual_pointer_manager_v1 *manager;
};

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
	struct state *state = data;
	if (strcmp(interface, wl_seat_interface.name) == 0 && !state->seat)
		state->seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
	else if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0)
		state->manager = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, version < 2 ? version : 2);
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
	(void)data;
	(void)registry;
	(void)name;
}

static const struct wl_registry_listener registry_listener = { global, global_remove };

static uint32_t now_ms(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint32_t)(ts.tv_sec * 1000 + ts.tv_nsec / 1000000);
}

static void pause_ms(int ms) {
	if (ms <= 0) return;
	struct timespec ts = { ms / 1000, (long)(ms % 1000) * 1000000L };
	nanosleep(&ts, NULL);
}

int vpointer_run(const struct vpointer_op *ops, int count, uint32_t width, uint32_t height) {
	struct wl_display *display = wl_display_connect(NULL);
	if (!display) return -1;

	struct state state = { 0 };
	struct wl_registry *registry = wl_display_get_registry(display);
	wl_registry_add_listener(registry, &registry_listener, &state);
	wl_display_roundtrip(display);

	if (!state.manager) {
		wl_display_disconnect(display);
		return -2;
	}

	struct zwlr_virtual_pointer_v1 *pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(state.manager, state.seat);
	wl_display_roundtrip(display);

	for (int i = 0; i < count; i++) {
		const struct vpointer_op *op = &ops[i];
		uint32_t time = now_ms();

		switch (op->kind) {
		case VPOINTER_MOVE:
			zwlr_virtual_pointer_v1_motion_absolute(pointer, time, (uint32_t)op->x, (uint32_t)op->y, width, height);
			break;
		case VPOINTER_DOWN:
		case VPOINTER_UP:
			zwlr_virtual_pointer_v1_button(pointer, time, (uint32_t)op->value, op->kind == VPOINTER_DOWN ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
			break;
		case VPOINTER_SCROLL:
			zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
			zwlr_virtual_pointer_v1_axis_discrete(pointer, time, WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_int(op->value * 15), op->value);
			break;
		case VPOINTER_WAIT:
			break;
		}

		if (op->kind != VPOINTER_WAIT) zwlr_virtual_pointer_v1_frame(pointer);
		wl_display_flush(display);
		pause_ms(op->kind == VPOINTER_WAIT ? op->value : 0);
	}

	wl_display_roundtrip(display);
	zwlr_virtual_pointer_v1_destroy(pointer);
	zwlr_virtual_pointer_manager_v1_destroy(state.manager);
	if (state.seat) wl_seat_destroy(state.seat);
	wl_registry_destroy(registry);
	wl_display_roundtrip(display);
	wl_display_disconnect(display);
	return 0;
}

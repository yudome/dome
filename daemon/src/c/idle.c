#include "idle.h"
#include "wl.h"

#include <stdlib.h>
#include <string.h>

#include <wayland-client.h>

#include "ext-idle-notify-v1-client-protocol.h"

struct slot {
	struct idle_watch *watch;
	struct ext_idle_notification_v1 *notice;
	uint32_t timeout;
	int number;
};

struct idle_watch {
	struct wl_display *display;
	struct wl_seat *seat;
	struct ext_idle_notifier_v1 *notifier;
	struct slot slots[IDLE_SLOTS];
	idle_fn fn;
	void *ctx;
};

static void registry_global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
	struct idle_watch *watch = data;
	(void)version;
	if (!watch->seat && !strcmp(interface, wl_seat_interface.name))
		watch->seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
	else if (!watch->notifier && !strcmp(interface, ext_idle_notifier_v1_interface.name))
		watch->notifier = wl_registry_bind(registry, name, &ext_idle_notifier_v1_interface, 1);
}

static void registry_gone(void *data, struct wl_registry *registry, uint32_t name) {
	(void)data;
	(void)registry;
	(void)name;
}

static const struct wl_registry_listener registry_listener = { registry_global, registry_gone };

static void on_idled(void *data, struct ext_idle_notification_v1 *notice) {
	struct slot *slot = data;
	(void)notice;
	slot->watch->fn(slot->watch->ctx, slot->number);
}

static void on_resumed(void *data, struct ext_idle_notification_v1 *notice) {
	(void)data;
	(void)notice;
}

static const struct ext_idle_notification_v1_listener notice_listener = { on_idled, on_resumed };

struct idle_watch *idle_open(void *ctx, idle_fn fn) {
	struct idle_watch *watch = calloc(1, sizeof *watch);
	if (!watch) return NULL;
	watch->ctx = ctx;
	watch->fn = fn;
	watch->display = wl_connect_any();
	if (!watch->display) {
		free(watch);
		return NULL;
	}
	struct wl_registry *registry = wl_display_get_registry(watch->display);
	wl_registry_add_listener(registry, &registry_listener, watch);
	int ready = wl_roundtrip(watch->display, 5000);
	wl_registry_destroy(registry);
	if (ready < 0 || !watch->seat || !watch->notifier) {
		idle_close(watch);
		return NULL;
	}
	return watch;
}

void idle_set(struct idle_watch *watch, int number, uint32_t timeout_ms) {
	struct slot *slot = &watch->slots[number];
	if (slot->timeout == timeout_ms) return;
	if (slot->notice) ext_idle_notification_v1_destroy(slot->notice);
	*slot = (struct slot){ .watch = watch, .timeout = timeout_ms, .number = number };
	if (!timeout_ms) return;
	slot->notice = ext_idle_notifier_v1_get_idle_notification(watch->notifier, timeout_ms, watch->seat);
	ext_idle_notification_v1_add_listener(slot->notice, &notice_listener, slot);
}

int idle_wait(struct idle_watch *watch, int timeout_ms) {
	wl_pump(watch->display, timeout_ms);
	return wl_display_get_error(watch->display) ? -1 : 0;
}

void idle_close(struct idle_watch *watch) {
	for (int i = 0; i < IDLE_SLOTS; i++)
		if (watch->slots[i].notice) ext_idle_notification_v1_destroy(watch->slots[i].notice);
	if (watch->notifier) ext_idle_notifier_v1_destroy(watch->notifier);
	if (watch->seat) wl_seat_destroy(watch->seat);
	wl_display_disconnect(watch->display);
	free(watch);
}

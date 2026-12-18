#define _GNU_SOURCE

#include <errno.h>
#include <stdarg.h>
#include <fcntl.h>
#include <linux/input-event-codes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>
#include <xkbcommon/xkbcommon.h>

#include "xdg-shell-client-protocol.h"

#define MAX_SEATS 16

static uint64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static void log_line(const char *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    vprintf(fmt, args);
    va_end(args);
    putchar('\n');
    fflush(stdout);
}

struct Seat {
    struct wl_seat *wl_seat;
    uint32_t global_name;
    char name[64];
    struct wl_pointer *pointer;
    struct wl_keyboard *keyboard;
    struct xkb_context *xkb_ctx;
    struct xkb_keymap *xkb_keymap;
    struct xkb_state *xkb_state;
    uint32_t caps;
    int have_caps;
    int have_name;
    double pointer_x;
    double pointer_y;
    int have_pointer;
};

static struct Seat seats[MAX_SEATS];
static int seat_count = 0;
static const char *g_app_class = "lupa-bench-target";
static int g_default_only = 0;

static const char *seat_label(struct Seat *seat) {
    return seat->name[0] ? seat->name : "seat";
}

static void pointer_handle_enter(void *data, struct wl_pointer *pointer, uint32_t serial,
                                 struct wl_surface *surface, wl_fixed_t sx, wl_fixed_t sy) {
    struct Seat *seat = data;
    (void)pointer;
    (void)serial;
    (void)surface;
    seat->pointer_x = wl_fixed_to_double(sx);
    seat->pointer_y = wl_fixed_to_double(sy);
    seat->have_pointer = 1;
    log_line("P_ENTER %llu %s %.3f %.3f", (unsigned long long)now_ns(), seat_label(seat),
             seat->pointer_x, seat->pointer_y);
}

static void pointer_handle_leave(void *data, struct wl_pointer *pointer, uint32_t serial,
                                 struct wl_surface *surface) {
    struct Seat *seat = data;
    (void)pointer;
    (void)serial;
    (void)surface;
    seat->have_pointer = 0;
    log_line("P_LEAVE %llu %s", (unsigned long long)now_ns(), seat_label(seat));
}

static void pointer_handle_motion(void *data, struct wl_pointer *pointer, uint32_t time,
                                  wl_fixed_t sx, wl_fixed_t sy) {
    struct Seat *seat = data;
    (void)pointer;
    (void)time;
    seat->pointer_x = wl_fixed_to_double(sx);
    seat->pointer_y = wl_fixed_to_double(sy);
    seat->have_pointer = 1;
    log_line("P_MOTION %llu %s %.3f %.3f", (unsigned long long)now_ns(), seat_label(seat),
             seat->pointer_x, seat->pointer_y);
}

static void pointer_handle_button(void *data, struct wl_pointer *pointer, uint32_t serial,
                                  uint32_t time, uint32_t button, uint32_t state) {
    struct Seat *seat = data;
    (void)pointer;
    (void)serial;
    (void)time;
    log_line("P_BUTTON %llu %s %u %u %.3f %.3f", (unsigned long long)now_ns(), seat_label(seat),
             button, state, seat->pointer_x, seat->pointer_y);
}

static void pointer_handle_axis(void *data, struct wl_pointer *pointer, uint32_t time,
                                uint32_t axis, wl_fixed_t value) {
    struct Seat *seat = data;
    (void)pointer;
    (void)time;
    log_line("P_AXIS %llu %s %u %.4f", (unsigned long long)now_ns(), seat_label(seat), axis,
             wl_fixed_to_double(value));
}

static void pointer_handle_frame(void *data, struct wl_pointer *pointer) {
    (void)data;
    (void)pointer;
}

static void pointer_handle_axis_source(void *data, struct wl_pointer *pointer, uint32_t source) {
    (void)data;
    (void)pointer;
    (void)source;
}

static void pointer_handle_axis_stop(void *data, struct wl_pointer *pointer, uint32_t time,
                                     uint32_t axis) {
    (void)data;
    (void)pointer;
    (void)time;
    (void)axis;
}

static void pointer_handle_axis_discrete(void *data, struct wl_pointer *pointer, uint32_t axis,
                                         int32_t discrete) {
    struct Seat *seat = data;
    (void)pointer;
    log_line("P_AXIS_DISCRETE %llu %s %u %d", (unsigned long long)now_ns(), seat_label(seat),
             axis, discrete);
}

static const struct wl_pointer_listener pointer_listener = {
    .enter = pointer_handle_enter,
    .leave = pointer_handle_leave,
    .motion = pointer_handle_motion,
    .button = pointer_handle_button,
    .axis = pointer_handle_axis,
    .frame = pointer_handle_frame,
    .axis_source = pointer_handle_axis_source,
    .axis_stop = pointer_handle_axis_stop,
    .axis_discrete = pointer_handle_axis_discrete,
};

static uint32_t mods_mask(struct Seat *seat, xkb_keycode_t kc, uint32_t state) {
    if (!seat->xkb_state)
        return 0;
    xkb_state_update_key(seat->xkb_state, kc, state ? XKB_KEY_DOWN : XKB_KEY_UP);
    uint32_t mask = 0;
    if (xkb_state_mod_name_is_active(seat->xkb_state, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_EFFECTIVE))
        mask |= 1;
    if (xkb_state_mod_name_is_active(seat->xkb_state, XKB_MOD_NAME_CTRL, XKB_STATE_MODS_EFFECTIVE))
        mask |= 2;
    if (xkb_state_mod_name_is_active(seat->xkb_state, XKB_MOD_NAME_ALT, XKB_STATE_MODS_EFFECTIVE))
        mask |= 4;
    if (xkb_state_mod_name_is_active(seat->xkb_state, XKB_MOD_NAME_LOGO, XKB_STATE_MODS_EFFECTIVE))
        mask |= 8;
    return mask;
}

static void keyboard_handle_keymap(void *data, struct wl_keyboard *keyboard, uint32_t format,
                                   int32_t fd, uint32_t size) {
    struct Seat *seat = data;
    (void)keyboard;
    if (format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1) {
        close(fd);
        log_line("K_MAP %llu %s 0", (unsigned long long)now_ns(), seat_label(seat));
        return;
    }
    void *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
    close(fd);
    if (map == MAP_FAILED) {
        log_line("K_MAP %llu %s 0", (unsigned long long)now_ns(), seat_label(seat));
        return;
    }
    if (!seat->xkb_ctx)
        seat->xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    struct xkb_keymap *keymap = xkb_keymap_new_from_string(
        seat->xkb_ctx, map, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
    munmap(map, size);
    if (!keymap) {
        log_line("K_MAP %llu %s 0", (unsigned long long)now_ns(), seat_label(seat));
        return;
    }
    if (seat->xkb_state)
        xkb_state_unref(seat->xkb_state);
    if (seat->xkb_keymap)
        xkb_keymap_unref(seat->xkb_keymap);
    seat->xkb_keymap = keymap;
    seat->xkb_state = xkb_state_new(keymap);
    log_line("K_MAP %llu %s 1", (unsigned long long)now_ns(), seat_label(seat));
}

static void keyboard_handle_enter(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                                  struct wl_surface *surface, struct wl_array *keys) {
    struct Seat *seat = data;
    (void)keyboard;
    (void)serial;
    (void)surface;
    (void)keys;
    log_line("K_ENTER %llu %s", (unsigned long long)now_ns(), seat_label(seat));
}

static void keyboard_handle_leave(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                                  struct wl_surface *surface) {
    struct Seat *seat = data;
    (void)keyboard;
    (void)serial;
    (void)surface;
    log_line("K_LEAVE %llu %s", (unsigned long long)now_ns(), seat_label(seat));
}

static void keyboard_handle_key(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                                uint32_t time, uint32_t key, uint32_t state) {
    struct Seat *seat = data;
    (void)keyboard;
    (void)serial;
    (void)time;
    xkb_keycode_t kc = key + 8;
    uint32_t mods = mods_mask(seat, kc, state);
    char utf8[64];
    size_t len = 0;
    if (seat->xkb_state)
        len = xkb_state_key_get_utf8(seat->xkb_state, kc, utf8, sizeof(utf8));
    char hex[128];
    hex[0] = 0;
    for (size_t i = 0; i < len && i * 2 + 2 < sizeof(hex); ++i)
        snprintf(hex + i * 2, 3, "%02x", (unsigned char)utf8[i]);
    log_line("K_KEY %llu %s %u %u %u %s", (unsigned long long)now_ns(), seat_label(seat), key,
             state, mods, hex);
}

static void keyboard_handle_modifiers(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                                      uint32_t depressed, uint32_t latched, uint32_t locked,
                                      uint32_t group) {
    struct Seat *seat = data;
    (void)keyboard;
    (void)serial;
    (void)group;
    if (seat->xkb_state)
        xkb_state_update_mask(seat->xkb_state, depressed, latched, locked, 0, 0, 0);
}

static void keyboard_handle_repeat_info(void *data, struct wl_keyboard *keyboard, int32_t rate,
                                        int32_t delay) {
    (void)data;
    (void)keyboard;
    (void)rate;
    (void)delay;
}

static const struct wl_keyboard_listener keyboard_listener = {
    .keymap = keyboard_handle_keymap,
    .enter = keyboard_handle_enter,
    .leave = keyboard_handle_leave,
    .key = keyboard_handle_key,
    .modifiers = keyboard_handle_modifiers,
    .repeat_info = keyboard_handle_repeat_info,
};

static void seat_apply(struct Seat *seat) {
    if (!seat->have_caps)
        return;
    if (g_default_only && !seat->have_name)
        return;
    if (g_default_only && strncmp(seat->name, "lupa-", 5) == 0)
        return;
    if ((seat->caps & WL_SEAT_CAPABILITY_POINTER) && !seat->pointer) {
        seat->pointer = wl_seat_get_pointer(seat->wl_seat);
        wl_pointer_add_listener(seat->pointer, &pointer_listener, seat);
    }
    if ((seat->caps & WL_SEAT_CAPABILITY_KEYBOARD) && !seat->keyboard) {
        seat->keyboard = wl_seat_get_keyboard(seat->wl_seat);
        wl_keyboard_add_listener(seat->keyboard, &keyboard_listener, seat);
    }
}

static void seat_handle_capabilities(void *data, struct wl_seat *wl_seat, uint32_t caps) {
    struct Seat *seat = data;
    (void)wl_seat;
    seat->caps = caps;
    seat->have_caps = 1;
    seat_apply(seat);
}

static void seat_handle_name(void *data, struct wl_seat *wl_seat, const char *name) {
    struct Seat *seat = data;
    (void)wl_seat;
    snprintf(seat->name, sizeof(seat->name), "%s", name ? name : "");
    seat->have_name = 1;
    seat_apply(seat);
}

static const struct wl_seat_listener seat_listener = {
    .capabilities = seat_handle_capabilities,
    .name = seat_handle_name,
};

struct App {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct xdg_wm_base *wm_base;
    struct wl_surface *surface;
    struct xdg_surface *xdg_surface;
    struct xdg_toplevel *toplevel;
    struct wl_buffer *buffer;
    void *buffer_data;
    size_t buffer_size;
    int width;
    int height;
    int pending_width;
    int pending_height;
    int configured;
    int ready_printed;
};

static struct App app;

static void wm_base_ping(void *data, struct xdg_wm_base *base, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(base, serial);
}

static const struct xdg_wm_base_listener wm_base_listener = {
    .ping = wm_base_ping,
};

static void frame_done(void *data, struct wl_callback *callback, uint32_t time_ms) {
    struct App *a = data;
    (void)time_ms;
    wl_callback_destroy(callback);
    log_line("READY %llu %d %d", (unsigned long long)now_ns(), a->width, a->height);
    a->ready_printed = 1;
}

static const struct wl_callback_listener frame_listener = {
    .done = frame_done,
};

static int create_shm_buffer(struct App *a, int width, int height) {
    int stride = width * 4;
    int size = stride * height;
    int fd = (int)syscall(SYS_memfd_create, "lupa-target-buffer", 0);
    if (fd < 0)
        return -1;
    if (ftruncate(fd, size) < 0) {
        close(fd);
        return -1;
    }
    void *data = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (data == MAP_FAILED) {
        close(fd);
        return -1;
    }
    uint32_t *px = data;
    for (int i = 0; i < width * height; ++i)
        px[i] = 0xff20242a;
    struct wl_shm_pool *pool = wl_shm_create_pool(a->shm, fd, size);
    struct wl_buffer *buffer =
        wl_shm_pool_create_buffer(pool, 0, width, height, stride, WL_SHM_FORMAT_XRGB8888);
    wl_shm_pool_destroy(pool);
    close(fd);
    a->buffer = buffer;
    a->buffer_data = data;
    a->buffer_size = size;
    a->width = width;
    a->height = height;
    return 0;
}

static void redraw(struct App *a) {
    if (a->width <= 0 || a->height <= 0)
        return;
    wl_surface_attach(a->surface, a->buffer, 0, 0);
    wl_surface_damage_buffer(a->surface, 0, 0, a->width, a->height);
    struct wl_callback *callback = wl_surface_frame(a->surface);
    wl_callback_add_listener(callback, &frame_listener, a);
    wl_surface_commit(a->surface);
}

static void xdg_surface_configure(void *data, struct xdg_surface *xdg_surface, uint32_t serial) {
    struct App *a = data;
    xdg_surface_ack_configure(xdg_surface, serial);
    int w = a->pending_width > 0 ? a->pending_width : a->width;
    int h = a->pending_height > 0 ? a->pending_height : a->height;
    if (w <= 0)
        w = 512;
    if (h <= 0)
        h = 512;
    if (create_shm_buffer(a, w, h) == 0) {
        log_line("SURFACE %llu %d %d", (unsigned long long)now_ns(), w, h);
        redraw(a);
    }
}

static const struct xdg_surface_listener xdg_surface_listener = {
    .configure = xdg_surface_configure,
};

static void toplevel_configure(void *data, struct xdg_toplevel *toplevel, int32_t width,
                               int32_t height, struct wl_array *states) {
    struct App *a = data;
    (void)toplevel;
    (void)states;
    if (width > 0)
        a->pending_width = width;
    if (height > 0)
        a->pending_height = height;
}

static void toplevel_close(void *data, struct xdg_toplevel *toplevel) {
    (void)data;
    (void)toplevel;
    exit(0);
}

static const struct xdg_toplevel_listener toplevel_listener = {
    .configure = toplevel_configure,
    .close = toplevel_close,
};

static void global_add(void *data, struct wl_registry *registry, uint32_t name, const char *iface,
                       uint32_t version) {
    struct App *a = data;
    if (strcmp(iface, wl_compositor_interface.name) == 0) {
        a->compositor = wl_registry_bind(registry, name, &wl_compositor_interface,
                                         version < 4 ? version : 4);
    } else if (strcmp(iface, wl_shm_interface.name) == 0) {
        a->shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    } else if (strcmp(iface, xdg_wm_base_interface.name) == 0) {
        a->wm_base = wl_registry_bind(registry, name, &xdg_wm_base_interface,
                                      version < 2 ? version : 2);
        xdg_wm_base_add_listener(a->wm_base, &wm_base_listener, a);
    } else if (strcmp(iface, wl_seat_interface.name) == 0 && seat_count < MAX_SEATS) {
        struct Seat *seat = &seats[seat_count++];
        memset(seat, 0, sizeof(*seat));
        seat->global_name = name;
        uint32_t bind_version = version < 7 ? version : 7;
        seat->wl_seat = wl_registry_bind(registry, name, &wl_seat_interface, bind_version);
        wl_seat_add_listener(seat->wl_seat, &seat_listener, seat);
    }
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = {
    .global = global_add,
    .global_remove = global_remove,
};

int main(int argc, char **argv) {
    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--default-seat-only") == 0) {
            g_default_only = 1;
        } else if (strcmp(argv[i], "--class") == 0 && i + 1 < argc) {
            g_app_class = argv[++i];
        }
    }
    memset(&app, 0, sizeof(app));
    app.width = 512;
    app.height = 512;
    app.display = wl_display_connect(NULL);
    if (!app.display) {
        fprintf(stderr, "wl_display_connect failed\n");
        return 1;
    }
    app.registry = wl_display_get_registry(app.display);
    wl_registry_add_listener(app.registry, &registry_listener, &app);
    wl_display_roundtrip(app.display);
    if (!app.compositor || !app.shm || !app.wm_base) {
        fprintf(stderr, "missing globals\n");
        return 1;
    }
    app.surface = wl_compositor_create_surface(app.compositor);
    app.xdg_surface = xdg_wm_base_get_xdg_surface(app.wm_base, app.surface);
    xdg_surface_add_listener(app.xdg_surface, &xdg_surface_listener, &app);
    app.toplevel = xdg_surface_get_toplevel(app.xdg_surface);
    xdg_toplevel_add_listener(app.toplevel, &toplevel_listener, &app);
    xdg_toplevel_set_title(app.toplevel, g_app_class);
    xdg_toplevel_set_app_id(app.toplevel, g_app_class);
    wl_surface_commit(app.surface);
    while (1) {
        wl_display_dispatch(app.display);
    }
    return 0;
}

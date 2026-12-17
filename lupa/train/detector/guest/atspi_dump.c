#include <atspi/atspi.h>
#include <stdio.h>
#include <string.h>

static void esc(const char *s) {
    if (!s) return;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        switch (*p) {
        case '"': fputs("\\\"", stdout); break;
        case '\\': fputs("\\\\", stdout); break;
        case '\n': fputs("\\n", stdout); break;
        case '\r': fputs("\\r", stdout); break;
        case '\t': fputs("\\t", stdout); break;
        default:
            if (*p < 0x20) printf("\\u%04x", *p);
            else putchar(*p);
        }
    }
}

static int node_limit = 8000;
static int node_count = 0;

static void dump(AtspiAccessible *acc, int depth) {
    if (!acc || depth > 24 || node_count >= node_limit) return;
    node_count++;
    GError *err = NULL;
    gchar *role = atspi_accessible_get_role_name(acc, &err);
    if (err) { g_clear_error(&err); }
    gchar *name = atspi_accessible_get_name(acc, &err);
    if (err) { g_clear_error(&err); }
    gboolean showing = FALSE, visible = FALSE, enabled = FALSE, focused = FALSE;
    AtspiStateSet *ss = atspi_accessible_get_state_set(acc);
    if (ss) {
        showing = atspi_state_set_contains(ss, ATSPI_STATE_SHOWING);
        visible = atspi_state_set_contains(ss, ATSPI_STATE_VISIBLE);
        enabled = atspi_state_set_contains(ss, ATSPI_STATE_ENABLED);
        focused = atspi_state_set_contains(ss, ATSPI_STATE_FOCUSED);
        g_object_unref(ss);
    }
    int x = 0, y = 0, w = 0, h = 0;
    AtspiComponent *comp = atspi_accessible_get_component_iface(acc);
    if (comp) {
        AtspiRect *r = atspi_component_get_extents(comp, ATSPI_COORD_TYPE_SCREEN, &err);
        if (r) {
            x = r->x; y = r->y; w = r->width; h = r->height;
            g_free(r);
        }
        if (err) g_clear_error(&err);
        g_object_unref(comp);
    }
    printf("{\"role\":\"");
    esc(role ? role : "");
    printf("\",\"name\":\"");
    esc(name ? name : "");
    printf("\",\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d,\"showing\":%s,\"visible\":%s,\"enabled\":%s,\"focused\":%s,\"children\":[",
           x, y, w, h, showing ? "true" : "false", visible ? "true" : "false",
           enabled ? "true" : "false", focused ? "true" : "false");
    g_free(role);
    g_free(name);
    gint n = atspi_accessible_get_child_count(acc, &err);
    if (err) { g_clear_error(&err); n = 0; }
    for (gint i = 0; i < n && node_count < node_limit; i++) {
        AtspiAccessible *child = atspi_accessible_get_child_at_index(acc, i, &err);
        if (err) { g_clear_error(&err); continue; }
        if (child) {
            if (i > 0) putchar(',');
            dump(child, depth + 1);
            g_object_unref(child);
        }
    }
    fputs("]}", stdout);
}

int main(void) {
    atspi_init();
    AtspiAccessible *desktop = atspi_get_desktop(0);
    if (!desktop) {
        puts("{\"apps\":[]}");
        return 0;
    }
    fputs("{\"apps\":[", stdout);
    gint n = atspi_accessible_get_child_count(desktop, NULL);
    int first = 1;
    for (gint i = 0; i < n; i++) {
        AtspiAccessible *app = atspi_accessible_get_child_at_index(desktop, i, NULL);
        if (!app) continue;
        if (!first) putchar(',');
        first = 0;
        GError *err = NULL;
        gchar *name = atspi_accessible_get_name(app, &err);
        if (err) g_clear_error(&err);
        guint pid = atspi_accessible_get_process_id(app, NULL);
        printf("{\"pid\":%u,\"name\":\"", pid);
        esc(name ? name : "");
        fputs("\",\"children\":[", stdout);
        gint cn = atspi_accessible_get_child_count(app, NULL);
        int cfirst = 1;
        for (gint j = 0; j < cn; j++) {
            AtspiAccessible *frame = atspi_accessible_get_child_at_index(app, j, NULL);
            if (!frame) continue;
            if (!cfirst) putchar(',');
            cfirst = 0;
            dump(frame, 1);
            g_object_unref(frame);
        }
        fputs("]}", stdout);
        g_free(name);
        g_object_unref(app);
    }
    fputs("]}\n", stdout);
    g_object_unref(desktop);
    atspi_exit();
    return 0;
}

#include "xdg.h"

#include <gio/gdesktopappinfo.h>
#include <gio/gio.h>
#include <stdio.h>
#include <string.h>

int yudae_xdg_type(const char *path, char *out, size_t len) {
	GFile *file = g_file_new_for_path(path);
	GFileInfo *info = g_file_query_info(file, G_FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE, G_FILE_QUERY_INFO_NONE, NULL, NULL);
	g_object_unref(file);
	if (info == NULL) return -1;
	const char *type = g_file_info_get_content_type(info);
	int written = type == NULL ? -1 : snprintf(out, len, "%s", type);
	g_object_unref(info);
	return written < 0 || (size_t)written >= len ? -1 : written;
}

static size_t append(char *out, size_t len, size_t at, GAppInfo *app) {
	const char *id = g_app_info_get_id(app);
	const char *name = g_app_info_get_display_name(app);
	if (id == NULL || name == NULL || strpbrk(name, "\t\n") != NULL) return at;
	int written = snprintf(out + at, len - at, "%s\t%s\n", id, name);
	if (written < 0 || (size_t)written >= len - at) {
		out[at] = '\0';
		return at;
	}
	return at + (size_t)written;
}

int yudae_xdg_handlers(const char *type, char *out, size_t len) {
	size_t at = 0;
	out[0] = '\0';
	GAppInfo *chosen = g_app_info_get_default_for_type(type, FALSE);
	if (chosen != NULL) at = append(out, len, at, chosen);
	if (at == 0) at = (size_t)snprintf(out, len, "\t\n");
	GList *all = g_app_info_get_all_for_type(type);
	for (GList *item = all; item != NULL; item = item->next) {
		if (chosen == NULL || !g_app_info_equal(chosen, item->data)) at = append(out, len, at, item->data);
	}
	g_list_free_full(all, g_object_unref);
	if (chosen != NULL) g_object_unref(chosen);
	return (int)at;
}

int yudae_xdg_set_default(const char *type, const char *id) {
	GDesktopAppInfo *app = g_desktop_app_info_new(id);
	if (app == NULL) return -1;
	gboolean done = g_app_info_set_as_default_for_type(G_APP_INFO(app), type, NULL);
	g_object_unref(app);
	return done ? 0 : -1;
}

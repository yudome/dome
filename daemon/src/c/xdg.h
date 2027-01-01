#pragma once
#include <stddef.h>

int dome_xdg_type(const char *path, char *out, size_t len);
int dome_xdg_handlers(const char *type, char *out, size_t len);
int dome_xdg_set_default(const char *type, const char *id);

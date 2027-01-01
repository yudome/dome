#pragma once
#include <stddef.h>

int yudae_xdg_type(const char *path, char *out, size_t len);
int yudae_mime_guess(const char *name, const unsigned char *data, size_t len, char *out, size_t out_len);
int yudae_mime_icons(const char *type, char *out, size_t out_len);
int yudae_xdg_handlers(const char *type, char *out, size_t len);
int yudae_xdg_set_default(const char *type, const char *id);

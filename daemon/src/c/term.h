#pragma once

#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

#define TM_DEFAULT_BG 0xFFFFFFFFu

typedef struct tm_term tm_term;

int tm_spawn(const char *const *argv, const char *const *envp, const char *cwd, int cols, int rows, pid_t *pid);
int tm_winsize(int fd, int cols, int rows);

tm_term *tm_new(int cols, int rows, int fd);
void tm_free(tm_term *term);
void tm_resize(tm_term *term, int cols, int rows);
void tm_feed(tm_term *term, const char *bytes, size_t len);
int tm_take_damage(tm_term *term);
void tm_cells(tm_term *term, uint32_t *out, uint32_t fg, uint32_t bg);

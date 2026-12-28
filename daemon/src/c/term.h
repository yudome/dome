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

#define TM_PLAIN 0xFFFFFFFFu

typedef struct {
	char text[60];
	uint32_t len;
	uint32_t front, back;
	uint16_t style;
	uint16_t width;
} tm_glyph;

typedef struct {
	int x, y, shown;
	uint64_t at, total;
	const char *title;
	size_t title_len;
} tm_view;

void tm_keep(tm_term *term, size_t lines);
int tm_look(tm_term *term, int all, tm_view *view);
int tm_line(tm_term *term, tm_glyph *out);
void tm_seen(tm_term *term);
void tm_scroll(tm_term *term, long rows);
size_t tm_press(tm_term *term, int key, uint32_t plain, int mods, const char *text, size_t text_len, uint8_t *out, size_t room);
int tm_mouse(tm_term *term);
int tm_alternate(tm_term *term);
size_t tm_click(tm_term *term, int action, int button, int held, int x, int y, int mods, uint8_t *out, size_t room);
int tm_mark(tm_term *term, int x, int y, int clicks);
int tm_extend(tm_term *term, int x, int y);
void tm_unmark(tm_term *term);
int tm_copy(tm_term *term, uint8_t **out, size_t *len);
void tm_copied(uint8_t *text, size_t len);
size_t tm_paste(tm_term *term, char *text, size_t len, uint8_t *out, size_t room);

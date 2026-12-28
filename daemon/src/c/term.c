#define _GNU_SOURCE
#include "term.h"

#include <errno.h>
#include <fcntl.h>
#include <pty.h>
#include <signal.h>
#include <sys/prctl.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <unistd.h>
#include <string.h>
#include <ghostty/vt.h>

struct tm_term {
	GhosttyTerminal vt;
	GhosttyRenderState state;
	GhosttyRenderStateRowIterator rows_it;
	GhosttyRenderStateRowCells cells_it;
	int fd;
	int cols, rows;
	GhosttyKeyEncoder keys;
	GhosttyKeyEvent key;
	GhosttyMouseEncoder mice;
	GhosttyMouseEvent mouse;
	GhosttyTrackedGridRef anchor;
	int clicks;
};

int tm_spawn(const char *const *argv, const char *const *envp, const char *cwd, int cols, int rows, pid_t *pid) {
	struct winsize size = { .ws_row = (unsigned short)rows, .ws_col = (unsigned short)cols };
	int fd = -1;
	pid_t child = forkpty(&fd, NULL, NULL, &size);
	if (child < 0) return -1;
	if (child == 0) {
		sigset_t all;
		sigemptyset(&all);
		sigprocmask(SIG_SETMASK, &all, NULL);
		for (int sig = 1; sig < NSIG; sig++) signal(sig, SIG_DFL);
		prctl(PR_SET_PDEATHSIG, SIGTERM);
		close_range(3, ~0u, 0);
		if (chdir(cwd) != 0) _exit(126);
		execvpe(argv[0], (char *const *)argv, (char *const *)envp);
		_exit(127);
	}
	fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK);
	fcntl(fd, F_SETFD, FD_CLOEXEC);
	*pid = child;
	return fd;
}

int tm_winsize(int fd, int cols, int rows) {
	struct winsize size = { .ws_row = (unsigned short)rows, .ws_col = (unsigned short)cols };
	return ioctl(fd, TIOCSWINSZ, &size);
}

static void on_write(GhosttyTerminal vt, void *user, const uint8_t *bytes, size_t len) {
	(void)vt;
	tm_term *term = user;
	while (term->fd >= 0 && len > 0) {
		ssize_t n = write(term->fd, bytes, len);
		if (n < 0 && errno == EINTR) continue;
		if (n <= 0) return;
		bytes += n;
		len -= (size_t)n;
	}
}

tm_term *tm_new(int cols, int rows, int fd) {
	tm_term *term = calloc(1, sizeof *term);
	if (!term) return NULL;
	term->fd = fd;
	term->cols = cols;
	term->rows = rows;
	size_t scrollback = 0;
	if (ghostty_terminal_new(NULL, &term->vt, (uint16_t)cols, (uint16_t)rows) != GHOSTTY_SUCCESS ||
	    ghostty_render_state_new(NULL, &term->state) != GHOSTTY_SUCCESS ||
	    ghostty_render_state_row_iterator_new(NULL, &term->rows_it) != GHOSTTY_SUCCESS ||
	    ghostty_render_state_row_cells_new(NULL, &term->cells_it) != GHOSTTY_SUCCESS) {
		tm_free(term);
		return NULL;
	}
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_USERDATA, term);
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_WRITE_PTY, (const void *)on_write);
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES, &scrollback);
	GhosttyTerminalModeConfig clusters = { .mode = GHOSTTY_MODE_GRAPHEME_CLUSTER, .value = true };
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_MODE_DEFAULT, &clusters);
	return term;
}

void tm_free(tm_term *term) {
	if (!term) return;
	if (term->anchor) ghostty_tracked_grid_ref_free(term->anchor);
	if (term->mouse) ghostty_mouse_event_free(term->mouse);
	if (term->mice) ghostty_mouse_encoder_free(term->mice);
	if (term->key) ghostty_key_event_free(term->key);
	if (term->keys) ghostty_key_encoder_free(term->keys);
	if (term->cells_it) ghostty_render_state_row_cells_free(term->cells_it);
	if (term->rows_it) ghostty_render_state_row_iterator_free(term->rows_it);
	if (term->state) ghostty_render_state_free(term->state);
	if (term->vt) ghostty_terminal_free(term->vt);
	free(term);
}

void tm_resize(tm_term *term, int cols, int rows) {
	term->cols = cols;
	term->rows = rows;
	ghostty_terminal_resize(term->vt, (uint16_t)cols, (uint16_t)rows, 0, 0);
}

void tm_feed(tm_term *term, const char *bytes, size_t len) {
	ghostty_terminal_vt_write(term->vt, (const uint8_t *)bytes, len);
}

int tm_take_damage(tm_term *term) {
	if (ghostty_render_state_update(term->state, term->vt) != GHOSTTY_SUCCESS) return 1;
	GhosttyRenderStateDirty dirty = GHOSTTY_RENDER_STATE_DIRTY_FULL;
	ghostty_render_state_get(term->state, GHOSTTY_RENDER_STATE_DATA_DIRTY, &dirty);
	return dirty != GHOSTTY_RENDER_STATE_DIRTY_FALSE;
}

static uint32_t pack(GhosttyColorRgb c) {
	return ((uint32_t)c.r << 16) | ((uint32_t)c.g << 8) | c.b;
}

void tm_cells(tm_term *term, uint32_t *out, uint32_t fg, uint32_t bg) {
	size_t total = (size_t)term->cols * term->rows;
	for (size_t at = 0; at < total; at++) {
		out[at * 3] = 0;
		out[at * 3 + 1] = fg;
		out[at * 3 + 2] = TM_DEFAULT_BG;
	}
	if (ghostty_render_state_update(term->state, term->vt) != GHOSTTY_SUCCESS) return;
	if (ghostty_render_state_get(term->state, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &term->rows_it) != GHOSTTY_SUCCESS) return;

	int row = 0;
	while (row < term->rows && ghostty_render_state_row_iterator_next(term->rows_it)) {
		if (ghostty_render_state_row_get(term->rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &term->cells_it) != GHOSTTY_SUCCESS) {
			row++;
			continue;
		}
		int col = 0;
		while (col < term->cols && ghostty_render_state_row_cells_next(term->cells_it)) {
			uint32_t *cell = out + 3 * ((size_t)row * term->cols + col);
			col++;

			GhosttyCell raw = 0;
			GhosttyCellWide wide = GHOSTTY_CELL_WIDE_NARROW;
			if (ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw) == GHOSTTY_SUCCESS)
				ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide);

			GhosttyStyle style = {0};
			ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &style);

			GhosttyColorRgb rgb;
			uint32_t front = ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &rgb) == GHOSTTY_SUCCESS ? pack(rgb) : fg;
			uint32_t back = ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &rgb) == GHOSTTY_SUCCESS ? pack(rgb) : TM_DEFAULT_BG;
			if (style.flags & GHOSTTY_STYLE_FLAG_INVERSE) {
				uint32_t swapped = back == TM_DEFAULT_BG ? bg : back;
				back = front;
				front = swapped;
			}
			cell[1] = front;
			cell[2] = back;

			if (wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD || (style.flags & GHOSTTY_STYLE_FLAG_INVISIBLE)) continue;

			uint32_t codepoint = 0;
			GhosttyCodepointBuffer graphemes = { .ptr = &codepoint, .cap = 1 };
			uint32_t len = 0;
			ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, &len);
			if (len == 0) continue;
			ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &graphemes);
			cell[0] = codepoint == ' ' ? 0 : codepoint;
		}
		row++;
	}
	ghostty_render_state_clean(term->state);
}

void tm_keep(tm_term *term, size_t lines) {
	size_t most = 64 << 20;
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, &most);
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES, &lines);
}

int tm_look(tm_term *term, int all, tm_view *view) {
	if (ghostty_render_state_update(term->state, term->vt) != GHOSTTY_SUCCESS) return -1;
	if (all) {
		GhosttyRenderStateDirty full = GHOSTTY_RENDER_STATE_DIRTY_FULL;
		ghostty_render_state_set(term->state, GHOSTTY_RENDER_STATE_OPT_DIRTY, &full);
	}
	memset(view, 0, sizeof *view);
	GhosttyRenderStateCursor cursor = GHOSTTY_INIT_SIZED(GhosttyRenderStateCursor);
	if (ghostty_render_state_get(term->state, GHOSTTY_RENDER_STATE_DATA_CURSOR, &cursor) == GHOSTTY_SUCCESS && cursor.viewport_has_value) {
		view->x = cursor.viewport_x;
		view->y = cursor.viewport_y;
		view->shown = cursor.visible;
	}
	GhosttyTerminalScrollbar bar = {0};
	if (ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_SCROLLBAR, &bar) == GHOSTTY_SUCCESS) {
		view->at = bar.offset;
		view->total = bar.total;
	}
	GhosttyString title = {0};
	if (ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_TITLE, &title) == GHOSTTY_SUCCESS) {
		view->title = (const char *)title.ptr;
		view->title_len = title.len;
	}
	return ghostty_render_state_get(term->state, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &term->rows_it) == GHOSTTY_SUCCESS ? 0 : -1;
}

static size_t utf8(uint32_t c, char *out) {
	if (c < 0x80) return out[0] = (char)c, 1;
	if (c < 0x800) return out[0] = (char)(0xc0 | c >> 6), out[1] = (char)(0x80 | (c & 63)), 2;
	if (c < 0x10000) return out[0] = (char)(0xe0 | c >> 12), out[1] = (char)(0x80 | (c >> 6 & 63)), out[2] = (char)(0x80 | (c & 63)), 3;
	return out[0] = (char)(0xf0 | c >> 18), out[1] = (char)(0x80 | (c >> 12 & 63)), out[2] = (char)(0x80 | (c >> 6 & 63)), out[3] = (char)(0x80 | (c & 63)), 4;
}

int tm_line(tm_term *term, tm_glyph *out) {
	uint16_t y = 0;
	if (!ghostty_render_state_row_iterator_next_dirty(term->rows_it, &y) || y >= term->rows) return -1;
	for (int col = 0; col < term->cols; col++) out[col] = (tm_glyph){ .text = " ", .len = 1, .front = TM_PLAIN, .back = TM_PLAIN, .width = 1 };
	GhosttyRenderStateRowSelection marked = GHOSTTY_INIT_SIZED(GhosttyRenderStateRowSelection);
	bool any = ghostty_render_state_row_get(term->rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &marked) == GHOSTTY_SUCCESS;
	for (int col = marked.start_x; any && col <= marked.end_x && col < term->cols; col++) out[col].style = GHOSTTY_STYLE_FLAG_INVERSE;
	if (ghostty_render_state_row_get(term->rows_it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &term->cells_it) != GHOSTTY_SUCCESS) return y;
	for (int col = 0; col < term->cols && ghostty_render_state_row_cells_next(term->cells_it); col++) {
		tm_glyph *g = &out[col];
		GhosttyCell raw = 0;
		GhosttyCellWide wide = GHOSTTY_CELL_WIDE_NARROW;
		if (ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw) == GHOSTTY_SUCCESS)
			ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide);
		GhosttyStyle style = {0};
		ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &style);
		GhosttyColorRgb rgb;
		if (ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &rgb) == GHOSTTY_SUCCESS) g->front = pack(rgb);
		if (ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &rgb) == GHOSTTY_SUCCESS) g->back = pack(rgb);
		g->style ^= style.flags;
		g->width = wide == GHOSTTY_CELL_WIDE_WIDE ? 2 : wide == GHOSTTY_CELL_WIDE_SPACER_TAIL ? 0 : 1;
		uint32_t len = 0, points[15];
		ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, &len);
		if (len == 0 || (style.flags & GHOSTTY_STYLE_FLAG_INVISIBLE)) continue;
		uint32_t first = 0;
		GhosttyCodepointBuffer one = { .ptr = &first, .cap = 1 }, many = { .ptr = points, .cap = 15 };
		if (len > 15 || ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &many) != GHOSTTY_SUCCESS) {
			ghostty_render_state_row_cells_get(term->cells_it, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &one);
			points[0] = first;
			len = 1;
		}
		if (points[0] < 0x20) continue;
		g->len = 0;
		for (uint32_t at = 0; at < len; at++) g->len += (uint32_t)utf8(points[at], g->text + g->len);
	}
	return y;
}

void tm_seen(tm_term *term) {
	ghostty_render_state_clean(term->state);
}

void tm_scroll(tm_term *term, long rows) {
	GhosttyTerminalScrollViewport to = { .tag = rows ? GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA : GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM, .value.delta = rows };
	ghostty_terminal_scroll_viewport(term->vt, to);
}

size_t tm_press(tm_term *term, int key, uint32_t plain, int mods, const char *text, size_t text_len, uint8_t *out, size_t room) {
	if (!term->keys && ghostty_key_encoder_new(NULL, &term->keys) != GHOSTTY_SUCCESS) return 0;
	if (!term->key && ghostty_key_event_new(NULL, &term->key) != GHOSTTY_SUCCESS) return 0;
	ghostty_key_encoder_set_from_terminal(term->keys, term->vt);
	ghostty_key_event_set_action(term->key, GHOSTTY_KEY_ACTION_PRESS);
	ghostty_key_event_set_key(term->key, (GhosttyKey)key);
	ghostty_key_event_set_mods(term->key, (GhosttyMods)mods);
	ghostty_key_event_set_unshifted_codepoint(term->key, plain);
	ghostty_key_event_set_utf8(term->key, (GhosttyString){ .ptr = (const uint8_t *)text, .len = text_len });
	size_t len = 0;
	GhosttyResult said = ghostty_key_encoder_encode(term->keys, term->key, out, room, &len);
	ghostty_key_event_set_utf8(term->key, (GhosttyString){0});
	return said == GHOSTTY_SUCCESS ? len : 0;
}

size_t tm_paste(tm_term *term, char *text, size_t len, uint8_t *out, size_t room) {
	GhosttyTerminalModeConfig mode = { .mode = GHOSTTY_MODE_BRACKETED_PASTE };
	ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_MODE, &mode);
	size_t wrote = 0;
	return ghostty_paste_encode(text, len, mode.value, out, room, &wrote) == GHOSTTY_SUCCESS ? wrote : 0;
}

int tm_mouse(tm_term *term) {
	bool on = false;
	ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, &on);
	return on;
}

int tm_alternate(tm_term *term) {
	GhosttyTerminalScreen now = GHOSTTY_TERMINAL_SCREEN_PRIMARY;
	ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &now);
	return now == GHOSTTY_TERMINAL_SCREEN_ALTERNATE;
}

size_t tm_click(tm_term *term, int action, int button, int held, int x, int y, int mods, uint8_t *out, size_t room) {
	if (!term->mice && ghostty_mouse_encoder_new(NULL, &term->mice) != GHOSTTY_SUCCESS) return 0;
	if (!term->mouse && ghostty_mouse_event_new(NULL, &term->mouse) != GHOSTTY_SUCCESS) return 0;
	enum { SIDE = 16 };
	GhosttyMouseEncoderSize size = GHOSTTY_INIT_SIZED(GhosttyMouseEncoderSize);
	size.screen_width = (uint32_t)term->cols * SIDE;
	size.screen_height = (uint32_t)term->rows * SIDE;
	size.cell_width = size.cell_height = SIDE;
	bool pressed = held, once = true;
	ghostty_mouse_encoder_set_from_terminal(term->mice, term->vt);
	ghostty_mouse_encoder_set(term->mice, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &size);
	ghostty_mouse_encoder_set(term->mice, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, &pressed);
	ghostty_mouse_encoder_set(term->mice, GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL, &once);
	ghostty_mouse_event_set_action(term->mouse, (GhosttyMouseAction)action);
	ghostty_mouse_event_set_button(term->mouse, (GhosttyMouseButton)button);
	ghostty_mouse_event_set_mods(term->mouse, (GhosttyMods)mods);
	ghostty_mouse_event_set_position(term->mouse, (GhosttyMousePosition){ .x = (float)(x * SIDE + SIDE / 2), .y = (float)(y * SIDE + SIDE / 2) });
	size_t len = 0;
	return ghostty_mouse_encoder_encode(term->mice, term->mouse, out, room, &len) == GHOSTTY_SUCCESS ? len : 0;
}

static GhosttyPoint seen_at(int x, int y) {
	return (GhosttyPoint){ .tag = GHOSTTY_POINT_TAG_VIEWPORT, .value.coordinate = { .x = (uint16_t)x, .y = (uint32_t)y } };
}

static GhosttySelection around(tm_term *term, GhosttyGridRef ref) {
	GhosttySelection all = { .start = ref, .end = ref };
	if (term->clicks == 2) {
		GhosttyTerminalSelectWordOptions word = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectWordOptions);
		word.ref = ref;
		ghostty_terminal_select_word(term->vt, &word, &all);
	} else if (term->clicks > 2) {
		GhosttyTerminalSelectLineOptions line = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectLineOptions);
		line.ref = ref;
		ghostty_terminal_select_line(term->vt, &line, &all);
	}
	return all;
}

void tm_unmark(tm_term *term) {
	ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_SELECTION, NULL);
	if (term->anchor) ghostty_tracked_grid_ref_free(term->anchor);
	term->anchor = NULL;
}

int tm_mark(tm_term *term, int x, int y, int clicks) {
	tm_unmark(term);
	term->clicks = clicks;
	if (ghostty_terminal_grid_ref_track(term->vt, seen_at(x, y), &term->anchor) != GHOSTTY_SUCCESS) return -1;
	return clicks > 1 ? tm_extend(term, x, y) : 0;
}

int tm_extend(tm_term *term, int x, int y) {
	GhosttyGridRef from, to;
	if (!term->anchor || ghostty_tracked_grid_ref_snapshot(term->anchor, &from) != GHOSTTY_SUCCESS) return -1;
	if (ghostty_terminal_grid_ref(term->vt, seen_at(x, y), &to) != GHOSTTY_SUCCESS) return -1;
	GhosttySelection all = { .start = from, .end = to }, a = around(term, from), b = around(term, to);
	GhosttySelectionOrder order = GHOSTTY_SELECTION_ORDER_FORWARD;
	ghostty_terminal_selection_order(term->vt, &all, &order);
	all = order == GHOSTTY_SELECTION_ORDER_FORWARD ? (GhosttySelection){ .start = a.start, .end = b.end } : (GhosttySelection){ .start = b.start, .end = a.end };
	return ghostty_terminal_set(term->vt, GHOSTTY_TERMINAL_OPT_SELECTION, &all) == GHOSTTY_SUCCESS ? 0 : -1;
}

int tm_copy(tm_term *term, uint8_t **out, size_t *len) {
	GhosttySelection all;
	GhosttyFormatter writer = NULL;
	if (ghostty_terminal_get(term->vt, GHOSTTY_TERMINAL_DATA_SELECTION, &all) != GHOSTTY_SUCCESS) return -1;
	if (ghostty_formatter_terminal_new(NULL, &writer, term->vt) != GHOSTTY_SUCCESS) return -1;
	bool joined = true;
	ghostty_formatter_set(writer, GHOSTTY_FORMATTER_OPT_UNWRAP, &joined);
	ghostty_formatter_set(writer, GHOSTTY_FORMATTER_OPT_SELECTION, &all);
	int done = ghostty_formatter_format_alloc(writer, NULL, out, len) == GHOSTTY_SUCCESS ? 0 : -1;
	ghostty_formatter_free(writer);
	return done;
}

void tm_copied(uint8_t *text, size_t len) {
	ghostty_free(NULL, text, len);
}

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

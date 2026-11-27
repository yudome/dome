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
#include <vterm.h>

struct tm_term {
	VTerm *vt;
	VTermScreen *screen;
	int fd;
	int cols, rows;
	int damaged;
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

static int on_damage(VTermRect rect, void *user) {
	(void)rect;
	((tm_term *)user)->damaged = 1;
	return 1;
}

static int on_moverect(VTermRect dest, VTermRect src, void *user) {
	(void)dest;
	(void)src;
	((tm_term *)user)->damaged = 1;
	return 1;
}

static const VTermScreenCallbacks callbacks = {
	.damage = on_damage,
	.moverect = on_moverect,
};

static void on_output(const char *bytes, size_t len, void *user) {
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
	term->vt = vterm_new(rows, cols);
	if (!term->vt) {
		free(term);
		return NULL;
	}
	term->fd = fd;
	term->cols = cols;
	term->rows = rows;
	vterm_set_utf8(term->vt, 1);
	vterm_output_set_callback(term->vt, on_output, term);
	term->screen = vterm_obtain_screen(term->vt);
	vterm_screen_set_callbacks(term->screen, &callbacks, term);
	vterm_screen_enable_altscreen(term->screen, 1);
	vterm_screen_set_damage_merge(term->screen, VTERM_DAMAGE_SCREEN);
	vterm_screen_reset(term->screen, 1);
	term->damaged = 1;
	return term;
}

void tm_free(tm_term *term) {
	if (!term) return;
	vterm_free(term->vt);
	free(term);
}

void tm_resize(tm_term *term, int cols, int rows) {
	term->cols = cols;
	term->rows = rows;
	vterm_set_size(term->vt, rows, cols);
	term->damaged = 1;
}

void tm_feed(tm_term *term, const char *bytes, size_t len) {
	vterm_input_write(term->vt, bytes, len);
	vterm_screen_flush_damage(term->screen);
}

int tm_take_damage(tm_term *term) {
	int damaged = term->damaged;
	term->damaged = 0;
	return damaged;
}

static uint32_t rgb(VTermScreen *screen, VTermColor color) {
	vterm_screen_convert_color_to_rgb(screen, &color);
	return ((uint32_t)color.rgb.red << 16) | ((uint32_t)color.rgb.green << 8) | color.rgb.blue;
}

void tm_cells(tm_term *term, uint32_t *out, uint32_t fg, uint32_t bg) {
	for (int row = 0; row < term->rows; row++) {
		for (int col = 0; col < term->cols; col++) {
			uint32_t *cell = out + 3 * ((size_t)row * term->cols + col);
			VTermScreenCell got;
			if (!vterm_screen_get_cell(term->screen, (VTermPos){ .row = row, .col = col }, &got)) {
				cell[0] = 0;
				cell[1] = fg;
				cell[2] = TM_DEFAULT_BG;
				continue;
			}
			uint32_t cp = got.chars[0];
			if (cp == (uint32_t)-1 || cp == ' ' || got.attrs.conceal) cp = 0;
			uint32_t front = VTERM_COLOR_IS_DEFAULT_FG(&got.fg) ? fg : rgb(term->screen, got.fg);
			uint32_t back = VTERM_COLOR_IS_DEFAULT_BG(&got.bg) ? TM_DEFAULT_BG : rgb(term->screen, got.bg);
			cell[0] = cp;
			cell[1] = got.attrs.reverse ? (back == TM_DEFAULT_BG ? bg : back) : front;
			cell[2] = got.attrs.reverse ? front : back;
			if (got.width == 2 && col + 1 < term->cols) {
				col++;
				uint32_t *next = cell + 3;
				next[0] = 0;
				next[1] = cell[1];
				next[2] = cell[2];
			}
		}
	}
}

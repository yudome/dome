#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define CLOCK_LEN 48

static const volatile unsigned char *page;
static pthread_once_t once = PTHREAD_ONCE_INIT;

static void open_page(void) {
	const char *path = getenv("YUDAE_CLOCK");
	if (!path) return;
	int fd = open(path, O_RDONLY | O_CLOEXEC);
	if (fd < 0) return;
	void *map = mmap(NULL, CLOCK_LEN, PROT_READ, MAP_SHARED, fd, 0);
	close(fd);
	if (map != MAP_FAILED) page = map;
}

static int errno_of(long result) {
	(void)result;
	return errno;
}

static int real_gettime(clockid_t id, struct timespec *ts) {
	return (int)syscall(SYS_clock_gettime, id, ts);
}

static double seconds(const struct timespec *ts) {
	return (double)ts->tv_sec + ts->tv_nsec / 1e9;
}

static void to_timespec(double value, struct timespec *ts) {
	ts->tv_sec = (time_t)floor(value);
	ts->tv_nsec = (long)((value - floor(value)) * 1e9);
	if (ts->tv_nsec >= 1000000000L) {
		ts->tv_sec++;
		ts->tv_nsec -= 1000000000L;
	}
}

static double load_f64(int offset) {
	double value;
	unsigned char bytes[8];
	for (int i = 0; i < 8; i++) bytes[i] = page[offset + i];
	memcpy(&value, bytes, 8);
	return value;
}

static uint32_t load_u32(int offset) {
	return __atomic_load_n((const uint32_t *)(page + offset), __ATOMIC_SEQ_CST);
}

/* The scene's monotonic time at real monotonic `now`; the formula of terminal.zig sceneTime (3 ramps up). */
static double scene_monotonic(double now) {
	uint32_t seq, mode;
	double w, t, dur, k, base;
	do {
		seq = load_u32(0);
		mode = load_u32(4);
		w = load_f64(8);
		t = load_f64(16);
		dur = load_f64(24);
		k = load_f64(32);
		base = load_f64(40);
	} while ((seq & 1) || load_u32(0) != seq);
	if (mode == 1) t += now - w;
	if (mode == 2 && dur > 0) {
		double u = (now - w) / dur;
		u = u < 0 ? 0 : u > 1 ? 1 : u;
		t += dur * (1 - pow(1 - u, k)) / k;
	}
	if (mode == 3) {
		double u = dur > 0 ? (now - w) / dur : 1;
		u = u < 0 ? 0 : u;
		t += u >= 1 ? dur / k + (now - w - dur) : dur * pow(u, k) / k;
	}
	return base + t;
}

static int warped(clockid_t id) {
	switch (id) {
	case CLOCK_MONOTONIC:
	case CLOCK_MONOTONIC_COARSE:
	case CLOCK_BOOTTIME:
	case CLOCK_REALTIME:
	case CLOCK_REALTIME_COARSE:
		return 1;
	default:
		return 0;
	}
}

int clock_gettime(clockid_t id, struct timespec *ts) {
	pthread_once(&once, open_page);
	if (!page || !warped(id)) return real_gettime(id, ts);
	struct timespec mono;
	if (real_gettime(CLOCK_MONOTONIC, &mono) != 0) return real_gettime(id, ts);
	double real_mono = seconds(&mono);
	double scene = scene_monotonic(real_mono);
	if (id == CLOCK_REALTIME || id == CLOCK_REALTIME_COARSE) {
		struct timespec wall;
		if (real_gettime(CLOCK_REALTIME, &wall) != 0) return -1;
		to_timespec(seconds(&wall) - (real_mono - scene), ts);
		return 0;
	}
	to_timespec(scene, ts);
	return 0;
}

/* CLOCK_MONOTONIC_RAW stays real so a program can pace its frames with it while it animates from
   the scene clock. Sleeps stay real: an absolute deadline on a warped clock becomes the same distance of real time,
   so the program keeps its frame pace while its content slows. */
int clock_nanosleep(clockid_t id, int flags, const struct timespec *req, struct timespec *rem) {
	pthread_once(&once, open_page);
	struct timespec wait = *req;
	if (page && warped(id) && (flags & TIMER_ABSTIME)) {
		struct timespec now;
		if (clock_gettime(id, &now) != 0) return errno_of(-1);
		double delta = seconds(req) - seconds(&now);
		if (delta <= 0) return 0;
		to_timespec(delta, &wait);
		id = CLOCK_MONOTONIC;
		flags = 0;
	}
	long result = syscall(SYS_clock_nanosleep, id, flags, &wait, rem);
	return result == 0 ? 0 : errno_of(result);
}

int gettimeofday(struct timeval *restrict tv, void *restrict tz) {
	(void)tz;
	struct timespec ts;
	if (clock_gettime(CLOCK_REALTIME, &ts) != 0) return -1;
	if (tv) {
		tv->tv_sec = ts.tv_sec;
		tv->tv_usec = ts.tv_nsec / 1000;
	}
	return 0;
}

time_t time(time_t *out) {
	struct timespec ts;
	if (clock_gettime(CLOCK_REALTIME, &ts) != 0) return (time_t)-1;
	if (out) *out = ts.tv_sec;
	return ts.tv_sec;
}

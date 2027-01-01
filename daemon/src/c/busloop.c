#define _GNU_SOURCE
#include "busloop.h"

#include <poll.h>
#include <stdint.h>
#include <string.h>
#include <sys/eventfd.h>
#include <unistd.h>

#include <systemd/sd-bus.h>

void bus_push(bus_queue *q, const void *entry)
{
	int fd;

	pthread_mutex_lock(&q->lock);

	if (q->count < q->capacity) {
		memcpy(q->slots + (size_t)((q->head + q->count) % q->capacity) * q->width, entry, q->width);
		q->count++;
	}

	fd = q->wake_fd;
	pthread_mutex_unlock(&q->lock);

	if (fd >= 0) {
		uint64_t one = 1;
		ssize_t ignored = write(fd, &one, sizeof(one));
		(void)ignored;
	}
}

int bus_pop(bus_queue *q, void *out)
{
	pthread_mutex_lock(&q->lock);

	if (q->count == 0) {
		pthread_mutex_unlock(&q->lock);
		return 0;
	}

	memcpy(out, q->slots + (size_t)q->head * q->width, q->width);
	q->head = (q->head + 1) % q->capacity;
	q->count--;

	pthread_mutex_unlock(&q->lock);
	return 1;
}

int bus_loop(struct sd_bus *bus, bus_queue *q, void (*drain)(void *), void *ctx)
{
	int fd = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
	if (fd < 0)
		return -1;

	pthread_mutex_lock(&q->lock);
	q->wake_fd = fd;
	pthread_mutex_unlock(&q->lock);

	for (;;) {
		struct pollfd fds[2];
		uint64_t usec = UINT64_MAX;
		int timeout = -1;
		int r;

		drain(ctx);

		while ((r = sd_bus_process(bus, NULL)) > 0)
			;

		if (r < 0)
			return r;

		sd_bus_get_timeout(bus, &usec);

		if (usec != UINT64_MAX)
			timeout = (int)((usec + 999) / 1000);

		fds[0].fd = sd_bus_get_fd(bus);
		fds[0].events = (short)sd_bus_get_events(bus);
		fds[0].revents = 0;
		fds[1].fd = fd;
		fds[1].events = POLLIN;
		fds[1].revents = 0;

		poll(fds, 2, timeout);

		if (fds[1].revents & POLLIN) {
			uint64_t sink;
			ssize_t ignored = read(fd, &sink, sizeof(sink));
			(void)ignored;
		}
	}
}

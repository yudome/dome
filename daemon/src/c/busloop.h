#pragma once

#include <pthread.h>
#include <stddef.h>

struct sd_bus;

typedef struct {
	pthread_mutex_t lock;
	unsigned char *slots;
	size_t width;
	int capacity;
	int head;
	int count;
	int wake_fd;
} bus_queue;

#define BUS_QUEUE(name, type, cap) \
	static type name##_items[cap]; \
	static bus_queue name = { \
		.lock = PTHREAD_MUTEX_INITIALIZER, \
		.slots = (unsigned char *)name##_items, \
		.width = sizeof(type), \
		.capacity = cap, \
		.wake_fd = -1, \
	}

void bus_push(bus_queue *q, const void *entry);
int bus_pop(bus_queue *q, void *out);
int bus_loop(struct sd_bus *bus, bus_queue *q, void (*drain)(void *), void *ctx);

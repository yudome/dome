#pragma once

#include <stdint.h>

#define IDLE_SLOTS 2

struct idle_watch;

typedef void (*idle_fn)(void *ctx, int slot);

struct idle_watch *idle_open(void *ctx, idle_fn fn);
void idle_set(struct idle_watch *watch, int slot, uint32_t timeout_ms);
int idle_wait(struct idle_watch *watch, int timeout_ms);
void idle_close(struct idle_watch *watch);

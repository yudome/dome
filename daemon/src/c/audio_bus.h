#pragma once

#include <stdint.h>

typedef struct audio_bus audio_bus;

typedef struct {
	int32_t index;
	int32_t unavailable;
	const char *description;
} audio_profile;

typedef struct {
	uint32_t id;
	const char *state;
	const char *name;
	const char *app;
	const char *media_class;
	const char *description;
	const char *binary;
	const char *pid_app;
	const char *pid_sec;
	const char *icon_name;
	const char *device_id;
	uint32_t client_id;
	float volume;
	int32_t mute;
} audio_node;

typedef struct {
	uint32_t id;
	const char *app;
	const char *binary;
	const char *pid_app;
	const char *pid_sec;
	const char *icon_name;
} audio_client;

typedef struct {
	uint32_t id;
	const char *media_class;
	const char *description;
	const char *device_id;
	const audio_profile *profiles;
	uint32_t profile_count;
	int32_t active_profile;
	int32_t has_routes;
	int32_t free_input;
} audio_device;

typedef struct {
	const audio_node *nodes;
	uint32_t node_count;
	const audio_client *clients;
	uint32_t client_count;
	const audio_device *devices;
	uint32_t device_count;
	const char *default_sink;
	const char *default_source;
} audio_snapshot;

typedef void (*audio_snapshot_fn)(void *ctx, const audio_snapshot *snap);

audio_bus *audio_bus_open(void);
void audio_bus_close(audio_bus *bus);
int audio_bus_alive(audio_bus *bus);
int audio_bus_wait(audio_bus *bus, int timeout_ms);
void audio_bus_snapshot(audio_bus *bus, audio_snapshot_fn cb, void *ctx);
int audio_bus_set_volume(audio_bus *bus, uint32_t id, double level);
int audio_bus_set_mute(audio_bus *bus, uint32_t id, int mute);
int audio_bus_set_default(audio_bus *bus, uint32_t id);
int audio_bus_set_profile(audio_bus *bus, uint32_t id, int32_t profile);

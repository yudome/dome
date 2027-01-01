#define _GNU_SOURCE
#include "audio_bus.h"

#include <errno.h>
#include <math.h>
#include <poll.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <unistd.h>

#include <pipewire/pipewire.h>
#include <pipewire/extensions/metadata.h>
#include <spa/param/audio/raw.h>
#include <spa/param/profile.h>
#include <spa/param/props.h>
#include <spa/param/route.h>
#include <spa/pod/builder.h>
#include <spa/pod/iter.h>

enum kind { K_NODE, K_DEVICE, K_CLIENT, K_METADATA };

struct vals {
	float volume;
	uint32_t channels;
	uint8_t mute, has_channels, has_mute;
};

struct route {
	int32_t index, device;
	uint8_t valid;
};

struct obj {
	struct spa_list link;
	struct audio_bus *bus;
	enum kind kind;
	uint32_t id;
	struct pw_proxy *proxy;
	struct spa_hook proxy_listener, listener;
	void *info;
	struct vals vals;
	int32_t active_profile;
	audio_profile *profiles;
	uint32_t profile_count;
	struct route *routes;
	uint32_t route_count;
	uint8_t has_enum_routes, free_input;
	char *meta_name, *meta_sink, *meta_source;
};

struct audio_bus {
	struct pw_thread_loop *loop;
	struct pw_context *context;
	struct pw_core *core;
	struct pw_registry *registry;
	struct spa_hook core_listener, registry_listener;
	struct spa_list objects;
	int fd, sync_seq, started;
	atomic_int dead;
	audio_node *nodes;
	uint32_t node_cap;
	audio_client *clients;
	uint32_t client_cap;
	audio_device *devices;
	uint32_t device_cap;
};

static const char *prop(const struct spa_dict *props, const char *key)
{
	const char *value = props ? spa_dict_lookup(props, key) : NULL;
	return value ? value : "";
}

static const char *icon_prop(const struct spa_dict *props)
{
	const char *value = prop(props, "application.icon_name");
	return value[0] ? value : prop(props, PW_KEY_APP_ICON_NAME);
}

static int32_t pod_int(const struct spa_pod *pod, uint32_t key, int32_t fallback)
{
	const struct spa_pod_prop *item = spa_pod_find_prop(pod, NULL, key);
	int32_t value = fallback;
	if (item)
		spa_pod_get_int(&item->value, &value);
	return value;
}

static uint32_t pod_id(const struct spa_pod *pod, uint32_t key, uint32_t fallback)
{
	const struct spa_pod_prop *item = spa_pod_find_prop(pod, NULL, key);
	uint32_t value = fallback;
	if (item)
		spa_pod_get_id(&item->value, &value);
	return value;
}

static void mark_changed(struct audio_bus *bus)
{
	if (bus->core)
		bus->sync_seq = pw_core_sync(bus->core, PW_ID_CORE, bus->sync_seq);
}

static void notify_bus(struct audio_bus *bus)
{
	uint64_t one = 1;
	if (bus->fd >= 0) {
		ssize_t ignored = write(bus->fd, &one, sizeof one);
		(void)ignored;
	}
}

static void parse_vals(const struct spa_pod *pod, struct vals *out)
{
	memset(out, 0, sizeof *out);
	if (!pod || !spa_pod_is_object(pod))
		return;
	const struct spa_pod_prop *item = spa_pod_find_prop(pod, NULL, SPA_PROP_mute);
	if (item) {
		bool mute = false;
		if (spa_pod_get_bool(&item->value, &mute) == 0) {
			out->mute = mute;
			out->has_mute = 1;
		}
	}
	item = spa_pod_find_prop(pod, NULL, SPA_PROP_channelVolumes);
	if (item) {
		uint32_t count = 0, size = 0, type = 0;
		const float *values = spa_pod_get_array_full(&item->value, &count, &size, &type);
		if (values && type == SPA_TYPE_Float && size == sizeof(float)) {
			float peak = 0;
			for (uint32_t i = 0; i < count; i++)
				peak = fmaxf(peak, values[i]);
			out->volume = cbrtf(peak);
			out->channels = count;
			out->has_channels = 1;
			return;
		}
	}
	item = spa_pod_find_prop(pod, NULL, SPA_PROP_volume);
	if (!item)
		return;
	float value = 0;
	if (spa_pod_get_float(&item->value, &value) == 0) {
		out->volume = value;
		out->channels = 1;
		return;
	}
	uint32_t count = 0, size = 0, type = 0;
	const float *values = spa_pod_get_array_full(&item->value, &count, &size, &type);
	if (values && type == SPA_TYPE_Float && size == sizeof(float)) {
		float peak = 0;
		for (uint32_t i = 0; i < count; i++)
			peak = fmaxf(peak, values[i]);
		out->volume = peak;
		out->channels = count;
	}
}

static void clear_profiles(struct obj *o)
{
	for (uint32_t i = 0; i < o->profile_count; i++)
		free((char *)o->profiles[i].description);
	free(o->profiles);
	o->profiles = NULL;
	o->profile_count = 0;
}

static void add_profile(struct obj *o, const struct spa_pod *pod)
{
	if (!pod || !spa_pod_is_object(pod))
		return;
	int32_t index = pod_int(pod, SPA_PARAM_PROFILE_index, -1);
	if (index < 0)
		return;
	const char *description = "";
	const struct spa_pod_prop *item = spa_pod_find_prop(pod, NULL, SPA_PARAM_PROFILE_description);
	if (item)
		spa_pod_get_string(&item->value, &description);
	audio_profile *profiles = realloc(o->profiles, (size_t)(o->profile_count + 1) * sizeof *profiles);
	if (!profiles)
		return;
	o->profiles = profiles;
	char *copy = strdup(description ? description : "");
	if (!copy)
		return;
	o->profiles[o->profile_count++] = (audio_profile){
		.index = index,
		.unavailable = pod_id(pod, SPA_PARAM_PROFILE_available, SPA_PARAM_AVAILABILITY_unknown) == SPA_PARAM_AVAILABILITY_no,
		.description = copy,
	};
}

static void clear_routes(struct obj *o)
{
	free(o->routes);
	o->routes = NULL;
	o->route_count = 0;
}

static void add_route(struct obj *o, const struct spa_pod *pod)
{
	if (!pod || !spa_pod_is_object(pod))
		return;
	int32_t index = pod_int(pod, SPA_PARAM_ROUTE_index, -1);
	int32_t device = pod_int(pod, SPA_PARAM_ROUTE_device, -1);
	if (index < 0 || device < 0)
		return;
	struct vals vals = {0};
	const struct spa_pod_prop *item = spa_pod_find_prop(pod, NULL, SPA_PARAM_ROUTE_props);
	if (item)
		parse_vals(&item->value, &vals);
	struct route *routes = realloc(o->routes, (size_t)(o->route_count + 1) * sizeof *routes);
	if (!routes)
		return;
	o->routes = routes;
	o->routes[o->route_count++] = (struct route){
		.index = index,
		.device = device,
		.valid = vals.has_channels && vals.has_mute,
	};
}

static void add_enum_route(struct obj *o, const struct spa_pod *pod)
{
	if (!pod || !spa_pod_is_object(pod))
		return;
	const struct spa_pod_prop *available = spa_pod_find_prop(pod, NULL, SPA_PARAM_ROUTE_available);
	if (!available) {
		o->free_input = 1;
		return;
	}
	uint32_t state = pod_id(pod, SPA_PARAM_ROUTE_available, SPA_PARAM_AVAILABILITY_unknown);
	uint32_t direction = pod_id(pod, SPA_PARAM_ROUTE_direction, SPA_ID_INVALID);
	if (state != SPA_PARAM_AVAILABILITY_no && direction == SPA_DIRECTION_INPUT)
		o->free_input = 1;
}

static void on_core_done(void *data, uint32_t id, int seq)
{
	struct audio_bus *bus = data;
	if (id == PW_ID_CORE && seq == bus->sync_seq)
		notify_bus(bus);
}

static void on_core_error(void *data, uint32_t id, int seq, int res, const char *message)
{
	struct audio_bus *bus = data;
	(void)seq;
	(void)message;
	if (id == PW_ID_CORE && (res == -EPIPE || res == -ECONNRESET || res == -ENOTCONN)) {
		atomic_store(&bus->dead, 1);
		notify_bus(bus);
	}
}

static const struct pw_core_events core_events = {
	PW_VERSION_CORE_EVENTS,
	.done = on_core_done,
	.error = on_core_error,
};

static void on_node_info(void *data, const struct pw_node_info *update)
{
	struct obj *o = data;
	struct pw_node_info *info = pw_node_info_update(o->info, update);
	if (!info)
		return;
	o->info = info;
	if (info->change_mask & PW_NODE_CHANGE_MASK_PARAMS) {
		for (uint32_t i = 0; i < info->n_params; i++) {
			struct spa_param_info *param = &info->params[i];
			if (!param->user)
				continue;
			param->user = 0;
			if (param->id == SPA_PARAM_Props && (param->flags & SPA_PARAM_INFO_READ))
				pw_node_enum_params((struct pw_node *)o->proxy, ++param->seq, SPA_PARAM_Props, 0, UINT32_MAX, NULL);
		}
	}
	mark_changed(o->bus);
}

static void on_node_param(void *data, int seq, uint32_t id, uint32_t index, uint32_t next, const struct spa_pod *param)
{
	struct obj *o = data;
	(void)seq;
	(void)next;
	if (id == SPA_PARAM_Props && index == 0) {
		if (param)
			parse_vals(param, &o->vals);
		else
			memset(&o->vals, 0, sizeof o->vals);
	}
}

static const struct pw_node_events node_events = {
	PW_VERSION_NODE_EVENTS,
	.info = on_node_info,
	.param = on_node_param,
};

static void on_device_info(void *data, const struct pw_device_info *update)
{
	struct obj *o = data;
	struct pw_device_info *info = pw_device_info_update(o->info, update);
	if (!info)
		return;
	o->info = info;
	if (info->change_mask & PW_DEVICE_CHANGE_MASK_PARAMS) {
		for (uint32_t i = 0; i < info->n_params; i++) {
			struct spa_param_info *param = &info->params[i];
			if (!param->user)
				continue;
			param->user = 0;
			if (!(param->flags & SPA_PARAM_INFO_READ))
				continue;
			switch (param->id) {
			case SPA_PARAM_Profile:
				o->active_profile = -1;
				break;
			case SPA_PARAM_EnumProfile:
				clear_profiles(o);
				break;
			case SPA_PARAM_EnumRoute:
				o->has_enum_routes = 1;
				o->free_input = 0;
				break;
			case SPA_PARAM_Route:
				clear_routes(o);
				break;
			default:
				continue;
			}
			pw_device_enum_params((struct pw_device *)o->proxy, ++param->seq, param->id, 0, UINT32_MAX, NULL);
		}
	}
	mark_changed(o->bus);
}

static void on_device_param(void *data, int seq, uint32_t id, uint32_t index, uint32_t next, const struct spa_pod *param)
{
	struct obj *o = data;
	(void)seq;
	(void)next;
	if (id == SPA_PARAM_Profile) {
		if (index == 0 && param && spa_pod_is_object(param))
			o->active_profile = pod_int(param, SPA_PARAM_PROFILE_index, -1);
	} else if (id == SPA_PARAM_EnumProfile)
		add_profile(o, param);
	else if (id == SPA_PARAM_EnumRoute)
		add_enum_route(o, param);
	else if (id == SPA_PARAM_Route)
		add_route(o, param);
}

static const struct pw_device_events device_events = {
	PW_VERSION_DEVICE_EVENTS,
	.info = on_device_info,
	.param = on_device_param,
};

static void on_client_info(void *data, const struct pw_client_info *update)
{
	struct obj *o = data;
	struct pw_client_info *info = pw_client_info_update(o->info, update);
	if (!info)
		return;
	o->info = info;
	if (info->change_mask & PW_CLIENT_CHANGE_MASK_PROPS)
		mark_changed(o->bus);
}

static const struct pw_client_events client_events = {
	PW_VERSION_CLIENT_EVENTS,
	.info = on_client_info,
};

static int on_metadata_property(void *data, uint32_t subject, const char *key, const char *type, const char *value)
{
	struct obj *o = data;
	(void)subject;
	(void)type;
	int changed = 0;
	if (!key || strcmp(key, "default.audio.sink") == 0) {
		free(o->meta_sink);
		o->meta_sink = (key && value) ? strdup(value) : NULL;
		changed = 1;
	}
	if (!key || strcmp(key, "default.audio.source") == 0) {
		free(o->meta_source);
		o->meta_source = (key && value) ? strdup(value) : NULL;
		changed = 1;
	}
	if (changed)
		mark_changed(o->bus);
	return 0;
}

static const struct pw_metadata_events metadata_events = {
	PW_VERSION_METADATA_EVENTS,
	.property = on_metadata_property,
};

static void on_proxy_removed(void *data)
{
	struct obj *o = data;
	if (o->proxy)
		pw_proxy_destroy(o->proxy);
}

static void on_proxy_destroy(void *data)
{
	struct obj *o = data;
	spa_hook_remove(&o->proxy_listener);
	spa_hook_remove(&o->listener);
	o->proxy = NULL;
}

static const struct pw_proxy_events proxy_events = {
	PW_VERSION_PROXY_EVENTS,
	.removed = on_proxy_removed,
	.destroy = on_proxy_destroy,
};

static struct obj *find_obj(struct audio_bus *bus, uint32_t id, int kind)
{
	struct obj *o;
	spa_list_for_each(o, &bus->objects, link)
		if (o->id == id && (kind < 0 || (int)o->kind == kind))
			return o;
	return NULL;
}

static void free_obj(struct obj *o)
{
	if (o->proxy)
		pw_proxy_destroy(o->proxy);
	if (o->kind == K_NODE) {
		if (o->info)
			pw_node_info_free(o->info);
	} else if (o->kind == K_DEVICE) {
		if (o->info)
			pw_device_info_free(o->info);
		clear_profiles(o);
		clear_routes(o);
	} else if (o->kind == K_CLIENT) {
		if (o->info)
			pw_client_info_free(o->info);
	} else {
		free(o->meta_name);
		free(o->meta_sink);
		free(o->meta_source);
	}
	free(o);
}

static void destroy_obj(struct obj *o)
{
	spa_list_remove(&o->link);
	free_obj(o);
}

static void on_registry_global(void *data, uint32_t id, uint32_t permissions, const char *type, uint32_t version, const struct spa_dict *props)
{
	struct audio_bus *bus = data;
	(void)permissions;
	enum kind kind;
	const void *events;
	uint32_t max_version;
	if (strcmp(type, PW_TYPE_INTERFACE_Node) == 0) {
		kind = K_NODE;
		events = &node_events;
		max_version = PW_VERSION_NODE;
	} else if (strcmp(type, PW_TYPE_INTERFACE_Device) == 0) {
		kind = K_DEVICE;
		events = &device_events;
		max_version = PW_VERSION_DEVICE;
	} else if (strcmp(type, PW_TYPE_INTERFACE_Client) == 0) {
		kind = K_CLIENT;
		events = &client_events;
		max_version = PW_VERSION_CLIENT;
	} else if (strcmp(type, PW_TYPE_INTERFACE_Metadata) == 0) {
		kind = K_METADATA;
		events = &metadata_events;
		max_version = PW_VERSION_METADATA;
	} else
		return;

	struct obj *o = calloc(1, sizeof *o);
	if (!o)
		return;
	o->bus = bus;
	o->kind = kind;
	o->id = id;
	o->active_profile = -1;
	if (kind == K_METADATA && props) {
		const char *name = spa_dict_lookup(props, "metadata.name");
		o->meta_name = name ? strdup(name) : NULL;
	}
	spa_list_append(&bus->objects, &o->link);
	o->proxy = pw_registry_bind(bus->registry, id, type, version < max_version ? version : max_version, 0);
	if (!o->proxy) {
		destroy_obj(o);
		return;
	}
	pw_proxy_add_listener(o->proxy, &o->proxy_listener, &proxy_events, o);
	pw_proxy_add_object_listener(o->proxy, &o->listener, events, o);
	mark_changed(bus);
}

static void on_registry_global_remove(void *data, uint32_t id)
{
	struct audio_bus *bus = data;
	struct obj *o = find_obj(bus, id, -1);
	if (o) {
		destroy_obj(o);
		mark_changed(bus);
	}
}

static const struct pw_registry_events registry_events = {
	PW_VERSION_REGISTRY_EVENTS,
	.global = on_registry_global,
	.global_remove = on_registry_global_remove,
};

static int ensure_cap(void **ptr, uint32_t *cap, size_t elem, uint32_t need)
{
	if (need <= *cap)
		return 0;
	uint32_t size = *cap ? *cap : 16;
	while (size < need)
		size *= 2;
	void *next = realloc(*ptr, elem * size);
	if (!next)
		return -1;
	*ptr = next;
	*cap = size;
	return 0;
}

static void fill_node(struct obj *o, audio_node *view)
{
	struct pw_node_info *info = o->info;
	const struct spa_dict *props = info ? info->props : NULL;
	*view = (audio_node){
		.id = o->id,
		.state = info ? pw_node_state_as_string(info->state) : "",
		.name = prop(props, PW_KEY_NODE_NAME),
		.app = prop(props, PW_KEY_APP_NAME),
		.media_class = prop(props, PW_KEY_MEDIA_CLASS),
		.description = prop(props, PW_KEY_NODE_DESCRIPTION),
		.binary = prop(props, PW_KEY_APP_PROCESS_BINARY),
		.pid_app = prop(props, PW_KEY_APP_PROCESS_ID),
		.pid_sec = prop(props, PW_KEY_SEC_PID),
		.icon_name = icon_prop(props),
		.device_id = prop(props, PW_KEY_DEVICE_ID),
		.client_id = (uint32_t)strtoul(prop(props, PW_KEY_CLIENT_ID), NULL, 10),
		.volume = o->vals.volume,
		.mute = o->vals.mute,
	};
}

static void fill_client(struct obj *o, audio_client *view)
{
	struct pw_client_info *info = o->info;
	const struct spa_dict *props = info ? info->props : NULL;
	*view = (audio_client){
		.id = o->id,
		.app = prop(props, PW_KEY_APP_NAME),
		.binary = prop(props, PW_KEY_APP_PROCESS_BINARY),
		.pid_app = prop(props, PW_KEY_APP_PROCESS_ID),
		.pid_sec = prop(props, PW_KEY_SEC_PID),
		.icon_name = icon_prop(props),
	};
}

static void fill_device(struct obj *o, audio_device *view)
{
	struct pw_device_info *info = o->info;
	const struct spa_dict *props = info ? info->props : NULL;
	*view = (audio_device){
		.id = o->id,
		.media_class = prop(props, PW_KEY_MEDIA_CLASS),
		.description = prop(props, PW_KEY_DEVICE_DESCRIPTION),
		.device_id = prop(props, PW_KEY_DEVICE_ID),
		.profiles = o->profiles,
		.profile_count = o->profile_count,
		.active_profile = o->active_profile,
		.has_routes = o->has_enum_routes,
		.free_input = o->free_input,
	};
}

void audio_bus_snapshot(struct audio_bus *bus, audio_snapshot_fn cb, void *ctx)
{
	if (!bus || !bus->loop || !cb)
		return;
	pw_thread_loop_lock(bus->loop);
	uint32_t nc = 0, cc = 0, dc = 0;
	const char *sink = "", *source = "";
	struct obj *o;
	spa_list_for_each(o, &bus->objects, link) {
		if (!o->proxy)
			continue;
		if (o->kind == K_NODE && o->info)
			nc++;
		else if (o->kind == K_CLIENT && o->info)
			cc++;
		else if (o->kind == K_DEVICE && o->info)
			dc++;
		else if (o->kind == K_METADATA) {
			if (o->meta_sink && o->meta_sink[0])
				sink = o->meta_sink;
			if (o->meta_source && o->meta_source[0])
				source = o->meta_source;
		}
	}
	if (ensure_cap((void **)&bus->nodes, &bus->node_cap, sizeof(audio_node), nc) < 0 ||
	    ensure_cap((void **)&bus->clients, &bus->client_cap, sizeof(audio_client), cc) < 0 ||
	    ensure_cap((void **)&bus->devices, &bus->device_cap, sizeof(audio_device), dc) < 0) {
		pw_thread_loop_unlock(bus->loop);
		return;
	}
	uint32_t ni = 0, ci = 0, di = 0;
	spa_list_for_each(o, &bus->objects, link) {
		if (!o->proxy)
			continue;
		if (o->kind == K_NODE && o->info)
			fill_node(o, &bus->nodes[ni++]);
		else if (o->kind == K_CLIENT && o->info)
			fill_client(o, &bus->clients[ci++]);
		else if (o->kind == K_DEVICE && o->info)
			fill_device(o, &bus->devices[di++]);
	}
	audio_snapshot snap = {
		.nodes = bus->nodes,
		.node_count = ni,
		.clients = bus->clients,
		.client_count = ci,
		.devices = bus->devices,
		.device_count = di,
		.default_sink = sink,
		.default_source = source,
	};
	cb(ctx, &snap);
	pw_thread_loop_unlock(bus->loop);
}

int audio_bus_wait(struct audio_bus *bus, int timeout_ms)
{
	if (!bus || bus->fd < 0)
		return -1;
	struct pollfd fd = { .fd = bus->fd, .events = POLLIN };
	int ready = poll(&fd, 1, timeout_ms);
	if (ready <= 0)
		return ready;
	if (fd.revents & POLLIN) {
		uint64_t value;
		while (read(bus->fd, &value, sizeof value) == (ssize_t)sizeof value)
			;
		return 1;
	}
	return 0;
}

int audio_bus_alive(struct audio_bus *bus)
{
	return bus && !atomic_load(&bus->dead);
}

static const struct spa_dict *obj_props(struct obj *o)
{
	if (!o || !o->info)
		return NULL;
	if (o->kind == K_NODE)
		return ((struct pw_node_info *)o->info)->props;
	if (o->kind == K_DEVICE)
		return ((struct pw_device_info *)o->info)->props;
	if (o->kind == K_CLIENT)
		return ((struct pw_client_info *)o->info)->props;
	return NULL;
}

static struct route *node_route(struct audio_bus *bus, struct obj *node, struct obj **device_out)
{
	const struct spa_dict *props = obj_props(node);
	const char *device_id = prop(props, PW_KEY_DEVICE_ID);
	const char *profile = prop(props, "card.profile.device");
	if (!device_id[0] || !profile[0])
		return NULL;
	int32_t profile_device = (int32_t)strtol(profile, NULL, 10);
	unsigned long id = strtoul(device_id, NULL, 10);
	struct obj *device;
	spa_list_for_each(device, &bus->objects, link) {
		if (device->kind != K_DEVICE || !device->proxy || !device->info)
			continue;
		const char *own = prop(obj_props(device), PW_KEY_DEVICE_ID);
		if (!((own[0] && strcmp(own, device_id) == 0) || (!own[0] && id > 0 && device->id == id)))
			continue;
		for (uint32_t i = 0; i < device->route_count; i++) {
			struct route *route = &device->routes[i];
			if (route->valid && route->device == profile_device) {
				if (device_out)
					*device_out = device;
				return route;
			}
		}
		return NULL;
	}
	return NULL;
}

static int send_props(struct obj *node, struct obj *device, struct route *route, const struct spa_pod *props)
{
	if (!node || !node->proxy)
		return -1;
	if (!device || !device->proxy || !route)
		return pw_node_set_param((struct pw_node *)node->proxy, SPA_PARAM_Props, 0, props) < 0 ? -1 : 0;
	uint8_t buffer[1024];
	struct spa_pod_builder builder = SPA_POD_BUILDER_INIT(buffer, sizeof buffer);
	struct spa_pod_frame frame;
	spa_pod_builder_push_object(&builder, &frame, SPA_TYPE_OBJECT_ParamRoute, SPA_PARAM_Route);
	spa_pod_builder_prop(&builder, SPA_PARAM_ROUTE_index, 0);
	spa_pod_builder_int(&builder, route->index);
	spa_pod_builder_prop(&builder, SPA_PARAM_ROUTE_device, 0);
	spa_pod_builder_int(&builder, route->device);
	spa_pod_builder_prop(&builder, SPA_PARAM_ROUTE_props, 0);
	spa_pod_builder_primitive(&builder, props);
	spa_pod_builder_prop(&builder, SPA_PARAM_ROUTE_save, 0);
	spa_pod_builder_bool(&builder, true);
	const struct spa_pod *pod = spa_pod_builder_pop(&builder, &frame);
	if (!pod)
		return -1;
	return pw_device_set_param((struct pw_device *)device->proxy, SPA_PARAM_Route, 0, pod) < 0 ? -1 : 0;
}

static const struct spa_pod *props_pod(uint8_t *buffer, size_t size, bool mute_only, bool mute, float linear, uint32_t channels)
{
	struct spa_pod_builder builder = SPA_POD_BUILDER_INIT(buffer, size);
	struct spa_pod_frame frame;
	spa_pod_builder_push_object(&builder, &frame, SPA_TYPE_OBJECT_Props, SPA_PARAM_Props);
	if (mute_only) {
		spa_pod_builder_prop(&builder, SPA_PROP_mute, 0);
		spa_pod_builder_bool(&builder, mute);
	} else {
		float values[SPA_AUDIO_MAX_CHANNELS];
		channels = channels ? channels : 2;
		if (channels > SPA_AUDIO_MAX_CHANNELS)
			channels = SPA_AUDIO_MAX_CHANNELS;
		for (uint32_t i = 0; i < channels; i++)
			values[i] = linear;
		spa_pod_builder_prop(&builder, SPA_PROP_channelVolumes, 0);
		spa_pod_builder_array(&builder, sizeof(float), SPA_TYPE_Float, channels, values);
	}
	return spa_pod_builder_pop(&builder, &frame);
}

int audio_bus_set_volume(struct audio_bus *bus, uint32_t id, double level)
{
	if (!bus || !bus->loop || !bus->core)
		return -1;
	if (level < 0)
		level = 0;
	pw_thread_loop_lock(bus->loop);
	struct obj *node = find_obj(bus, id, K_NODE);
	if (!node || !node->proxy) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	struct obj *device = NULL;
	struct route *route = node_route(bus, node, &device);
	uint8_t buffer[512];
	const struct spa_pod *props = props_pod(buffer, sizeof buffer, false, false, (float)(level * level * level), node->vals.channels);
	int result = props ? send_props(node, device, route, props) : -1;
	pw_thread_loop_unlock(bus->loop);
	return result;
}

int audio_bus_set_mute(struct audio_bus *bus, uint32_t id, int mute)
{
	if (!bus || !bus->loop || !bus->core)
		return -1;
	pw_thread_loop_lock(bus->loop);
	struct obj *node = find_obj(bus, id, K_NODE);
	if (!node || !node->proxy) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	struct obj *device = NULL;
	struct route *route = node_route(bus, node, &device);
	uint8_t buffer[512];
	const struct spa_pod *props = props_pod(buffer, sizeof buffer, true, mute != 0, 0, 0);
	int result = props ? send_props(node, device, route, props) : -1;
	pw_thread_loop_unlock(bus->loop);
	return result;
}

int audio_bus_set_default(struct audio_bus *bus, uint32_t id)
{
	if (!bus || !bus->loop || !bus->core)
		return -1;
	pw_thread_loop_lock(bus->loop);
	struct obj *node = find_obj(bus, id, K_NODE);
	if (!node || !node->proxy || !node->info) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	const struct spa_dict *props = obj_props(node);
	const char *name = prop(props, PW_KEY_NODE_NAME);
	const char *media_class = prop(props, PW_KEY_MEDIA_CLASS);
	size_t length = strlen(media_class);
	const char *key = NULL;
	if (length > 9 && strcmp(media_class + length - 9, "/Internal") == 0) {
	} else if (strncmp(media_class, "Audio/Sink", 10) == 0)
		key = "audio.sink";
	else if (strncmp(media_class, "Audio/Source", 12) == 0)
		key = "audio.source";
	else if (strncmp(media_class, "Video/Source", 12) == 0)
		key = "video.source";
	if (!key || !name[0]) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	struct obj *meta = NULL, *o;
	spa_list_for_each(o, &bus->objects, link) {
		if (o->kind == K_METADATA && o->proxy && o->meta_name && strcmp(o->meta_name, "default") == 0) {
			meta = o;
			break;
		}
	}
	if (!meta) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	size_t need = strlen(name) * 2 + 32;
	char *value = malloc(need);
	if (!value) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	char *out = value;
	memcpy(out, "{\"name\":\"", 9);
	out += 9;
	for (const unsigned char *p = (const unsigned char *)name; *p; p++) {
		if (*p == '"' || *p == '\\')
			*out++ = '\\';
		*out++ = (char)*p;
	}
	memcpy(out, "\"}", 3);
	char configured[64], live[64];
	snprintf(configured, sizeof configured, "default.configured.%s", key);
	snprintf(live, sizeof live, "default.%s", key);
	int result = pw_metadata_set_property((struct pw_metadata *)meta->proxy, 0, configured, "Spa:String:JSON", value);
	if (result >= 0)
		result = pw_metadata_set_property((struct pw_metadata *)meta->proxy, 0, live, "Spa:String:JSON", value);
	free(value);
	pw_thread_loop_unlock(bus->loop);
	return result < 0 ? -1 : 0;
}

int audio_bus_set_profile(struct audio_bus *bus, uint32_t id, int32_t profile)
{
	if (!bus || !bus->loop || !bus->core)
		return -1;
	pw_thread_loop_lock(bus->loop);
	struct obj *device = find_obj(bus, id, K_DEVICE);
	if (!device || !device->proxy) {
		pw_thread_loop_unlock(bus->loop);
		return -1;
	}
	uint8_t buffer[512];
	struct spa_pod_builder builder = SPA_POD_BUILDER_INIT(buffer, sizeof buffer);
	struct spa_pod_frame frame;
	spa_pod_builder_push_object(&builder, &frame, SPA_TYPE_OBJECT_ParamProfile, SPA_PARAM_Profile);
	spa_pod_builder_prop(&builder, SPA_PARAM_PROFILE_index, 0);
	spa_pod_builder_int(&builder, profile);
	spa_pod_builder_prop(&builder, SPA_PARAM_PROFILE_save, 0);
	spa_pod_builder_bool(&builder, true);
	const struct spa_pod *pod = spa_pod_builder_pop(&builder, &frame);
	int result = pod ? pw_device_set_param((struct pw_device *)device->proxy, SPA_PARAM_Profile, 0, pod) : -1;
	pw_thread_loop_unlock(bus->loop);
	return result < 0 ? -1 : 0;
}

audio_bus *audio_bus_open(void)
{
	pw_init(NULL, NULL);
	struct audio_bus *bus = calloc(1, sizeof *bus);
	if (!bus)
		return NULL;
	spa_list_init(&bus->objects);
	bus->fd = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
	if (bus->fd < 0)
		goto fail;
	bus->loop = pw_thread_loop_new("dome-audio", NULL);
	if (!bus->loop)
		goto fail;
	bus->context = pw_context_new(pw_thread_loop_get_loop(bus->loop), NULL, 0);
	if (!bus->context)
		goto fail;
	struct pw_properties *props = pw_properties_new(PW_KEY_REMOTE_INTENTION, "manager", NULL);
	if (!props)
		goto fail;
	bus->core = pw_context_connect(bus->context, props, 0);
	if (!bus->core)
		goto fail;
	pw_core_add_listener(bus->core, &bus->core_listener, &core_events, bus);
	bus->registry = pw_core_get_registry(bus->core, PW_VERSION_REGISTRY, 0);
	if (!bus->registry)
		goto fail;
	pw_registry_add_listener(bus->registry, &bus->registry_listener, &registry_events, bus);
	if (pw_thread_loop_start(bus->loop) < 0)
		goto fail;
	bus->started = 1;
	mark_changed(bus);
	return bus;
fail:
	audio_bus_close(bus);
	return NULL;
}

void audio_bus_close(struct audio_bus *bus)
{
	if (!bus)
		return;
	if (bus->loop && bus->started)
		pw_thread_loop_lock(bus->loop);
	while (!spa_list_is_empty(&bus->objects)) {
		struct obj *o = spa_list_first(&bus->objects, struct obj, link);
		destroy_obj(o);
	}
	if (bus->loop && bus->started) {
		if (bus->registry) {
			spa_hook_remove(&bus->registry_listener);
			pw_proxy_destroy((struct pw_proxy *)bus->registry);
			bus->registry = NULL;
		}
		spa_hook_remove(&bus->core_listener);
		pw_thread_loop_unlock(bus->loop);
		pw_thread_loop_stop(bus->loop);
	} else if (bus->loop && bus->registry) {
		spa_hook_remove(&bus->registry_listener);
		pw_proxy_destroy((struct pw_proxy *)bus->registry);
		bus->registry = NULL;
	}
	if (bus->context)
		pw_context_destroy(bus->context);
	if (bus->loop)
		pw_thread_loop_destroy(bus->loop);
	if (bus->fd >= 0)
		close(bus->fd);
	free(bus->nodes);
	free(bus->clients);
	free(bus->devices);
	free(bus);
}

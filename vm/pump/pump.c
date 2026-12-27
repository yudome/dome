#include <gio/gio.h>
#include <gio/gunixfdlist.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#define CONSOLE "/org/qemu/Display1/Console_0"

static const char *listener_xml =
	"<node>"
	"<interface name='org.qemu.Display1.Listener'>"
	"<method name='Scanout'><arg type='u'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='ay'/></method>"
	"<method name='Update'><arg type='i'/><arg type='i'/><arg type='i'/><arg type='i'/><arg type='u'/><arg type='u'/><arg type='ay'/></method>"
	"<method name='UpdateDMABUF'><arg type='i'/><arg type='i'/><arg type='i'/><arg type='i'/></method>"
	"<method name='Disable'/>"
	"<method name='MouseSet'><arg type='i'/><arg type='i'/><arg type='i'/></method>"
	"<method name='CursorDefine'><arg type='i'/><arg type='i'/><arg type='i'/><arg type='i'/><arg type='ay'/></method>"
	"<property name='Interfaces' type='as' access='read'/>"
	"</interface>"
	"<interface name='org.qemu.Display1.Listener.Unix.Map'>"
	"<method name='ScanoutMap'><arg type='h'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='u'/></method>"
	"<method name='UpdateMap'><arg type='i'/><arg type='i'/><arg type='i'/><arg type='i'/></method>"
	"</interface>"
	"<interface name='org.qemu.Display1.Listener.Unix.ScanoutDMABUF2'>"
	"<method name='ScanoutDMABUF2'><arg type='ah'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='au'/><arg type='au'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='u'/><arg type='t'/><arg type='b'/></method>"
	"</interface>"
	"</node>";

static GDBusConnection *control;
static int width = 1536, height = 864;

static int qmp_connect(const char *path) {
	int fd = socket(AF_UNIX, SOCK_STREAM, 0);
	struct sockaddr_un addr = { .sun_family = AF_UNIX };
	snprintf(addr.sun_path, sizeof addr.sun_path, "%s", path);
	if (connect(fd, (struct sockaddr *)&addr, sizeof addr) < 0) {
		close(fd);
		return -1;
	}
	return fd;
}

static gboolean qmp_send(int fd, const char *body, int pass) {
	g_autofree char *line = g_strconcat(body, "\n", NULL);
	struct iovec iov = { line, strlen(line) };
	char control_buf[CMSG_SPACE(sizeof(int))] = { 0 };
	struct msghdr message = { .msg_iov = &iov, .msg_iovlen = 1 };
	if (pass >= 0) {
		message.msg_control = control_buf;
		message.msg_controllen = sizeof control_buf;
		struct cmsghdr *header = CMSG_FIRSTHDR(&message);
		header->cmsg_level = SOL_SOCKET;
		header->cmsg_type = SCM_RIGHTS;
		header->cmsg_len = CMSG_LEN(sizeof(int));
		memcpy(CMSG_DATA(header), &pass, sizeof(int));
	}
	return sendmsg(fd, &message, 0) == (ssize_t)iov.iov_len;
}

static gboolean qmp_wait(int fd, const char *needle) {
	g_autoptr(GString) said = g_string_new(NULL);
	char buf[8192];
	for (;;) {
		ssize_t n = recv(fd, buf, sizeof buf, 0);
		if (n <= 0) return FALSE;
		g_string_append_len(said, buf, n);
		char *end;
		while ((end = strchr(said->str, '\n'))) {
			*end = 0;
			if (strstr(said->str, "error")) return FALSE;
			if (strstr(said->str, needle)) return TRUE;
			g_string_erase(said, 0, end - said->str + 1);
		}
	}
}

static GDBusConnection *peer(int fd, GDBusConnectionFlags flags) {
	g_autoptr(GSocket) socket = g_socket_new_from_fd(fd, NULL);
	if (!socket) return NULL;
	g_autoptr(GSocketConnection) stream = g_socket_connection_factory_create_connection(socket);
	return g_dbus_connection_new_sync(G_IO_STREAM(stream), NULL, G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT | flags, NULL, NULL, NULL);
}

static gboolean connect_control(int qmp) {
	int pair[2];
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair) < 0) return FALSE;
	if (!qmp_send(qmp, "{\"execute\":\"getfd\",\"arguments\":{\"fdname\":\"viewer\"}}", pair[1])) return FALSE;
	if (!qmp_wait(qmp, "\"return\"")) return FALSE;
	close(pair[1]);
	if (!qmp_send(qmp, "{\"execute\":\"add_client\",\"arguments\":{\"protocol\":\"@dbus-display\",\"fdname\":\"viewer\"}}", -1)) return FALSE;
	if (!qmp_wait(qmp, "\"return\"")) return FALSE;
	control = peer(pair[0], G_DBUS_CONNECTION_FLAGS_NONE);
	return control != NULL;
}

static void set_size(int w, int h) {
	g_autoptr(GVariant) reply = g_dbus_connection_call_sync(control, NULL, CONSOLE, "org.qemu.Display1.Console", "SetUIInfo",
		g_variant_new("(qqiiuu)", 600, 340, 0, 0, w, h), NULL, G_DBUS_CALL_FLAGS_NONE, 5000, NULL, NULL);
}

static void on_method(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface, const gchar *method,
                      GVariant *params, GDBusMethodInvocation *invocation, gpointer user) {
	g_dbus_method_invocation_return_value(invocation, NULL);
}

static GVariant *on_property(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface, const gchar *property,
                             GError **error, gpointer user) {
	const gchar *list[] = { "org.qemu.Display1.Listener", "org.qemu.Display1.Listener.Unix.Map",
		"org.qemu.Display1.Listener.Unix.ScanoutDMABUF2", NULL };
	return g_variant_new_strv(list, -1);
}

static gboolean connect_listener(void) {
	static const GDBusInterfaceVTable vtable = { on_method, on_property, NULL, { NULL } };
	int pair[2];
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair) < 0) return FALSE;
	g_autoptr(GUnixFDList) fds = g_unix_fd_list_new();
	g_unix_fd_list_append(fds, pair[1], NULL);
	close(pair[1]);
	g_dbus_connection_call_with_unix_fd_list(control, NULL, CONSOLE, "org.qemu.Display1.Console", "RegisterListener",
		g_variant_new("(h)", 0), NULL, G_DBUS_CALL_FLAGS_NONE, 5000, fds, NULL, NULL, NULL);
	GDBusConnection *listener = peer(pair[0], G_DBUS_CONNECTION_FLAGS_DELAY_MESSAGE_PROCESSING);
	if (!listener) return FALSE;
	g_autoptr(GDBusNodeInfo) info = g_dbus_node_info_new_for_xml(listener_xml, NULL);
	for (int i = 0; info && info->interfaces[i]; i++)
		g_dbus_connection_register_object(listener, "/org/qemu/Display1/Listener", info->interfaces[i], &vtable, NULL, NULL, NULL);
	g_dbus_connection_start_message_processing(listener);
	return TRUE;
}

static gboolean restore_size(gpointer data) {
	set_size(width, height);
	return G_SOURCE_REMOVE;
}

static gboolean nudge_size(gpointer data) {
	if (width > 1 && height > 1) {
		set_size(width / 2, height / 2);
		g_timeout_add(700, restore_size, NULL);
	}
	return G_SOURCE_REMOVE;
}

int main(int argc, char **argv) {
	const char *path = NULL;
	for (int i = 1; i + 1 < argc; i++) {
		if (!strcmp(argv[i], "--qmp")) path = argv[++i];
		else if (!strcmp(argv[i], "--width")) width = atoi(argv[++i]);
		else if (!strcmp(argv[i], "--height")) height = atoi(argv[++i]);
	}
	if (!path) return 2;
	int qmp = qmp_connect(path);
	if (qmp < 0) return 1;
	qmp_send(qmp, "{\"execute\":\"qmp_capabilities\"}", -1);
	gboolean connected = connect_control(qmp);
	close(qmp);
	if (!connected) return 1;
	if (width > 0 && height > 0) set_size(width, height);
	if (!connect_listener()) return 1;
	g_timeout_add(600, nudge_size, NULL);
	g_main_loop_run(g_main_loop_new(NULL, FALSE));
	return 0;
}

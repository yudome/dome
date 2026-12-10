pragma Singleton

import QtQuick
import Quickshell
import qs

QtObject {
	id: root

	readonly property var source: Yudae.tailscale

	readonly property string state: root.source.state || "off"
	readonly property string service: root.source.service || "running"
	readonly property bool busy: root.source.busy === true
	readonly property string tailnet: root.source.tailnet || ""
	readonly property var user: root.source.user || ({})
	readonly property var peers: root.source.peers || []

	function up() {
		Yudae.cmd("tailscale", { up: true });
	}

	function down() {
		Yudae.cmd("tailscale", { down: true });
	}

	function startService() {
		Yudae.cmd("tailscale", { service: "start" });
	}

	function login() {
		Yudae.cmd("tailscale", { login: true });
	}

	function copy(value) {
		Yudae.cmd("tailscale", { copy: String(value) });
	}
}

pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import qs

// The daemon's state, read over its unix socket. Everything here is a view of
// what yudaemond already worked out: the agent state, the sessions, the plans,
// the done list and the pointer. Nothing is fetched or parsed here.
QtObject {
	id: root

	readonly property string socketPath: (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/yudaemond.sock"

	// Whether the socket to the daemon is up.
	property bool connected: false

	readonly property QtObject parts: QtObject {
		property var agentName
		property var apps
		property var audio
		property var bar
		property var calendar
		property var codex
		property var display
		property var github
		property var icons
		property var ink
		property var input
		property var launcher
		property var lockscreen
		property var lupa
		property var speech
		property var media
		property var network
		property var notifications
		property var opencode
		property var plugins
		property var screen
		property var screenshot
		property var settings
		property var subscriptions
		property var system
		property var tailscale
		property var tray
		property var wallpaper
		property var weather
		property var windows
		property var workspaces
	}

	property real base: -1
	property bool resyncing: false

	// The pointer position, for the face to look at.
	property var cursor: ({ valid: false, x: 0, y: 0 })

	readonly property var opencode: root.parts.opencode || ({})
	readonly property var codex: root.parts.codex || ({})

	readonly property string state: root.lupa.bar || root.opencode.state || "idle"
	readonly property string detailText: root.opencode.detail || ""
	readonly property string usageError: root.opencode.usageError || ""
	readonly property string codexError: root.codex.failure || ""
	readonly property bool online: root.opencode.connected === true

	readonly property var subscriptionsState: root.parts.subscriptions || ({})
	readonly property string planError: root.subscriptionsState.failure || ""
	readonly property var plans: root.subscriptionsState.plans || []
	readonly property var planRings: root.subscriptionsState.rings || []
	readonly property var doneSessions: root.opencode.done || []
	readonly property var working: root.opencode.working || []

	property bool gazeWanted: false

	function watchGaze(flag) {
		root.gazeWanted = flag === true;
		root.send({ gaze: root.gazeWanted });
	}

	readonly property var notifications: root.parts.notifications || ({})
	readonly property var shellPlugins: root.parts.plugins ? (root.parts.plugins.shell || []) : []
	readonly property var themes: root.parts.plugins ? (root.parts.plugins.themes || []) : []

	readonly property var workspaces: root.parts.workspaces || ({})
	readonly property var tray: root.parts.tray || []
	readonly property var github: root.parts.github || ({})
	readonly property var tailscale: root.parts.tailscale || ({})
	readonly property string agentName: root.parts.agentName || ""
	readonly property var weatherState: root.parts.weather || ({})

	readonly property var calendarState: root.parts.calendar || ({})
	readonly property var mediaState: root.parts.media || ({})

	readonly property var screenState: root.parts.screen || ({})
	readonly property var screenBorder: root.screenState.border || ({})
	readonly property var screenShadow: root.screenState.shadow || ({ enabled: true, range: 48, offsetX: 0, offsetY: 14, alpha: 1, contact: 0 })
	readonly property var network: root.parts.network || ({})

	readonly property var settings: root.parts.settings || ({})
	readonly property var displayState: root.parts.display || ({})

	readonly property string screenRaw: root.screenState.raw || ""

	readonly property var icons: root.parts.icons || ({})
	property var launcherPart: null
	readonly property var launcher: root.launcherPart || root.parts.launcher || ({})
	readonly property var ink: root.parts.ink || ({})
	readonly property var lockscreen: root.parts.lockscreen || ({})
	readonly property var lupa: root.parts.lupa || ({})
	readonly property var lupaPointer: root.parts.input ? root.parts.input.pointer || null : null
	readonly property var speech: root.parts.speech || ({})
	readonly property bool locked: root.lockscreen.locked === true
	readonly property var windows: root.parts.windows ? (root.parts.windows.list || []) : []
	readonly property string windowsEmpty: root.parts.windows ? (root.parts.windows.empty || "") : ""

	readonly property var bar: root.parts.bar || ({})
	readonly property var wallpaper: root.parts.wallpaper || ({})

	readonly property var audio: root.parts.audio || ({})
	readonly property var audioNodes: root.audio.nodes || []

	property var pending: []

	function request(target, method, args, callback) {
		root.pending.push(callback || null);
		root.send({ call: { target: target, method: method, args: args || ({}) } });
	}

	readonly property var appsEntries: (root.parts.apps && root.parts.apps.entries) || ({})
	readonly property var system: root.parts.system || ({})
	readonly property bool awakeWanted: root.system.awake ? root.system.awake.want === true : false

	function cmd(name, body) {
		root.send({ cmd: { [name]: body } });
	}

	function dismiss(id) {
		root.send({ dismiss: id });
	}

	function refresh() {
		root.send({ refresh: true });
	}

	function send(message) {
		if (!root.socket.connected)
			return;

		root.socket.write(JSON.stringify(message) + "\n");
		root.socket.flush();
	}

	function receive(line) {
		const text = String(line).trim();

		if (text === "")
			return;

		let message;

		try {
			message = JSON.parse(text);
		} catch (error) {
			return;
		}

		if (message.t === "gaze") {
			root.cursor = { valid: true, x: message.x, y: message.y };
			return;
		}

		if (message.t === "part") {
			if (message.key === "launcher")
				root.launcherPart = message.value;
			else if (message.key in root.parts)
				root.parts[message.key] = message.value;

			return;
		}

		if (message.ok !== undefined) {
			if (root.pending.length > 0) {
				const callback = root.pending.shift();
				if (callback)
					callback(message.ok ? message.result : null);
			}

			return;
		}

		if (message.t === "delta" && message.base !== root.base) {
			root.resync();
			return;
		}

		root.base = message.rev;
		root.resyncing = false;

		for (const key in message) {
			if (key !== "rev" && key !== "ts" && key !== "t" && key !== "base" && key in root.parts)
				root.parts[key] = message[key];
		}

		if (message.launcher !== undefined)
			root.launcherPart = null;
	}

	function resync() {
		if (root.resyncing)
			return;

		root.resyncing = true;
		root.send({ sync: true, delta: true });
	}

	property Socket socket: Socket {
		path: root.socketPath

		parser: SplitParser {
			splitMarker: "\n"

			onRead: function (line) { root.receive(line); }
		}

		onConnectionStateChanged: {
			root.connected = root.socket.connected;

			if (root.socket.connected) {
				root.base = -1;
				root.resyncing = true;
				root.send({ sync: true, delta: true });

				if (root.gazeWanted)
					root.send({ gaze: true });
			}
		}
	}

	// The daemon may start, restart or stop at any time. Reconnecting on a
	// timer keeps the bar in step without anything else watching the socket.
	property Timer retry: Timer {
		interval: 1000
		running: !root.connected
		repeat: true

		onTriggered: if (!root.socket.connected)
			root.socket.connected = true
	}

	Component.onCompleted: root.socket.connected = true
}

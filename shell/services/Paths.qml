pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

Scope {
	id: root

	property string machine: ""
	readonly property string profileDir: root.machine === "" ? "" : "/var/tmp/yudae-lockscreen/" + root.machine
	readonly property string stateDir: (Quickshell.env("XDG_STATE_HOME") || Quickshell.env("HOME") + "/.local/state") + "/yudae"
	readonly property string cacheDir: (Quickshell.env("XDG_CACHE_HOME") || Quickshell.env("HOME") + "/.cache") + "/yudae"
	readonly property string dataDir: Quickshell.env("XDG_DATA_HOME") || Quickshell.env("HOME") + "/.local/share"

	FileView {
		id: machineFile

		path: "/etc/machine-id"
		printErrors: false
		blockLoading: true
		onLoaded: root.machine = text().trim() || "local"
		onLoadFailed: root.machine = "local"
	}

	Component.onCompleted: root.machine = machineFile.text().trim() || "local"
}

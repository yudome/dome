import QtQuick
import Quickshell
import Quickshell.Io

Scope {
	id: root

	property string machine: ""
	property var body: ({})

	function parse(text) {
		try {
			return JSON.parse(text);
		} catch (error) {
			return ({});
		}
	}

	FileView {
		path: "/etc/machine-id"
		printErrors: false
		onLoaded: root.machine = text().trim() || "local"
		onLoadFailed: root.machine = "local"
	}

	FileView {
		id: profileFile

		path: root.machine === "" ? "" : "/var/tmp/yudae-lockscreen/" + root.machine + "/profile.json"
		watchChanges: true
		printErrors: false
		onFileChanged: reload()
		onLoaded: root.body = root.parse(text())
	}

	Timer {
		interval: 2000
		repeat: true
		running: root.machine !== "" && Object.keys(root.body).length === 0
		onTriggered: root.body = root.parse(profileFile.text())
	}
}

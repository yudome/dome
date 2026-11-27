import QtQuick
import Quickshell
import Quickshell.Io

Scope {
	id: root

	required property string folder
	property string machine: ""
	property var repoBody: ({})
	property var spareBody: ({})

	readonly property var body: Object.keys(root.repoBody).length > 0 ? root.repoBody : root.spareBody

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
		id: repoFile

		path: root.machine === "" ? "" : root.folder + "/" + root.machine + "/profile.json"
		watchChanges: true
		printErrors: false
		onFileChanged: reload()
		onLoaded: root.repoBody = root.parse(text())
	}

	FileView {
		id: spareFile

		path: root.machine === "" ? "" : "/var/tmp/yudae-lockscreen/" + root.machine + "/profile.json"
		watchChanges: true
		printErrors: false
		onFileChanged: reload()
		onLoaded: root.spareBody = root.parse(text())
	}

	Timer {
		interval: 2000
		repeat: true
		running: root.machine !== "" && Object.keys(root.body).length === 0
		onTriggered: {
			repoFile.reload();
			spareFile.reload();
		}
	}
}

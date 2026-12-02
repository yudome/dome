pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

QtObject {
	id: root

	readonly property string repoDir: Quickshell.shellDir + "/.."
	readonly property string cacheDir: root.repoDir + "/" + root.cacheRel
	property string cacheRel: "cache/.shell"

	property FileView configFile: FileView {
		path: root.repoDir + "/shell/config/paths.toml"
		watchChanges: true
		printErrors: false

		onLoaded: {
			const found = text().match(/^\s*cacheDir\s*=\s*"([^"]+)"/m);
			if (found)
				root.cacheRel = found[1];
		}
	}
}

pragma Singleton

import QtQuick
import qs

QtObject {
	id: root

	readonly property var source: Yudae.parts.screenshot || ({})
	readonly property var latest: root.source.latest || null
	readonly property string after: root.source.after || ""
	readonly property var thumb: root.source.thumb || ({})

	readonly property string path: root.latest ? (root.latest.path || "") : ""

	function open() {
		Yudae.cmd("screenshot", { open: true });
	}

	function dismiss() {
		Yudae.cmd("screenshot", { dismiss: true });
	}
}

pragma Singleton

import QtQuick
import Quickshell
import qs

QtObject {
	id: root

	signal arrived(var notification)

	readonly property var source: Yudae.notifications
	readonly property var list: root.source.list || []
	readonly property int count: root.list.length
	readonly property bool empty: root.count === 0

	property real seen: -1

	function announce() {
		const source = root.source;
		const seq = source.seq || 0;
		const list = source.list || [];

		if (root.seen < 0) {
			root.seen = seq;
			return;
		}

		if (seq === root.seen)
			return;

		root.seen = seq;

		for (let i = 0; i < list.length; i++) {
			if (list[i].id !== source.last)
				continue;

			AppIcons.walkPid(list[i].senderPid);
			root.arrived(list[i]);
			return;
		}
	}

	onSourceChanged: root.announce()

	function timeoutOf(notification) {
		if (notification && notification.urgent === true)
			return 0;

		return notification && notification.timeout > 0 ? notification.timeout : Config.notifyTimeout;
	}

	function dismiss(row) {
		if (row)
			Yudae.cmd("notifications", { dismiss: row.id });
	}

	function dismissAll() {
		Yudae.cmd("notifications", { dismissAll: true });
	}

	function invoke(row, key) {
		Yudae.cmd("notifications", { invoke: { id: row.id, key: key } });
	}
}

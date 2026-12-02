import QtQuick

QtObject {
	id: root

	property int count: 0
	property int index: -1
	property bool wrap: false
	property bool live: true

	readonly property bool shown: root.index >= 0 && root.index < root.count

	function move(step) {
		if (root.count <= 0) {
			root.index = -1;
			return;
		}

		if (!root.shown) {
			root.index = 0;
			return;
		}

		root.index = root.wrap
			? ((root.index + step) % root.count + root.count) % root.count
			: Math.max(0, Math.min(root.index + step, root.count - 1));
	}

	function show() {
		if (!root.shown && root.count > 0)
			root.index = 0;
	}

	function reset() {
		root.index = -1;
	}

	onLiveChanged: if (!root.live) root.reset()

	onCountChanged: {
		if (root.count <= 0)
			root.index = -1;
		else if (root.index >= root.count)
			root.index = root.count - 1;
	}
}

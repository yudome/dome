pragma Singleton

import QtQuick
import qs
import qs.services

QtObject {
	id: root

	readonly property var letters: ({ j: "down", k: "up", h: "left", l: "right" })
	readonly property var arrows: ({ [Qt.Key_Down]: "down", [Qt.Key_Up]: "up", [Qt.Key_Left]: "left", [Qt.Key_Right]: "right" })
	readonly property var aliases: ({
		[Qt.Key_Escape]: "escape",
		[Qt.Key_Return]: "accept",
		[Qt.Key_Enter]: "accept",
		[Qt.Key_Space]: "space",
		[Qt.Key_Tab]: "tab"
	})

	readonly property var cancel: (event) => event.key === Qt.Key_Escape
	readonly property var accept: (event) => event.key === Qt.Key_Return || event.key === Qt.Key_Enter
	readonly property var save: (event) => event.key === Qt.Key_S && (event.modifiers & Qt.ControlModifier)
	readonly property var hint: (event) => event.text === Config.procHintKey

	readonly property var axis: (dir, step, page) => ({ down: step, up: -step, right: page, left: -page })[dir] || 0
	readonly property var direction: (event) => root.letters[event.text] || root.arrows[event.key] || ""
	readonly property var name: (event) => root.aliases[event.key] || root.direction(event) || event.text || ""
	readonly property var delta: (event, step, page) => root.axis(root.direction(event), step, page)
	readonly property var arrow: (event, step, page) => root.axis(root.arrows[event.key] || "", step, page)

	function act(event, keys, name) {
		const action = keys[name !== undefined ? name : root.name(event)];

		if (action === undefined)
			return false;

		action(event);
		event.accepted = true;
		return true;
	}
}

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.ui

PanelWindow {
	id: root

	property var bubble: null
	property bool hushed: false

	readonly property var place: root.bubble ? Quickshell.screens.find(function (s) {
		return root.bubble.x >= s.x && root.bubble.x < s.x + s.width && root.bubble.y >= s.y && root.bubble.y < s.y + s.height;
	}) || null : null

	screen: root.place
	visible: root.place !== null && root.bubble.text !== "" && !root.hushed && !away.done
	anchors.top: true
	anchors.left: true
	margins.left: root.place ? root.bubble.x - root.place.x + (root.bubble.side === "left" ? root.bubble.w - root.implicitWidth : 0) : 0
	margins.top: root.place ? root.bubble.y - root.place.y : 0
	implicitWidth: root.bubble ? Math.max(1, Math.min(root.bubble.w, Math.ceil(whole.advanceWidth) + Config.gapsOut * 2 + 1)) : 1
	implicitHeight: Math.max(1, words.implicitHeight + Config.gapsOut * 2)
	exclusiveZone: -1
	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-bubble"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	mask: Region {
	}

	onBubbleChanged: {
		away.done = false;
		away.restart();
	}

	TextMetrics {
		id: whole

		font: words.font
		text: words.text
	}

	Timer {
		id: away

		property bool done: false

		interval: Config.lupaBubbleMs
		onTriggered: away.done = true
	}

	Rectangle {
		anchors.fill: parent
		color: Config.surface
		border.width: Config.popupBorderWidth
		border.color: Config.foreground

		Label {
			id: words

			anchors.fill: parent
			anchors.margins: Config.gapsOut
			wrapMode: Text.Wrap
			maximumLineCount: 6
			textFormat: Text.PlainText
			text: root.bubble ? root.bubble.text : ""
		}
	}
}

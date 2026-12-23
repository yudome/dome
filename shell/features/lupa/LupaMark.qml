import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.ui

PanelWindow {
	id: root

	required property var spot
	property color ink: Config.foreground
	property color edge: Config.foreground
	property bool shown: true

	readonly property var place: Yard.screenAt(root.spot)
	readonly property real reach: Config.lupaMarkGap + Config.lupaMarkWidth + 1

	screen: root.place
	visible: root.place !== null && root.shown
	anchors.top: true
	anchors.left: true
	margins.left: root.place ? root.spot.x - root.place.x - root.reach : 0
	margins.top: root.place ? root.spot.y - root.place.y - root.reach : 0
	implicitWidth: root.spot ? root.spot.w + root.reach * 2 : 1
	implicitHeight: root.spot ? root.spot.h + root.reach * 2 : 1
	exclusiveZone: -1
	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-mark"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	mask: Region {
	}

	Rectangle {
		anchors.fill: parent
		radius: Config.lupaMarkRadius
		color: "transparent"
		border.width: 1
		border.color: root.edge
		opacity: ring.opacity
	}

	Rectangle {
		id: ring

		anchors.fill: parent
		anchors.margins: 1
		radius: Config.lupaMarkRadius
		color: "transparent"
		border.width: Config.lupaMarkWidth
		border.color: root.ink
		opacity: root.visible ? 1 : 0

		Fade on opacity {
			duration: Config.lupaPopMs
		}
	}
}

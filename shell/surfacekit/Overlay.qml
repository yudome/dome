import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.ui

PanelWindow {
	id: root

	property bool shown: false
	property bool alwaysMapped: false
	property bool grabKeyboard: true
	property bool scrim: false
	property Item frame: null

	readonly property bool configured: root.screen !== null && root.width === root.screen.width && root.height > 1

	signal dismissed()

	anchors.top: true
	anchors.left: true
	anchors.bottom: true
	anchors.right: true

	implicitWidth: root.screen ? root.screen.width : 1
	implicitHeight: root.screen ? root.screen.height : 1

	exclusiveZone: -1
	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.keyboardFocus: root.shown && root.grabKeyboard ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
	WlrLayershell.focusable: true

	visible: root.alwaysMapped || root.shown || (root.frame !== null && root.frame.opacity > 0)

	Region {
		id: emptyRegion

		width: 0
		height: 0
	}

	mask: root.shown ? null : emptyRegion

	Rectangle {
		anchors.fill: parent
		visible: root.scrim
		color: Config.surface
		opacity: root.shown ? Config.wallpaperScrim : 0

		Fade on opacity {
			duration: Config.wallpaperScrimMs
		}
	}

	MouseArea {
		id: backdrop

		anchors.fill: parent
		enabled: root.shown

		onClicked: function (mouse) {
			if (root.frame === null || !root.frame.contains(root.frame.mapFromItem(backdrop, mouse.x, mouse.y)))
				root.dismissed();
		}
	}
}

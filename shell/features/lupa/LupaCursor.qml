import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Wayland
import qs
import qs.services
import qs.ui

PanelWindow {
	id: root

	property var pointer: null

	readonly property var place: root.pointer ? Quickshell.screens.find(function (s) {
		return root.pointer.x >= s.x && root.pointer.x < s.x + s.width && root.pointer.y >= s.y && root.pointer.y < s.y + s.height;
	}) || null : null

	property var trail: []

	screen: root.place
	visible: root.place !== null
	anchors.top: true
	anchors.left: true
	anchors.bottom: true
	anchors.right: true
	exclusiveZone: -1
	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-cursor"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	mask: Region {
	}

	onVisibleChanged: root.trail = []

	function mark() {
		if (!root.visible)
			return;

		root.trail = root.trail.concat([Qt.point(hand.x, hand.y)]).slice(-Config.lupaTrailCount);
		rest.restart();
	}

	Timer {
		id: rest

		interval: Config.popupFadeMs
		onTriggered: root.trail = []
	}

	Shape {
		anchors.fill: parent
		visible: root.trail.length > 1
		opacity: Config.lupaTrailOpacity
		preferredRendererType: Shape.CurveRenderer

		ShapePath {
			fillColor: "transparent"
			strokeColor: Config.foreground
			strokeWidth: Config.lupaTrailWidth
			capStyle: ShapePath.RoundCap
			joinStyle: ShapePath.RoundJoin

			PathPolyline {
				path: root.trail
			}
		}
	}

	Item {
		id: hand

		x: root.place ? root.pointer.x - root.place.x : 0
		y: root.place ? root.pointer.y - root.place.y : 0
		onXChanged: root.mark()
		onYChanged: root.mark()

		Fade on x {
			duration: Config.lupaCursorMs
		}

		Fade on y {
			duration: Config.lupaCursorMs
		}

		Image {
			x: -Config.lupaCursorHotspot
			y: -Config.lupaCursorHotspot
			width: Config.lupaCursorSize
			height: Config.lupaCursorSize
			sourceSize: Qt.size(width * Screen.devicePixelRatio, height * Screen.devicePixelRatio)
			source: root.pointer ? "file://" + Paths.dataDir + "/yudae/lupa-cursors/" + Config.lupaCursorVariant + "/" + root.pointer.shape + ".png" : ""
		}

		TextPill {
			x: hand.x + Config.lupaCursorSize / 2 + width > root.width ? -Config.lupaCursorSize / 2 - width : Config.lupaCursorSize / 2
			y: hand.y + Config.lupaCursorSize / 2 + height > root.height ? -Config.lupaCursorSize / 2 - height : Config.lupaCursorSize / 2
			size: "small"
			text: Config.lupaName
			shadow: true
		}
	}
}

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
	property var stroke: null
	property color ink: Config.foreground

	readonly property var place: Yard.screenAt(root.pointer)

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

	Rectangle {
		id: sweep

		readonly property var from: root.stroke ? root.stroke.target : null
		readonly property var to: root.stroke ? root.stroke.to : null
		readonly property real startX: from && root.place ? from.x + from.w / 2 - root.place.x : 0
		readonly property real startY: from && root.place ? from.y + from.h / 2 - root.place.y : 0
		readonly property real spanX: to && root.place ? to.x + to.w / 2 - root.place.x - startX : 0
		readonly property real spanY: to && root.place ? to.y + to.h / 2 - root.place.y - startY : 0
		readonly property real reach: Math.hypot(spanX, spanY)
		property real drawn: 0

		visible: root.stroke !== null
		x: startX - height / 2
		y: startY - height / 2
		width: height + reach * drawn
		height: Config.lupaStrokeWidth
		radius: height / 2
		color: root.ink
		opacity: Config.lupaStrokeOpacity

		transform: Rotation {
			origin.x: sweep.height / 2
			origin.y: sweep.height / 2
			angle: Math.atan2(sweep.spanY, sweep.spanX) * 180 / Math.PI
		}

		NumberAnimation on drawn {
			running: root.stroke !== null
			from: 0
			to: 1
			duration: Config.lupaStrokeMs
			easing.type: Easing.InOutQuad
		}
	}

	Item {
		id: hand

		x: root.place ? root.pointer.x - root.place.x + (root.stroke ? sweep.spanX * sweep.drawn : 0) : 0
		y: root.place ? root.pointer.y - root.place.y + (root.stroke ? sweep.spanY * sweep.drawn : 0) : 0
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

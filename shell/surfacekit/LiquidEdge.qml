import QtQuick
import QtQuick.Shapes
import qs

Item {
	id: root

	property string edge: "top"
	property string curves: "left"
	property real slope: Config.liquidSlope
	property real progress: 0
	property color fill: Config.surfaceTranslucent
	default property alias content: slot.data
	readonly property Item maskItem: blob

	readonly property string side: root.curves === "right" || root.curves === "both" ? root.curves : "left"
	readonly property bool up: root.edge === "bottom"
	readonly property bool leftCurved: root.side === "left" || root.side === "both"
	readonly property bool rightCurved: root.side === "right" || root.side === "both"
	readonly property real run: Math.max(0, Math.min(root.slope, root.width / (root.side === "both" ? 2 : 1)))
	readonly property real leftInset: root.leftCurved ? root.run : 0
	readonly property real rightInset: root.rightCurved ? root.run : 0
	readonly property rect body: Qt.rect(root.leftInset, 0, Math.max(0, root.width - root.leftInset - root.rightInset), root.height)
	readonly property real amount: Math.max(0, Math.min(1, root.progress))
	readonly property real reveal: root.ease(Math.max(0, Math.min(1, (root.amount - 0.72) / 0.28)))
	readonly property real bandHeight: Math.max(0, root.height * root.amount)
	readonly property real surfaceY: root.up ? root.bandHeight : 0
	readonly property real freeY: root.up ? 0 : root.bandHeight
	readonly property real freeRight: root.width - root.rightInset
	readonly property real freeLeft: root.leftInset
	readonly property real rightControlX: root.rightCurved ? root.width - root.run * 0.5 : root.width
	readonly property real leftControlX: root.leftCurved ? root.run * 0.5 : 0

	Shape {
		id: blob

		x: 0
		y: root.up ? root.height - root.bandHeight : 0
		width: root.width
		height: root.bandHeight
		visible: root.amount > 0
		preferredRendererType: Shape.CurveRenderer
		asynchronous: false

		ShapePath {
			strokeColor: "transparent"
			fillColor: root.fill
			startX: 0
			startY: root.surfaceY

			PathLine {
				x: root.width
				y: root.surfaceY
			}

			PathCubic {
				x: root.freeRight
				y: root.freeY
				control1X: root.rightControlX
				control1Y: root.surfaceY
				control2X: root.rightControlX
				control2Y: root.freeY
			}

			PathLine {
				x: root.freeLeft
				y: root.freeY
			}

			PathCubic {
				x: 0
				y: root.surfaceY
				control1X: root.leftControlX
				control1Y: root.freeY
				control2X: root.leftControlX
				control2Y: root.surfaceY
			}
		}
	}

	Item {
		id: slot

		anchors.fill: parent
		opacity: root.reveal
		visible: root.reveal > 0
	}

	function ease(value) {
		const x = Math.max(0, Math.min(1, value));

		return x * x * (3 - 2 * x);
	}
}

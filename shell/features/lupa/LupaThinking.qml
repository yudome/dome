import QtQuick
import Yudae.Native
import qs

Item {
	id: root

	readonly property real size: Config.lupaThinkSize
	readonly property real radiusPx: (root.size - Config.lupaThinkRingWidth) / 2
	readonly property real extent: root.size / (2 * root.radiusPx)
	readonly property real pixel: 1 / root.radiusPx
	readonly property real frontHalf: Config.lupaThinkRingWidth * 0.5 / root.radiusPx
	readonly property real backHalf: Config.lupaThinkBackWidth * 0.5 / root.radiusPx
	property real angle: 0

	implicitWidth: root.size
	implicitHeight: root.size
	width: root.size
	height: root.size

	NumberAnimation on angle {
		from: 0
		to: 360
		duration: Config.lupaThinkMs
		loops: Animation.Infinite
		running: root.visible && root.Window.window !== null && root.Window.window.visible
		easing.type: Easing.Linear
	}

	ShaderEffect {
		anchors.fill: parent
		property real angle: root.angle
		property real extent: root.extent
		property real pixel: root.pixel
		property real backOpacity: Config.lupaThinkBackOpacity
		property real frontHalf: root.frontHalf
		property real backHalf: root.backHalf
		property real ringCount: Config.lupaThinkCount
		property color ink: Config.foreground
		fragmentShader: "qrc:/yudae/shaders/lupa-sphere.frag.qsb"
	}
}

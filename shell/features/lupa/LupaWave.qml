import QtQuick
import qs
import qs.ui

Pressable {
	id: root

	property real level: 0
	property bool paused: false
	property color ink: Config.surface

	readonly property var shape: [0.45, 0.8, 1, 0.7, 0.4]

	implicitWidth: bars.width
	implicitHeight: Config.lupaTextSize + Config.gapsIn

	opacity: root.paused ? Config.disabledOpacity : 1

	Accessible.name: root.paused ? Config.lupaResume : Config.lupaPause

	Row {
		id: bars

		height: parent.height
		spacing: Config.lupaMarkWidth + 1

		Repeater {
			model: root.shape

			Rectangle {
				required property real modelData

				anchors.verticalCenter: parent.verticalCenter
				width: Config.lupaMarkWidth + 1
				height: Math.max(width, bars.height * Math.min(1, 0.2 + (root.paused ? 0 : root.level) * modelData))
				radius: width / 2
				color: root.ink

				Fade on height {
				}
			}
		}
	}
}

import QtQuick
import qs

Row {
	id: root

	property bool listening: false
	property bool speaking: false
	property var levels: []
	property var ttsLevels: []
	property color userAccent: Config.foreground
	property color replyAccent: Config.weatherBase

	height: Config.lupaSoundHeight
	spacing: Config.lupaSoundGap

	Repeater {
		model: Config.lupaSoundCount

		Item {
			id: bar

			required property int index

			readonly property real user: root.listening ? Number(root.levels[bar.index] || 0) : 0
			readonly property real reply: root.speaking ? Number(root.ttsLevels[bar.index] || 0) : 0
			readonly property real amount: Math.max(0, Math.min(1, Math.max(bar.user, bar.reply)))
			readonly property color ink: bar.reply > bar.user ? root.replyAccent : root.userAccent

			width: Config.lupaSoundWidth
			height: root.height

			Rectangle {
				anchors.bottom: parent.bottom
				width: parent.width
				height: Math.round(Config.lupaSoundMin + (Config.lupaSoundHeight - Config.lupaSoundMin) * Math.max(Config.lupaSoundFloor, bar.amount))
				color: bar.ink

				Behavior on height {
					NumberAnimation {
						duration: Config.lupaSoundMs
						easing.type: Easing.OutCubic
					}
				}

				Behavior on color {
					ColorAnimation {
						duration: Config.toggleMs
					}
				}
			}
		}
	}
}

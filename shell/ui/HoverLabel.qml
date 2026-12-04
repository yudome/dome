import QtQuick
import QtQuick.Controls as QQC
import qs

QQC.ToolTip {
	id: root

	property bool shown: false

	visible: root.shown && root.text !== ""
	delay: Config.tooltipDelayMs
	font.family: Config.fontFamily
	font.pixelSize: Config.appCaptionSize

	contentItem: Label {
		role: "caption"
		ink: Config.foreground
		text: root.text
	}

	background: Rectangle {
		color: Config.surfaceRaised
		border.width: Config.popupBorderWidth
		border.color: Config.rule
	}
}

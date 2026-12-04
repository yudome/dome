import QtQuick
import qs

Pressable {
	id: root

	property string text: ""
	property string icon: ""
	property string glyph: ""
	property bool selected: false
	property bool ghost: false
	property bool hot: false

	readonly property color ink: root.selected ? Config.surface : root.ghost ? Config.muted : Config.foreground

	implicitHeight: Config.appChipHeight
	implicitWidth: row.implicitWidth + Config.appGap * 1.5

	Accessible.name: root.text

	Rectangle {
		anchors.fill: parent
		color: root.selected ? Config.foreground : root.hot || root.hovered ? Config.toggleHover : Config.surfaceHover
		border.width: root.ghost ? Config.popupBorderWidth : 0
		border.color: Config.rule

		Behavior on color {
			ColorAnimation {
				duration: Config.toggleMs
			}
		}
	}

	Row {
		id: row

		anchors.centerIn: parent
		spacing: Config.gapsIn * 2

		Icon {
			anchors.verticalCenter: parent.verticalCenter
			visible: root.icon !== "" || root.glyph !== ""
			width: Config.appCaptionSize
			height: Config.appCaptionSize
			size: Config.appCaptionSize
			name: root.icon
			glyph: root.glyph
			ink: root.ink
		}

		Label {
			id: label

			anchors.verticalCenter: parent.verticalCenter
			anchors.verticalCenterOffset: label.capOffset
			visible: root.text !== ""
			role: "caption"
			ink: root.ink
			text: root.text
		}
	}

}

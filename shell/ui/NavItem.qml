import QtQuick
import qs

Pressable {
	id: root

	property string text: ""
	property string icon: ""
	property string glyph: ""
	property bool selected: false
	property bool showLabel: true

	readonly property real badge: root.height - Config.gapsIn * 2.5

	implicitHeight: Config.appChipHeight + Config.gapsIn
	implicitWidth: Config.appSidebarWidth

	Accessible.role: Accessible.PageTab
	Accessible.name: root.text
	Accessible.selected: root.selected

	Rectangle {
		anchors.fill: parent
		color: root.selected ? Config.toggleHover : Config.surfaceHover
		opacity: root.selected || root.hovered ? 1 : 0

		Behavior on opacity {
			NumberAnimation {
				duration: Config.toggleMs
			}
		}
	}

	Rectangle {
		id: mark

		x: Config.gapsIn * 1.5
		anchors.verticalCenter: parent.verticalCenter
		width: root.badge
		height: root.badge
		color: root.selected ? Config.foreground : Config.toggleTrack

		Icon {
			anchors.centerIn: parent
			width: Config.fontSize
			height: Config.fontSize
			size: Config.fontSize - 1
			name: root.icon
			glyph: root.glyph
			ink: root.selected ? Config.surface : Config.foreground
		}
	}

	Label {
		id: label

		anchors.left: mark.right
		anchors.leftMargin: Config.gapsOut + Config.gapsIn / 2
		anchors.right: parent.right
		anchors.rightMargin: Config.gapsOut
		anchors.verticalCenter: parent.verticalCenter
		anchors.verticalCenterOffset: label.capOffset
		visible: root.showLabel
		ink: root.selected ? Config.foreground : Config.muted
		text: root.text
	}

}

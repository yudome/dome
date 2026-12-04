import QtQuick
import qs

Pressable {
	id: root

	property string name: ""
	property string glyph: ""
	property string label: ""
	property real size: Config.iconSize
	property real box: Config.appChipHeight
	property bool selected: false
	property bool danger: false
	property bool reveal: false
	property bool shown: true
	property color ink: root.danger ? Config.red : Config.foreground
	property color inkIdle: root.danger ? Config.red : Config.muted

	default property alias content: icon.content

	readonly property bool visibleNow: !root.reveal || root.shown || root.hovered || root.activeFocus

	implicitWidth: root.box
	implicitHeight: root.box
	opacity: !root.enabled ? Config.disabledOpacity : root.visibleNow ? 1 : 0
	interactive: root.visibleNow

	Accessible.name: root.label !== "" ? root.label : root.name

	Behavior on opacity {
		NumberAnimation {
			duration: Config.popupFadeMs
		}
	}

	Rectangle {
		anchors.fill: parent
		color: root.hovered ? Config.toggleHover : Config.surfaceHover
		opacity: root.selected || root.hovered ? 1 : 0

		Behavior on opacity {
			NumberAnimation {
				duration: Config.toggleMs
			}
		}
	}

	Icon {
		id: icon

		anchors.centerIn: parent
		width: root.size
		height: root.size
		size: root.size
		name: root.name
		glyph: root.glyph
		ink: root.selected || root.hovered ? root.ink : root.inkIdle
	}

	HoverLabel {
		shown: root.hovered
		text: root.label
	}
}

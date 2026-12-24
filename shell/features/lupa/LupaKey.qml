import QtQuick
import qs
import qs.ui

Pressable {
	id: root

	property string label: ""
	property string name: ""
	property bool filled: false
	property bool soft: false
	property bool offscreen: false
	property color ink: Config.surface
	property color over: Config.foreground

	readonly property color front: root.filled ? root.over : root.ink

	implicitHeight: Config.lupaBubbleHeight - Config.gapsIn * 2 - Config.gapsIn
	implicitWidth: root.name !== "" ? root.implicitHeight : words.implicitWidth + root.implicitHeight
	ring: false

	Accessible.name: root.label

	Rectangle {
		anchors.fill: parent
		radius: height / 2
		color: root.ink
		opacity: root.filled ? 1 : root.soft || root.hovered || root.activeFocus ? Config.lupaSoftOpacity : 0
	}

	Rectangle {
		anchors.fill: parent
		anchors.margins: -Config.gapsIn / 2
		radius: height / 2
		color: "transparent"
		border.width: Config.lupaMarkWidth
		border.color: root.ink
		visible: root.activeFocus
	}

	Label {
		id: words

		anchors.centerIn: parent
		visible: root.name === ""
		font.pixelSize: Config.lupaTextSize
		ink: root.front
		text: root.label
	}

	Icon {
		anchors.centerIn: parent
		visible: root.name !== ""
		width: Config.lupaTextSize
		height: Config.lupaTextSize
		size: Config.lupaTextSize
		name: root.name
		ink: root.front
	}
}

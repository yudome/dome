import QtQuick
import qs

Rectangle {
	id: root

	property string source: ""
	property string fallback: ""
	property real size: Config.iconSize
	property color ink: Config.foreground
	property color background: "transparent"
	property real glyphSize: Math.round(root.size * 0.6)

	implicitWidth: root.size
	implicitHeight: root.size
	color: root.background
	clip: true

	Glyph {
		anchors.centerIn: parent
		visible: picture.status !== Image.Ready
		size: root.glyphSize
		color: root.ink
		glyph: root.fallback
	}

	Image {
		id: picture

		anchors.fill: parent
		source: root.source
		sourceSize.width: root.size * 3
		sourceSize.height: root.size * 3
		cache: false
		fillMode: Image.PreserveAspectCrop
		visible: status === Image.Ready
	}
}

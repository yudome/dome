import QtQuick
import QtQuick.Effects
import qs

Item {
	id: root

	property color fill: Config.foreground
	property real corner: Config.lupaBubbleHeight / 2

	Rectangle {
		id: shape

		anchors.fill: parent
		radius: Math.min(height / 2, root.corner)
		color: root.fill
		visible: false
	}

	MultiEffect {
		anchors.fill: shape
		source: shape
		shadowEnabled: true
		shadowColor: Config.surface
		shadowOpacity: Config.lupaShadowOpacity
		shadowBlur: Config.lupaShadowBlur
		shadowVerticalOffset: Config.lupaShadowY
		autoPaddingEnabled: true
	}
}

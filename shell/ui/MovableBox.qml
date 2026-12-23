import QtQuick

Movable {
	id: root

	default property alias content: border.content

	property alias padding: border.padding
	property alias backgroundColor: border.backgroundColor
	readonly property alias inset: border.inset

	HyprBorder {
		id: border

		anchors.fill: parent
	}
}

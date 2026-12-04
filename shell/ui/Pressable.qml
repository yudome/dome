import QtQuick
import qs

Item {
	id: root

	property bool hoverable: true
	property bool interactive: true
	property bool ring: true
	property real hitMargin: 0
	property var pressAction: null

	readonly property bool hovered: hit.containsMouse

	signal clicked()

	function press() {
		if (root.pressAction)
			root.pressAction();
		else
			root.clicked();
	}

	activeFocusOnTab: root.hoverable && root.interactive && root.enabled
	opacity: root.enabled ? 1 : Config.disabledOpacity

	Accessible.role: Accessible.Button
	Accessible.onPressAction: root.press()

	Keys.onSpacePressed: root.press()
	Keys.onReturnPressed: root.press()
	Keys.onEnterPressed: root.press()

	FocusRing {
		z: 1
		visible: root.ring && shown
	}

	MouseArea {
		id: hit

		z: 2
		anchors.fill: parent
		anchors.margins: -root.hitMargin
		hoverEnabled: root.hoverable
		enabled: root.hoverable && root.interactive && root.enabled
		cursorShape: Qt.PointingHandCursor
		onClicked: root.press()
	}
}

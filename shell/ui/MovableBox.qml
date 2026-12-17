import QtQuick

Item {
	id: root

	default property alias content: border.content

	property alias padding: border.padding
	property alias backgroundColor: border.backgroundColor
	readonly property alias inset: border.inset

	property bool placed: false
	property real placeX: 0
	property real placeY: 0
	property real defaultX: 0
	property real defaultY: 0
	property bool clampEnabled: true
	property int dragModifier: Qt.MetaModifier

	readonly property real boundsWidth: root.parent ? root.parent.width : 0
	readonly property real boundsHeight: root.parent ? root.parent.height : 0

	signal moved(real x, real y)

	x: root.placed ? root.placeX : root.defaultX
	y: root.placed ? root.placeY : root.defaultY

	function place(x, y) {
		if (root.clampEnabled && root.boundsWidth > 1 && root.boundsHeight > 1 && root.width > 0 && root.height > 0) {
			root.placeX = Math.min(Math.max(x, 0), Math.max(0, root.boundsWidth - root.width));
			root.placeY = Math.min(Math.max(y, 0), Math.max(0, root.boundsHeight - root.height));
		} else {
			root.placeX = x;
			root.placeY = y;
		}

		root.placed = true;
	}

	function clamp() {
		if (!root.placed || root.boundsWidth <= 1 || root.boundsHeight <= 1 || root.width <= 0 || root.height <= 0)
			return;

		root.place(root.placeX, root.placeY);
	}

	onWidthChanged: root.clamp()
	onHeightChanged: root.clamp()
	onBoundsWidthChanged: root.clamp()
	onBoundsHeightChanged: root.clamp()
	onClampEnabledChanged: root.clamp()

	DragHandler {
		target: null
		acceptedButtons: Qt.LeftButton
		acceptedModifiers: root.dragModifier
		grabPermissions: PointerHandler.CanTakeOverFromAnything

		property real startX: 0
		property real startY: 0

		onActiveChanged: {
			if (active) {
				startX = root.x;
				startY = root.y;
				root.place(startX, startY);
				return;
			}

			root.moved(root.placeX, root.placeY);
		}

		onActiveTranslationChanged: {
			if (active)
				root.place(startX + activeTranslation.x, startY + activeTranslation.y);
		}
	}

	HyprBorder {
		id: border

		anchors.fill: parent
	}
}

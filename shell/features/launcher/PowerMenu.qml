import QtQuick
import Quickshell.Wayland
import qs
import qs.services
import qs.ui
import qs.surfacekit

Overlay {
	id: root

	property bool active: true
	property int index: 0

	readonly property var actions: Config.powerActions
	readonly property int count: root.actions.length

	WlrLayershell.namespace: "powermenu"
	scrim: true
	frame: card

	onDismissed: root.close()

	function open() {
		root.index = 0;
		root.shown = true;
		Qt.callLater(function () { card.forceActiveFocus(); });
	}

	function close() {
		root.shown = false;
	}

	function execute() {
		Yudae.cmd("launcher", { power: root.index });
		root.close();
	}

	function step(delta) {
		if (root.count > 0)
			root.index = (root.index + delta + root.count) % root.count;
	}

	HyprBorder {
		id: card

		anchors.centerIn: parent
		width: menu.implicitWidth + card.inset * 2
		height: menu.implicitHeight + card.inset * 2
		padding: Config.launcherPadding
		backgroundColor: Config.surfaceTranslucent
		opacity: root.shown ? 1 : 0
		visible: root.shown || card.opacity > 0
		focus: true

		Fade on opacity {}

		Keys.onPressed: function (event) {
			const direction = Input.direction(event);

			if (event.key === Qt.Key_Escape)
				root.close();
			else if (direction === "left" || direction === "up")
				root.step(-1);
			else if (direction === "right" || direction === "down")
				root.step(1);
			else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
				root.execute();
		}

		IconRow {
			id: menu

			width: parent.width
			height: parent.height
			columns: Math.max(1, root.count)
			cell: Config.powerCellSize
			iconSize: Config.powerIconSize
			highlightSize: Config.powerHighlightSize
			labelSize: Config.powerLabelSize
			model: root.actions
			index: root.index
			interactive: true
			onHover: index => root.index = index
			onPicked: index => {
				root.index = index;
				root.execute();
			}
		}
	}
}

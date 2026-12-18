import QtQuick
import qs
import qs.surfacekit
import qs.ui

Item {
	id: root

	property var leftTools: []
	property var rightTools: []
	property real boxX: 0
	property real boxY: 0
	property real boxWidth: 0
	property real boxHeight: 0
	property real buttonSize: Config.appChipHeight + Config.gapsIn * 2
	property bool revealed: false
	property real reveal: root.revealed ? 1 : 0

	readonly property real leftWidth: root.leftTools && root.leftTools.length > 0 ? root.leftTools.length * root.buttonSize + (root.leftTools.length - 1) * Config.lupaToolSideGap : 0
	readonly property real rightWidth: root.rightTools && root.rightTools.length > 0 ? root.rightTools.length * root.buttonSize + (root.rightTools.length - 1) * Config.lupaToolSideGap : 0
	readonly property bool hovered: leftHover.hovered || rightHover.hovered

	signal triggered(var tool)

	Behavior on reveal {
		NumberAnimation {
			duration: Config.lupaToolRevealMs
			easing.type: Easing.OutCubic
		}
	}

	component ToolSurface: HyprBorder {
		id: surface

		property var tool: null
		property bool interactive: true
		property real surfaceSize: Config.appChipHeight + Config.gapsIn * 2

		signal triggered()

		width: surface.surfaceSize
		height: surface.surfaceSize
		padding: Config.gapsIn
		borderWidth: -1
		backgroundColor: Config.surfaceTranslucent
		shadowEnabled: true
		shadowTopReach: -1
		shadowBottomReach: -1

		function trigger() {
			surface.triggered();
		}

		IconButton {
			id: button

			anchors.fill: parent
			enabled: surface.interactive
			box: surface.surfaceSize
			size: Math.max(Config.lupaToolIconSize, Math.round(surface.surfaceSize * 0.3))
			name: surface.tool && surface.tool.icon ? String(surface.tool.icon) : ""
			label: surface.tool && surface.tool.label ? String(surface.tool.label) : ""
			selected: surface.tool && surface.tool.active === true

			onClicked: surface.trigger()
		}
	}

	Row {
		id: leftRow

		x: root.boxX - Config.lupaToolGap - root.leftWidth + (1 - root.reveal) * Config.lupaToolHiddenShift
		y: root.boxY + (root.boxHeight - height) / 2
		width: root.leftWidth
		height: root.buttonSize
		spacing: Config.lupaToolSideGap
		visible: root.leftTools && root.leftTools.length > 0
		opacity: root.reveal
		scale: Config.lupaToolHiddenScale + (1 - Config.lupaToolHiddenScale) * root.reveal
		transformOrigin: Item.Right

		HoverHandler {
			id: leftHover
		}

		Repeater {
			id: leftRepeater

			model: root.leftTools || []

			delegate: ToolSurface {
				required property var modelData

				interactive: root.revealed
				surfaceSize: root.buttonSize
				tool: modelData

				onTriggered: root.triggered(modelData)
			}
		}
	}

	Row {
		id: rightRow

		x: root.boxX + root.boxWidth + Config.lupaToolGap - (1 - root.reveal) * Config.lupaToolHiddenShift
		y: root.boxY + (root.boxHeight - height) / 2
		width: root.rightWidth
		height: root.buttonSize
		spacing: Config.lupaToolSideGap
		visible: root.rightTools && root.rightTools.length > 0
		opacity: root.reveal
		scale: Config.lupaToolHiddenScale + (1 - Config.lupaToolHiddenScale) * root.reveal
		transformOrigin: Item.Left

		HoverHandler {
			id: rightHover
		}

		Repeater {
			id: rightRepeater

			model: root.rightTools || []

			delegate: ToolSurface {
				required property var modelData

				interactive: root.revealed
				surfaceSize: root.buttonSize
				tool: modelData

				onTriggered: root.triggered(modelData)
			}
		}
	}

	function hitRow(repeater, x, y) {
		for (let i = 0; i < repeater.count; i++) {
			const item = repeater.itemAt(i);

			if (!item || !item.visible || !item.interactive)
				continue;

			const at = item.mapFromItem(root, x, y);

			if (at.x >= 0 && at.y >= 0 && at.x <= item.width && at.y <= item.height) {
				item.trigger();
				return true;
			}
		}

		return false;
	}

	function clickAt(x, y) {
		if (!root.revealed)
			return false;

		return root.hitRow(leftRepeater, x, y) || root.hitRow(rightRepeater, x, y);
	}
}

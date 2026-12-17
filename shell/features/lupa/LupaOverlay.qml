import QtQuick
import Quickshell
import Quickshell.Wayland
import qs

PanelWindow {
	id: root

	readonly property var targetScreen: {
		const screens = Quickshell.screens;
		let pick = screens.length > 0 ? screens[0] : null;

		for (let i = 1; i < screens.length; i++) {
			const screen = screens[i];

			if (screen.x > pick.x || (screen.x === pick.x && screen.y > pick.y))
				pick = screen;
		}

		return pick;
	}
	readonly property bool configured: root.screen !== null
	readonly property real originX: root.targetScreen ? root.targetScreen.x : 0
	readonly property real originY: root.targetScreen ? root.targetScreen.y : 0
	readonly property bool shown: root.configured && (store.strokes.length > 0 || store.cursorsVisible)

	Store {
		id: store
	}

	screen: root.targetScreen

	anchors {
		top: true
		left: true
		bottom: true
		right: true
	}

	implicitWidth: root.screen ? root.screen.width : 1
	implicitHeight: root.screen ? root.screen.height : 1
	exclusiveZone: -1
	color: "transparent"
	visible: root.shown

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-overlay"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
	WlrLayershell.focusable: false

	mask: Region {
		width: 0
		height: 0
	}

	Repeater {
		model: store.strokes.length

		LupaStroke {
			stroke: store.strokes[index] || null
			originX: root.originX
			originY: root.originY
			color: stroke ? store.strokeColor(stroke.agent) : store.accent
		}
	}

	Repeater {
		model: store.agents.length

		LupaCursor {
			agent: store.agents[index] || null
			originX: root.originX
			originY: root.originY
			color: agent ? store.color(agent.color) : store.accent
		}
	}
}

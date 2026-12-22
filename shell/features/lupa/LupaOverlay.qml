import QtQuick
import Quickshell
import Quickshell.Wayland
import qs

PanelWindow {
	id: root

	required property Store store

	property var lupa: null
	readonly property var ownBubble: store.bubbleFor(0)
	readonly property var pending: store.confirm
	readonly property var bar: root.lupa ? root.lupa.bar : null
	readonly property real barTop: root.bar && !root.bar.fullscreen && !root.bar.atBottom ? root.bar.outerMargin + root.bar.implicitHeight : 0
	readonly property real barBottom: root.bar && !root.bar.fullscreen && root.bar.atBottom ? root.bar.outerMargin + root.bar.implicitHeight : 0

	property bool drawing: false
	property var livePoints: []
	property var liveStroke: null
	property var sentStrokes: []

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
	readonly property bool drawActive: store.drawActive
	readonly property bool activeContent: store.strokes.length > 0 || store.cursorsVisible || store.bubbles.length > 0 || store.confirm !== null || root.liveStroke !== null || root.sentStrokes.length > 0
	readonly property bool shown: root.configured && (root.drawActive || root.activeContent)
	readonly property real confirmWidth: confirm.groupWidth
	readonly property real confirmHeight: confirm.groupHeight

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
	WlrLayershell.keyboardFocus: root.drawActive ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None
	WlrLayershell.focusable: true

	Region {
		id: inputRegion

		width: root.screen ? root.screen.width : 1
		height: root.screen ? root.screen.height : 1
	}

	Region {
		id: confirmRegion

		x: root.pending !== null ? confirm.pillX : 0
		y: root.pending !== null ? confirm.pillY : 0
		width: root.pending !== null ? root.confirmWidth : 0
		height: root.pending !== null ? root.confirmHeight : 0
	}

	mask: root.drawActive ? inputRegion : confirmRegion

	onDrawActiveChanged: root.syncDrawFocus()
	Component.onCompleted: root.syncDrawFocus()

	function syncDrawFocus() {
		if (!root.drawActive) {
			root.cancelStroke();
			return;
		}

		drawFocus.forceActiveFocus();
		Qt.callLater(function () {
			if (root.drawActive)
				drawFocus.forceActiveFocus();
		});
	}

	function near(a, b) {
		return Math.abs(Number(a[0]) - Number(b[0])) <= 2 && Math.abs(Number(a[1]) - Number(b[1])) <= 2;
	}

	function matches(local, remote) {
		if (!local || !remote || local.length === 0 || remote.length === 0)
			return false;

		return root.near(local[0], remote[0]) && root.near(local[local.length - 1], remote[remote.length - 1]);
	}

	function reconcileStrokes() {
		if (root.sentStrokes.length === 0)
			return;

		const strokes = store.strokes;
		const left = [];

		for (let i = 0; i < root.sentStrokes.length; i++) {
			const local = root.sentStrokes[i];
			let matched = false;

			for (let j = 0; j < strokes.length; j++) {
				const remote = strokes[j];

				if (remote && String(remote.by) === "user" && root.matches(local.points, remote.points)) {
					matched = true;
					break;
				}
			}

			if (!matched)
				left.push(local);
		}

		if (left.length !== root.sentStrokes.length)
			root.sentStrokes = left;
	}

	function pressAt(x, y) {
		const gx = x + root.originX;
		const gy = y + root.originY;

		if (root.lupa && root.lupa.overlayPress(gx, gy))
			return;

		root.drawing = true;
		root.livePoints = [[gx, gy]];
		root.liveStroke = { by: "user", points: root.livePoints, fading: false };
	}

	function moveTo(x, y) {
		if (!root.drawing)
			return;

		const gx = x + root.originX;
		const gy = y + root.originY;
		const points = root.livePoints;
		const last = points.length > 0 ? points[points.length - 1] : null;

		if (last && Math.abs(last[0] - gx) < 0.5 && Math.abs(last[1] - gy) < 0.5)
			return;

		if (points.length >= Config.lupaInkPointsMax)
			return;

		points.push([gx, gy]);
		root.livePoints = points;
		root.liveStroke = { by: "user", points: points, fading: false };
	}

	function finishStroke() {
		if (!root.drawing)
			return;

		root.drawing = false;

		const points = root.livePoints;

		root.livePoints = [];
		root.liveStroke = null;

		if (points.length === 0)
			return;

		const sent = root.sentStrokes.slice();

		sent.push({ by: "user", points: points, fading: false });
		root.sentStrokes = sent;
		store.ink(points);
	}

	function cancelStroke() {
		root.drawing = false;
		root.livePoints = [];
		root.liveStroke = null;
	}

	Connections {
		target: store

		function onStrokesChanged() {
			root.reconcileStrokes();
		}
	}

	FocusScope {
		id: drawFocus

		anchors.fill: parent
		z: 100
		focus: root.drawActive
		enabled: root.drawActive

		Keys.onPressed: function (event) {
			if (event.key === Qt.Key_Escape) {
				store.tool("draw", false);
				event.accepted = true;
			}
		}

		MouseArea {
			id: drawArea

			anchors.fill: parent
			enabled: root.drawActive
			acceptedButtons: Qt.LeftButton
			preventStealing: true
			hoverEnabled: root.drawActive
			cursorShape: root.drawActive ? Qt.CrossCursor : Qt.ArrowCursor

			onPressed: function (mouse) { root.pressAt(mouse.x, mouse.y); }
			onPositionChanged: function (mouse) { if (root.drawing) root.moveTo(mouse.x, mouse.y); }
			onReleased: function (mouse) { if (root.drawing) root.finishStroke(); }
			onCanceled: root.cancelStroke()
		}
	}

	Repeater {
		model: store.strokes.length

		LupaStroke {
			stroke: store.strokes[index] || null
			originX: root.originX
			originY: root.originY
			color: stroke ? store.strokeColor(stroke) : store.accent
		}
	}

	Repeater {
		model: root.sentStrokes.length

		LupaStroke {
			stroke: root.sentStrokes[index] || null
			originX: root.originX
			originY: root.originY
			color: Config.foreground
		}
	}

	LupaStroke {
		stroke: root.liveStroke
		originX: root.originX
		originY: root.originY
		color: Config.foreground
	}

	Repeater {
		model: store.agents.length

		LupaCursor {
			agent: store.agents[index] || null
			bubble: agent ? store.bubbleFor(agent.id) : null
			variant: agent ? store.variant(agent.color) : "Amber"
			originX: root.originX
			originY: root.originY
			color: agent ? store.color(agent.color) : store.accent
			ink: agent ? store.variantInk(agent.color) : Config.foreground
			topInset: root.barTop
			bottomInset: root.barBottom
		}
	}

	LupaBubble {
		bubble: root.pending !== null ? null : root.ownBubble
		boxMode: true
		boxX: root.lupa ? root.lupa.boxX : 0
		boxY: root.lupa ? root.lupa.boxY : 0
		boxWidth: root.lupa ? root.lupa.boxWidth : 0
		boxHeight: root.lupa ? root.lupa.boxHeight : 0
	}

	LupaConfirm {
		id: confirm

		pending: root.pending
		agents: store.agents
		originX: root.originX
		originY: root.originY
		boxX: root.lupa ? root.lupa.boxX : 0
		boxY: root.lupa ? root.lupa.boxY : 0
		boxWidth: root.lupa ? root.lupa.boxWidth : 0
		boxHeight: root.lupa ? root.lupa.boxHeight : 0
		topInset: root.barTop
		bottomInset: root.barBottom

		onAnswered: function (id, yes) { store.confirmAction(id, yes); }
	}
}

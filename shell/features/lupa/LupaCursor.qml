import QtQuick
import QtQuick.Shapes
import qs
import qs.services
import qs.ui

Item {
	id: root

	property var agent: null
	property var bubble: null
	property string variant: "Amber"
	property real originX: 0
	property real originY: 0
	property color color: Config.foreground
	property color ink: Config.foreground

	readonly property bool alive: root.agent !== null && root.agent.cursor !== undefined && root.agent.cursor.visible === true
	readonly property point at: {
		const cursor = root.agent && root.agent.cursor ? root.agent.cursor : null;
		return Qt.point((cursor ? cursor.x : 0) - root.originX, (cursor ? cursor.y : 0) - root.originY);
	}
	readonly property string shape: {
		const status = root.agent && root.agent.status ? String(root.agent.status) : "";
		const action = root.agent && root.agent.action ? String(root.agent.action) : "";

		if (status === "paused" || status === "awaiting_confirm" || action === Config.lupaActionBlocked)
			return "not-allowed";

		if (action === Config.lupaActionDrag || action === Config.lupaActionDrag + "ging")
			return "grabbing";

		if (action === Config.lupaActionType || action === Config.lupaActionType + "ing")
			return "xterm";

		if (action === Config.lupaActionClick || action === Config.lupaActionClick + "ing" || action === Config.lupaActionHover || action === Config.lupaActionHover + "ing")
			return "hand2";

		if (action === Config.lupaActionWait || action === Config.lupaActionWait + "ing" || status === "thinking" || status === "verifying")
			return "left_ptr_watch";

		return "left_ptr";
	}
	readonly property var extent: root.extentFor(root.shape)
	readonly property string source: Paths.dataDir + "/lupa/cursors/" + root.variant + "/" + root.shape + ".png"

	property var trail: []
	property bool fresh: true

	anchors.fill: parent
	visible: root.alive || root.bubble !== null

	function extentFor(shape) {
		const list = Config.lupaCursorExtents || [];
		const index = shape === "hand2" ? 1
			: shape === "xterm" ? 2
				: shape === "left_ptr_watch" ? 3
					: shape === "grabbing" ? 4
						: shape === "not-allowed" ? 5 : 0;
		const pair = list[index] || [];

		return Qt.point(Number(pair[0] || 0), Number(pair[1] || 0));
	}

	Component.onCompleted: if (root.alive)
		root.resetTrail();

	onAliveChanged: {
		if (root.alive)
			root.resetTrail();
		else {
			root.fresh = true;
			root.trail = [];
		}
	}

	onAtChanged: if (root.alive)
		root.push(root.at)

	function resetTrail() {
		root.fresh = false;
		root.trail = [root.at];
	}

	function push(point) {
		if (!root.alive)
			return;

		if (root.fresh) {
			root.fresh = false;
			root.trail = [point];
			return;
		}

		const next = root.trail.slice();
		const last = next.length > 0 ? next[next.length - 1] : null;

		if (last && last.x === point.x && last.y === point.y)
			return;

		next.push(point);

		while (next.length > Config.lupaTrailCount)
			next.shift();

		root.trail = next;
	}

	Shape {
		anchors.fill: parent
		visible: root.alive && root.trail.length > 1
		opacity: Config.lupaTrailOpacity
		preferredRendererType: Shape.CurveRenderer
		asynchronous: false

		ShapePath {
			fillColor: "transparent"
			strokeColor: root.color
			strokeWidth: Config.lupaTrailWidth
			capStyle: ShapePath.RoundCap
			joinStyle: ShapePath.RoundJoin

			PathPolyline {
				path: root.trail
			}
		}
	}

	TextPill {
		id: label

		visible: root.alive
		z: 0
		x: root.at.x + root.extent.x + Config.gapsIn
		y: root.at.y + root.extent.y + Config.gapsIn
		size: "small"
		text: root.agent ? (root.agent.name || root.agent.id || "") : ""
		fill: root.color
		ink: root.ink
		maxWidth: Config.lupaCursorLabelWidth
		wrapping: false
		shadow: true
	}

	Item {
		id: pointer

		z: 1
		x: root.at.x - Config.lupaCursorHotspot
		y: root.at.y - Config.lupaCursorHotspot
		width: Config.lupaCursorSize
		height: Config.lupaCursorSize
		visible: root.alive

		Image {
			anchors.fill: parent
			source: root.source
			sourceSize.width: Config.lupaCursorSize
			sourceSize.height: Config.lupaCursorSize
			fillMode: Image.PreserveAspectFit
			asynchronous: true
		}
	}

	LupaBubble {
		z: 2
		bubble: root.bubble
		anchor: root.at
	}
}

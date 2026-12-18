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
	readonly property string shape: pointerShape.shape
	readonly property point extent: pointerShape.extent
	readonly property string source: Paths.dataDir + "/lupa/cursors/" + root.variant + "/" + root.shape + ".png"

	property var trail: []
	property bool fresh: true

	anchors.fill: parent
	visible: root.alive || root.bubble !== null

	LupaPointer {
		id: pointerShape

		agent: root.agent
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

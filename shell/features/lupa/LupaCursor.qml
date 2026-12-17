import QtQuick
import QtQuick.Shapes
import qs
import qs.ui

Item {
	id: root

	property var agent: null
	property real originX: 0
	property real originY: 0
	property color color: Config.foreground

	readonly property bool alive: root.agent !== null && root.agent.cursor !== undefined && root.agent.cursor.visible === true
	readonly property point at: {
		const cursor = root.agent && root.agent.cursor ? root.agent.cursor : null;
		return Qt.point((cursor ? cursor.x : 0) - root.originX, (cursor ? cursor.y : 0) - root.originY);
	}

	property var trail: []
	property bool fresh: true

	anchors.fill: parent
	visible: root.alive

	Component.onCompleted: if (root.visible)
		root.resetTrail();

	onVisibleChanged: {
		if (root.visible)
			root.resetTrail();
		else {
			root.fresh = true;
			root.trail = [];
		}
	}

	onAtChanged: root.push(root.at)

	function resetTrail() {
		root.fresh = false;
		root.trail = [root.at];
	}

	function push(point) {
		if (!root.visible)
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
		visible: root.trail.length > 1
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

	Item {
		id: pointer

		x: root.at.x
		y: root.at.y

		Shape {
			id: arrow

			width: Config.lupaCursorSize
			height: Config.lupaCursorSize
			preferredRendererType: Shape.CurveRenderer
			asynchronous: false

			ShapePath {
				fillColor: root.color
				strokeColor: Config.surface
				strokeWidth: Config.popupBorderWidth
				joinStyle: ShapePath.RoundJoin

				PathPolyline {
					path: root.arrowPoints()
				}
			}
		}

		Rectangle {
			x: arrow.width
			y: arrow.height - Config.gapsIn
			width: nameLabel.width + Config.gapsIn * 2
			height: nameLabel.height + Config.gapsIn
			color: Config.surfaceTranslucent

			Label {
				id: nameLabel

				anchors.centerIn: parent
				role: "caption"
				ink: root.color
				width: Math.min(implicitWidth, Config.lupaCursorLabelWidth)
				elide: Text.ElideRight
				text: root.agent ? (root.agent.name || root.agent.id || "") : ""
			}
		}
	}

	function arrowPoints() {
		const size = Config.lupaCursorSize;

		return [
			Qt.point(0, 0),
			Qt.point(0, size),
			Qt.point(size * 0.3, size * 0.72),
			Qt.point(size * 0.45, size),
			Qt.point(size * 0.62, size * 0.92),
			Qt.point(size * 0.42, size * 0.64),
			Qt.point(size * 0.7, size * 0.64)
		];
	}
}

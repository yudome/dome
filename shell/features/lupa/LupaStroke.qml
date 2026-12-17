import QtQuick
import QtQuick.Shapes
import qs

Item {
	id: root

	property var stroke: null
	property real originX: 0
	property real originY: 0
	property color color: Config.foreground

	anchors.fill: parent
	visible: root.stroke !== null && root.stroke.points !== undefined && root.stroke.points.length > 1
	opacity: root.stroke && root.stroke.fading === true ? Config.lupaInkFadedOpacity : 1

	Behavior on opacity {
		NumberAnimation {
			duration: Config.lupaInkFadeMs
			easing.type: Easing.OutCubic
		}
	}

	Shape {
		anchors.fill: parent
		preferredRendererType: Shape.CurveRenderer
		asynchronous: false

		ShapePath {
			fillColor: "transparent"
			strokeColor: root.color
			strokeWidth: Config.lupaInkWidth
			capStyle: ShapePath.RoundCap
			joinStyle: ShapePath.RoundJoin

			PathPolyline {
				path: root.pathPoints()
			}
		}
	}

	function pathPoints() {
		if (!root.stroke || !root.stroke.points || root.stroke.points.length < 2)
			return [];

		const raw = root.stroke.points;
		const count = raw.length;
		const out = [];

		for (let i = 0; i < count - 1; i++) {
			const p0 = raw[Math.max(0, i - 1)];
			const p1 = raw[i];
			const p2 = raw[i + 1];
			const p3 = raw[Math.min(count - 1, i + 2)];

			for (let s = 0; s < 4; s++) {
				const t = s / 4;
				const t2 = t * t;
				const t3 = t2 * t;
				const x = 0.5 * ((2 * p1[0]) + (-p0[0] + p2[0]) * t + (2 * p0[0] - 5 * p1[0] + 4 * p2[0] - p3[0]) * t2 + (-p0[0] + 3 * p1[0] - 3 * p2[0] + p3[0]) * t3);
				const y = 0.5 * ((2 * p1[1]) + (-p0[1] + p2[1]) * t + (2 * p0[1] - 5 * p1[1] + 4 * p2[1] - p3[1]) * t2 + (-p0[1] + 3 * p1[1] - 3 * p2[1] + p3[1]) * t3);

				out.push(Qt.point(x - root.originX, y - root.originY));
			}
		}

		const last = raw[count - 1];

		out.push(Qt.point(last[0] - root.originX, last[1] - root.originY));

		return out;
	}
}

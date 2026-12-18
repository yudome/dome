import QtQuick
import QtQuick.Shapes
import qs
import qs.ui

Item {
	id: root

	property var pending: null
	property var agents: []
	property real originX: 0
	property real originY: 0
	property real boxX: 0
	property real boxY: 0
	property real boxWidth: 0
	property real boxHeight: 0
	property point anchor: Qt.point(0, 0)
	property point cursorExtent: Qt.point(0, 0)
	property string capturedName: ""
	property bool cursorAnchored: false
	property string capturedId: ""
	property string startedId: ""
	property bool captureQueued: false
	property real nowMs: Date.now()
	property real startedMs: 0

	LupaPointer {
		id: pointerShape
	}

	readonly property string pendingId: root.pending ? String(root.pending.id) : ""
	readonly property string actionText: {
		if (!root.pending)
			return "";

		const action = root.pending.action ? String(root.pending.action) : "";
		return /[?.!]$/.test(action) ? action : action + "?";
	}
	readonly property real deadline: root.pending ? Number(root.pending.deadlineMs || 0) : 0
	readonly property real totalMs: Math.max(1, root.deadline - (root.startedMs > 0 ? root.startedMs : root.nowMs))
	readonly property real countdownFraction: root.deadline > 0 ? Math.max(0, Math.min(1, (root.deadline - root.nowMs) / root.totalMs)) : 0
	readonly property real countdownSize: Math.ceil(fontMetrics.height)
	property var measuredQuestion: ({ lines: [], lastWidth: 0, width: 0 })
	readonly property int questionLines: root.measuredQuestion.lines.length
	readonly property string questionText: root.measuredQuestion.lines.join("\n")
	readonly property real lastLineEnd: root.measuredQuestion.lastWidth
	readonly property bool inlineControls: root.questionLines > 0 && root.questionLines <= 2
	readonly property real questionWidth: root.measuredQuestion.width
	readonly property real controlsWidth: controls.implicitWidth
	readonly property real controlsHeight: Math.max(yesButton.implicitHeight, noButton.implicitHeight)
	readonly property real lastLineHeight: root.questionLines > 0 ? question.height / root.questionLines : question.height
	readonly property real lastLineCenter: question.height - root.lastLineHeight / 2
	readonly property real inlineTop: Math.max(0, root.controlsHeight / 2 - root.lastLineCenter)
	readonly property real inlineQuestionY: root.inlineTop
	readonly property real inlineControlsY: root.inlineTop + root.lastLineCenter - root.controlsHeight / 2
	readonly property real groupWidth: content.width + Config.textPillPaddingX * 2
	readonly property real groupHeight: content.height + Config.textPillPaddingY * 2
	readonly property var layout: root.computeLayout()
	readonly property real pillX: root.layout.x
	readonly property real pillY: root.layout.y

	signal answered(string id, bool yes)

	anchors.fill: parent
	z: 200
	visible: root.pending !== null

	onPendingIdChanged: root.syncCapture()
	onActionTextChanged: root.reflowQuestion()
	Component.onCompleted: {
		root.reflowQuestion();
		root.syncCapture();
	}

	function reflowQuestion() {
		root.measuredQuestion = root.measureQuestion();
	}

	function measureLine(value) {
		lineMetrics.text = value;
		return Math.ceil(lineMetrics.advanceWidth);
	}

	function measureQuestion() {
		const text = root.actionText;

		if (text === "")
			return { lines: [], lastWidth: 0, width: 0 };

		const limit = Config.textPillMaxWidth;
		const words = text.split(/\s+/);
		const lines = [];
		let line = "";
		let width = 0;
		let lastWidth = 0;
		const pushLine = (value) => {
			const measured = root.measureLine(value);
			lines.push(value);

			if (measured > width)
				width = measured;

			return measured;
		};

		for (let i = 0; i < words.length; i++) {
			const word = words[i];

			if (word === "")
				continue;

			const candidate = line === "" ? word : line + " " + word;

			if (line !== "" && root.measureLine(candidate) > limit) {
				pushLine(line);
				line = word;
			} else {
				line = candidate;
			}
		}

		if (line !== "")
			lastWidth = pushLine(line);

		return { lines: lines, lastWidth: lastWidth, width: width };
	}

	function syncCapture() {
		root.nowMs = Date.now();

		if (!root.pending) {
			root.capturedId = "";
			root.startedId = "";
			root.startedMs = 0;
			root.cursorAnchored = false;
			root.cursorExtent = Qt.point(0, 0);
			root.capturedName = "";
			root.captureQueued = false;
			return;
		}

		const id = String(root.pending.id);

		if (root.startedId !== id) {
			root.startedId = id;
			root.startedMs = root.nowMs;
		}

		if (root.capturedId === id || root.captureQueued)
			return;

		root.captureQueued = true;
		Qt.callLater(root.capture);
	}

	function capture() {
		root.captureQueued = false;
		root.nowMs = Date.now();

		if (!root.pending)
			return;

		const id = String(root.pending.id);

		if (root.capturedId === id)
			return;

		root.capturedId = id;

		const agentId = root.pending.agent !== undefined && root.pending.agent !== null ? String(root.pending.agent) : "";
		const agent = agentId !== "" ? root.visibleAgent(agentId) : null;
		const at = agent !== null ? root.cursorPoint(agent) : null;

		root.cursorAnchored = at !== null;
		root.anchor = at !== null ? at : Qt.point(0, 0);
		root.cursorExtent = at !== null ? pointerShape.extentForAgent(agent) : Qt.point(0, 0);
		root.capturedName = at !== null ? String(agent.name || agent.id || "") : "";
	}

	function visibleAgent(agentId) {
		const list = root.agents || [];

		for (let i = 0; i < list.length; i++) {
			const agent = list[i];

			if (!agent || String(agent.id) !== agentId)
				continue;

			return agent.cursor && agent.cursor.visible === true ? agent : null;
		}

		return null;
	}

	function cursorPoint(agent) {
		const cursor = agent.cursor;
		const x = Number(cursor.x) - root.originX;
		const y = Number(cursor.y) - root.originY;

		if (!isFinite(x) || !isFinite(y))
			return null;

		return Qt.point(x, y);
	}

	function computeLayout() {
		const width = root.width;
		const height = root.height;
		const margin = Config.lupaBubbleEdge;
		const gap = Config.lupaBubbleGap;
		const groupW = root.groupWidth;
		const groupH = root.groupHeight;
		const maxX = Math.max(margin, width - margin - groupW);
		const maxY = Math.max(margin, height - margin - groupH);
		const clampX = (value) => Math.min(Math.max(value, margin), maxX);
		const clampY = (value) => Math.min(Math.max(value, margin), maxY);

		if (root.cursorAnchored) {
			const cursor = {
				x: root.anchor.x,
				y: root.anchor.y,
				w: Math.max(0, root.cursorExtent.x),
				h: Math.max(0, root.cursorExtent.y)
			};
			const namePad = Config.gapsIn;
			const name = {
				x: cursor.x + cursor.w + namePad,
				y: cursor.y + cursor.h + namePad,
				w: Math.min(Config.lupaCursorLabelWidth, Math.ceil(nameMetrics.advanceWidth)) + Config.textPillSmallPaddingX * 2,
				h: Math.max(Config.textPillSmallTextSize, Math.ceil(nameMetrics.height)) + Config.textPillSmallPaddingY * 2
			};
			const obstacles = [
				{ x: cursor.x, y: cursor.y, w: Math.max(1, cursor.w), h: Math.max(1, cursor.h), pad: gap },
				{ x: name.x, y: name.y, w: name.w, h: name.h, pad: namePad }
			];
			const fits = (x, y) => x >= margin && y >= margin && x + groupW <= width - margin && y + groupH <= height - margin;
			const free = (x, y) => {
				for (let i = 0; i < obstacles.length; i++) {
					const o = obstacles[i];

					if (x < o.x + o.w + o.pad && x + groupW + o.pad > o.x && y < o.y + o.h + o.pad && y + groupH + o.pad > o.y)
						return false;
				}

				return true;
			};
			const candidates = [
				[cursor.x + cursor.w + gap, cursor.y + (cursor.h - groupH) / 2],
				[cursor.x + cursor.w + gap, name.y - namePad - groupH],
				[cursor.x + cursor.w + gap, name.y + name.h + namePad],
				[cursor.x - gap - groupW, cursor.y + (cursor.h - groupH) / 2],
				[cursor.x + (cursor.w - groupW) / 2, cursor.y - gap - groupH],
				[cursor.x + (cursor.w - groupW) / 2, cursor.y + cursor.h + gap],
				[cursor.x + (cursor.w - groupW) / 2, name.y + name.h + namePad]
			];

			for (let i = 0; i < candidates.length; i++) {
				const x = candidates[i][0];
				const y = candidates[i][1];

				if (fits(x, y) && free(x, y))
					return { x: x, y: y };
			}

			for (let i = 0; i < candidates.length; i++) {
				const x = clampX(candidates[i][0]);
				const y = clampY(candidates[i][1]);

				if (free(x, y))
					return { x: x, y: y };
			}

			return { x: clampX(candidates[0][0]), y: clampY(candidates[0][1]) };
		}

		const right = root.boxX + root.boxWidth + gap;
		const left = root.boxX - gap - groupW;
		let x = right;
		let y = root.boxY + (root.boxHeight - groupH) / 2;

		if (right > width - margin) {
			if (left >= margin) {
				x = left;
			} else {
				x = root.boxX + (root.boxWidth - groupW) / 2;
				const below = root.boxY + root.boxHeight + gap;
				const above = root.boxY - gap - groupH;
				y = below <= height - margin ? below : above;
			}
		}

		return { x: clampX(x), y: clampY(y) };
	}

	Timer {
		interval: Config.lupaConfirmTickMs
		repeat: true
		running: root.pending !== null
		onTriggered: root.nowMs = Date.now()
	}

	TextMetrics {
		id: lineMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.textPillTextSize
	}

	TextMetrics {
		id: nameMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.textPillSmallTextSize
		text: root.capturedName
	}

	TextMetrics {
		id: fontMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.textPillTextSize
		text: "Ag"
	}

	component CountdownDial: Item {
		id: dial

		visible: root.deadline > 0 && root.countdownFraction > 0
		width: root.countdownSize
		height: root.controlsHeight

		Shape {
			width: root.countdownSize
			height: root.countdownSize
			anchors.centerIn: parent
			preferredRendererType: Shape.CurveRenderer
			asynchronous: false
			antialiasing: true

			ShapePath {
				fillColor: Config.foreground
				strokeColor: "transparent"

				PathAngleArc {
					centerX: root.countdownSize / 2
					centerY: root.countdownSize / 2
					radiusX: root.countdownSize / 2
					radiusY: root.countdownSize / 2
					startAngle: -90
					sweepAngle: Math.min(359.99, 360 * root.countdownFraction)
					moveToStart: true
				}

				PathLine {
					x: root.countdownSize / 2
					y: root.countdownSize / 2
				}
			}
		}
	}

	component ChoiceButton: Rectangle {
		id: choice

		property string glyph: ""
		property string shortcut: ""
		property string text: ""

		signal clicked()

		width: implicitWidth
		height: implicitHeight
		implicitWidth: inner.implicitWidth + Config.gapsIn * 4
		implicitHeight: inner.implicitHeight + Config.gapsIn * 2
		color: hit.containsMouse ? Config.surfaceHover : Config.surface
		border.width: Config.popupBorderWidth
		border.color: Config.rule
		radius: Config.textPillSmallRadius

		Row {
			id: inner

			anchors.centerIn: parent
			spacing: Math.round(Config.appCaptionSize * 0.4)

			Icon {
				visible: Config.hints && choice.glyph !== ""
				width: Config.appCaptionSize
				height: Config.appCaptionSize
				size: Config.appCaptionSize
				name: choice.glyph
				ink: Config.foreground
				anchors.verticalCenter: parent.verticalCenter
			}

			Label {
				visible: Config.hints && choice.shortcut !== ""
				font.pixelSize: Config.appCaptionSize
				ink: Config.foreground
				text: choice.shortcut
				anchors.verticalCenter: parent.verticalCenter
			}

			Label {
				font.pixelSize: Config.appCaptionSize
				ink: Config.foreground
				text: choice.text
				anchors.verticalCenter: parent.verticalCenter
			}
		}

		MouseArea {
			id: hit

			anchors.fill: parent
			hoverEnabled: true
			cursorShape: Qt.PointingHandCursor

			onClicked: choice.clicked()
		}
	}

	Item {
		id: content

		z: 1
		x: root.pillX + Config.textPillPaddingX
		y: root.pillY + Config.textPillPaddingY
		width: root.inlineControls ? Math.max(root.questionWidth, root.lastLineEnd + Config.gapsOut + root.controlsWidth) : Math.max(question.width, controls.width)
		height: root.inlineControls ? Math.max(root.inlineQuestionY + question.height, root.inlineControlsY + root.controlsHeight) : question.height + Config.gapsOut + controls.height

		Label {
			id: question

			y: root.inlineControls ? root.inlineQuestionY : 0
			width: root.questionWidth
			height: implicitHeight
			font.pixelSize: Config.textPillTextSize
			ink: Config.foreground
			wrapMode: Text.NoWrap
			elide: Text.ElideNone
			text: root.questionText
		}

		Row {
			id: controls

			x: root.inlineControls ? root.lastLineEnd + Config.gapsOut : 0
			y: root.inlineControls ? root.inlineControlsY : question.height + Config.gapsOut
			width: implicitWidth
			height: root.controlsHeight
			spacing: Config.gapsIn * 2

			ChoiceButton {
				id: yesButton

				glyph: "enter"
				text: Config.lupaConfirmYes
				onClicked: root.answered(root.pendingId, true)
			}

			ChoiceButton {
				id: noButton

				text: Config.lupaConfirmNo
				onClicked: root.answered(root.pendingId, false)
			}

			CountdownDial {
				id: countdown
			}
		}
	}

	TextPill {
		id: bubble

		x: root.pillX
		y: root.pillY
		width: root.groupWidth
		height: root.groupHeight
		text: ""
		size: "regular"
		shadow: true
	}
}

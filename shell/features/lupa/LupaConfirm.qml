import QtQuick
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
	property bool cursorAnchored: false
	property string capturedId: ""
	property bool captureQueued: false
	property real nowMs: Date.now()

	readonly property string pendingId: root.pending ? String(root.pending.id) : ""
	readonly property string actionText: {
		if (!root.pending)
			return "";

		const action = root.pending.action ? String(root.pending.action) : "";
		return /[?.!]$/.test(action) ? action : action + "?";
	}
	readonly property real deadline: root.pending ? Number(root.pending.deadlineMs || 0) : 0
	readonly property int remainingSeconds: root.deadline > 0 ? Math.max(0, Math.ceil((root.deadline - root.nowMs) / 1000)) : 0
	readonly property string countdownText: root.deadline > 0 ? (root.remainingSeconds + Config.lupaConfirmSuffix) : ""
	readonly property real questionWidth: Math.min(Math.ceil(questionMetrics.advanceWidth), Config.textPillMaxWidth)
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
	Component.onCompleted: root.syncCapture()

	function syncCapture() {
		root.nowMs = Date.now();

		if (!root.pending) {
			root.capturedId = "";
			root.cursorAnchored = false;
			root.captureQueued = false;
			return;
		}

		const id = String(root.pending.id);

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

		const agent = root.pending.agent !== undefined && root.pending.agent !== null ? String(root.pending.agent) : "";
		const at = agent !== "" ? root.cursorFor(agent) : null;

		root.cursorAnchored = at !== null;
		root.anchor = at !== null ? at : Qt.point(0, 0);
	}

	function cursorFor(agentId) {
		const list = root.agents || [];

		for (let i = 0; i < list.length; i++) {
			const agent = list[i];

			if (!agent || String(agent.id) !== agentId)
				continue;

			const cursor = agent.cursor;

			if (!cursor || cursor.visible !== true)
				return null;

			const x = Number(cursor.x) - root.originX;
			const y = Number(cursor.y) - root.originY;

			if (!isFinite(x) || !isFinite(y))
				return null;

			return Qt.point(x, y);
		}

		return null;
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
			const left = root.anchor.x - gap - groupW;
			const right = root.anchor.x + gap;
			let x = left;
			let y = root.anchor.y - groupH / 2;

			if (left < margin)
				x = right;

			if (y < margin)
				y = root.anchor.y + gap;
			else if (y + groupH > height - margin)
				y = root.anchor.y - gap - groupH;

			return { x: clampX(x), y: clampY(y) };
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
		id: questionMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.textPillTextSize
		text: root.actionText
	}

	TextMetrics {
		id: countdownMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.appCaptionSize
		text: "00" + Config.lupaConfirmSuffix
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
		width: Math.max(question.width, controls.width)
		height: question.height + Config.gapsOut + controls.height

		Label {
			id: question

			width: root.questionWidth
			height: implicitHeight
			font.pixelSize: Config.textPillTextSize
			ink: Config.foreground
			wrapMode: Text.WordWrap
			elide: Text.ElideNone
			text: root.actionText
		}

		Row {
			id: controls

			y: question.height + Config.gapsOut
			width: implicitWidth
			height: Math.max(yesButton.implicitHeight, noButton.implicitHeight)
			spacing: Config.gapsIn * 2

			ChoiceButton {
				id: yesButton

				glyph: "enter"
				text: Config.lupaConfirmYes
				onClicked: root.answered(root.pendingId, true)
			}

			ChoiceButton {
				id: noButton

				shortcut: Config.lupaConfirmEscKey
				text: Config.lupaConfirmNo
				onClicked: root.answered(root.pendingId, false)
			}

			Label {
				id: countdown

				visible: root.countdownText !== ""
				width: Math.max(implicitWidth, countdownMetrics.advanceWidth)
				height: controls.height
				font.pixelSize: Config.appCaptionSize
				ink: Config.foreground
				verticalAlignment: Text.AlignVCenter
				horizontalAlignment: Text.AlignRight
				text: root.countdownText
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

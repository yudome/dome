import QtQuick
import qs
import qs.ui

Item {
	id: root

	property var bubble: null
	property bool boxMode: false
	property point anchor: Qt.point(0, 0)
	property point cursorExtent: Qt.point(0, 0)
	property rect nameRect: Qt.rect(0, 0, 0, 0)
	property bool cursorVisible: false
	property real topInset: 0
	property real bottomInset: 0
	property real boxX: 0
	property real boxY: 0
	property real boxWidth: 0
	property real boxHeight: 0

	property string fullText: ""
	property string kind: "say"
	property string currentId: ""
	property bool showing: false
	property bool grow: true
	property real reveal: 0
	property var seen: []

	readonly property string shownText: root.fullText.slice(0, Math.floor(root.reveal))
	property real easedWidth: pill.implicitWidth + Config.lupaBubbleGrowExtra
	property real easedHeight: pill.implicitHeight
	readonly property real finalGroupWidth: finalPill.implicitWidth + Config.lupaBubbleGrowExtra
	readonly property real finalGroupHeight: finalPill.implicitHeight
	readonly property var layout: root.computeLayout()
	readonly property real holdMs: (root.kind === "status" ? Config.lupaBubbleStatusBaseMs : Config.lupaBubbleSayBaseMs) + root.fullText.length * Config.lupaBubbleHoldPerCharMs

	anchors.fill: parent
	visible: root.showing

	LupaPointer {
		id: placement
	}

	onBubbleChanged: root.syncBubble()
	Component.onCompleted: root.syncBubble()

	function syncBubble() {
		const item = root.bubble;

		if (!item || item.text === undefined || String(item.text) === "") {
			root.hide();
			return;
		}

		const id = String(item.id);

		if (root.currentId === id)
			return;

		root.currentId = id;
		root.grow = false;
		root.fullText = String(item.text);
		root.kind = item.kind === "status" ? "status" : "say";
		root.reveal = 0;
		root.opacity = 1;
		root.showing = true;
		typing.stop();
		hold.stop();
		fadeOut.stop();

		if (root.seen.indexOf(id) !== -1) {
			root.reveal = root.fullText.length;
			hold.restart();
			growTimer.restart();
			return;
		}

		const next = root.seen.slice();
		next.push(id);

		while (next.length > Config.lupaBubbleSeenMax)
			next.shift();

		root.seen = next;
		root.startTyping();
		growTimer.restart();
	}

	function startTyping() {
		root.reveal = 0;
		typing.from = 0;
		typing.to = root.fullText.length;
		typing.duration = Math.max(1, root.fullText.length * Config.lupaBubbleCharMs);
		typing.restart();
	}

	function hide() {
		root.currentId = "";
		root.showing = false;
		root.grow = false;
		root.fullText = "";
		root.reveal = 0;
		root.opacity = 1;
		typing.stop();
		hold.stop();
		fadeOut.stop();
	}

	function computeLayout() {
		const width = root.width;
		const height = root.height;
		const margin = Config.lupaBubbleEdge;
		const gap = Config.lupaBubbleGap;
		const groupW = root.finalGroupWidth;
		const groupH = root.finalGroupHeight;
		const maxX = Math.max(margin, width - margin - groupW);
		const maxY = Math.max(margin, height - margin - groupH);
		const clampX = (value) => Math.min(Math.max(value, margin), maxX);
		const clampY = (value) => Math.min(Math.max(value, margin), maxY);

		if (root.boxMode) {
			const right = root.boxX + root.boxWidth + gap;
			const left = root.boxX - gap - groupW;
			let x = right;
			let y = root.boxY + (root.boxHeight - groupH) / 2;
			let growRight = true;

			if (right > width - margin) {
				if (left >= margin) {
					x = left;
					growRight = false;
				} else {
					x = root.boxX + (root.boxWidth - groupW) / 2;
					const below = root.boxY + root.boxHeight + gap;
					const above = root.boxY - gap - groupH;
					y = below <= height - margin ? below : above;
					growRight = false;
				}
			}

			return { x: clampX(x), y: clampY(y), growRight: growRight };
		}

		const placed = placement.place(groupW, groupH, width, height, root.anchor, root.cursorExtent, root.nameRect, root.cursorVisible, { top: root.topInset, bottom: root.bottomInset });

		return { x: placed.x, y: placed.y, growRight: placed.growRight };
	}

	Behavior on easedWidth {
		enabled: root.grow

		NumberAnimation {
			duration: Config.lupaBubbleGrowMs
			easing.type: Easing.OutCubic
		}
	}

	Behavior on easedHeight {
		enabled: root.grow

		NumberAnimation {
			duration: Config.lupaBubbleGrowMs
			easing.type: Easing.OutCubic
		}
	}

	NumberAnimation {
		id: typing

		target: root
		property: "reveal"
		easing.type: Easing.Linear

		onFinished: if (root.showing)
			hold.restart()
	}

	Timer {
		id: hold

		interval: root.holdMs
		repeat: false

		onTriggered: if (root.showing)
			fadeOut.restart()
	}

	Timer {
		id: growTimer

		interval: 0
		repeat: false

		onTriggered: root.grow = true
	}

	NumberAnimation {
		id: fadeOut

		target: root
		property: "opacity"
		to: 0
		duration: Config.lupaBubbleFadeMs
		easing.type: Easing.OutCubic

		onFinished: if (root.opacity <= 0)
			root.showing = false
	}

	TextPill {
		id: finalPill

		visible: false
		text: root.fullText
		size: "regular"
		wrapping: true
		maxWidth: Config.textPillMaxWidth
		shadow: false
	}

	Item {
		id: visual

		x: root.layout.x
		y: root.layout.y
		width: root.finalGroupWidth
		height: root.finalGroupHeight
		opacity: root.opacity

		Behavior on x {
			NumberAnimation {
				duration: Config.lupaBubbleFollowMs
				easing.type: Easing.OutCubic
			}
		}

		Behavior on y {
			NumberAnimation {
				duration: Config.lupaBubbleFollowMs
				easing.type: Easing.OutCubic
			}
		}

		TextPill {
			id: pill

			x: root.layout.growRight ? 0 : root.finalGroupWidth - pill.width
			y: (root.finalGroupHeight - pill.height) / 2
			width: Math.max(pill.implicitWidth, root.easedWidth)
			height: Math.max(pill.implicitHeight, root.easedHeight)
			text: root.shownText
			size: "regular"
			wrapping: true
			maxWidth: Config.textPillMaxWidth
			shadow: true
		}
	}
}

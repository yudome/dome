import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.features.agent
import qs.services
import qs.ui

Scope {
	id: root

	required property Store store

	property var bar: null
	property bool shown: false
	property bool stays: false

	readonly property var pointer: Yudae.lupaPointer
	readonly property var place: root.bar ? root.bar.screen : null
	readonly property var note: store.bubble
	readonly property bool notes: root.note !== null && root.note.text !== "" && !hush.done && store.confirm === null
	readonly property bool centred: store.confirm !== null ? !store.confirm.box && !(store.confirm.want === "pick" && store.confirm.loose.length === 0 && store.line !== "") : root.notes && !root.note.box

	function toggle() {
		if (root.shown && root.stays) {
			root.dismiss();
			return;
		}

		store.open();
		root.stays = true;
		root.reveal();
	}

	function dismiss() {
		if (store.confirm !== null) {
			store.answer(false, "");
			return;
		}

		if (store.listening)
			store.keep();

		root.shown = false;
		root.stays = false;
	}

	function reveal() {
		if (!root.shown) {
			grip.placed = false;

			if (Config.lupaMove !== "forget" && store.place !== null)
				grip.place(store.place.x, store.place.y);
		}

		root.shown = true;

		if (store.confirm !== null && root.centred)
			talk.take();
		else
			pill.focusInput();
	}

	function submit() {
		const text = pill.text;

		if (text.trim() === "")
			return;

		store.send(text, function (result) {
			if (result !== null && pill.text === text)
				pill.text = "";
		});
		root.stays = false;
	}

	function meets(spot, x, y, size) {
		if (!spot || !root.place)
			return false;

		const reach = Math.max(size * grip.wide, pill.width) / 2 + Config.spacing;
		const middle = root.place.x + x + size * grip.wide / 2;
		const top = root.place.y + y - Config.spacing;
		const bottom = top + size * grip.tall + Config.lupaPillHeight + Config.spacing * 2;

		return spot.x < middle + reach && spot.x + (spot.w || 1) > middle - reach && spot.y < bottom && spot.y + (spot.h || 1) > top;
	}

	readonly property var corner: {
		const spots = store.marks.concat([root.pointer, root.note ? root.note.box : null, root.note ? root.note.to : null, store.confirm ? store.confirm.box : null]);

		if (store.confirm)
			for (const choice of store.confirm.placed)
				spots.push(choice.bubble);

		if (grip.dragging || !spots.some(function (spot) { return root.meets(spot, grip.homeX, grip.homeY, Config.lupaFaceSize); }))
			return null;

		const size = Config.lupaTuckedSize;
		const side = pill.width / 2 + Config.gapsOut;
		const left = side - size * grip.wide / 2;
		const right = window.width - side - size * grip.wide / 2;
		const low = window.height - size * grip.tall - Config.lupaPillHeight - Config.gapsOut * 2;
		const corners = [Qt.point(right, low), Qt.point(left, low), Qt.point(right, grip.defaultY), Qt.point(left, grip.defaultY)];

		return corners.find(function (at) { return !spots.some(function (spot) { return root.meets(spot, at.x, at.y, size); }); }) || corners[0];
	}

	Connections {
		target: root.store

		function onListeningChanged() {
			if (root.store.listening)
				root.reveal();
		}

		function onConfirmChanged() {
			if (root.store.confirm !== null)
				root.reveal();
		}

		function onBusyChanged() {
			if (root.store.busy)
				root.reveal();
		}

		function onFaceChanged() {
			if (root.store.face === "idle" && root.shown && !root.stays && !root.notes && !over.held)
				root.dismiss();
		}

		function onBubbleChanged() {
			hush.done = false;
			hush.restart();
		}

		function onDraftChanged() {
			if (root.store.draft !== "" && pill.text === "")
				pill.text = root.store.draft;
		}
	}

	Component.onCompleted: if (store.busy || store.listening || store.confirm !== null) root.reveal()

	Timer {
		id: hush

		property bool done: false

		interval: Config.lupaBubbleMs
		onTriggered: hush.done = true
	}

	Timer {
		interval: Config.lupaBubbleMs
		running: root.shown && !root.stays && !store.busy && !store.listening && store.confirm === null && !over.held
		onTriggered: root.dismiss()
	}

	LupaPanel {
		id: panel

		store: root.store
		bar: root.bar
		beside: Qt.rect(grip.x + pill.x, grip.y, pill.width, grip.height)
	}

	Variants {
		model: root.store.marks

		LupaMark {
			required property var modelData

			spot: modelData
			ink: root.store.look.mark || Config.foreground
			edge: root.store.look.say || Config.foreground
			shown: root.store.confirm !== null || root.notes
		}
	}

	Variants {
		model: root.store.confirm ? root.store.confirm.placed : []

		LupaBubble {
			required property var modelData

			store: root.store
			box: modelData.bubble
			label: modelData.label
			holds: root.store.confirm !== null && root.store.confirm.placed.length > 0 && modelData.label === root.store.confirm.placed[0].label && root.store.confirm.loose.length === 0
		}
	}

	LupaBubble {
		store: root.store
		box: root.store.confirm ? root.store.confirm.box : root.note ? root.note.box : null
		text: root.store.confirm ? root.store.confirm.text : root.note ? root.note.text : ""
		want: root.store.confirm ? root.store.confirm.want : ""
		retry: root.store.confirm === null && root.store.retry
		shown: root.store.confirm !== null ? root.store.confirm.want !== "pick" : root.notes
		holds: root.store.confirm !== null
	}

	LupaCursor {
		pointer: root.pointer || root.guide
		stroke: root.notes && root.note.guide && root.note.to ? root.note : null
		ink: root.store.look.mark || Config.foreground
	}

	readonly property var guide: root.notes && root.note.guide && root.note.target ? ({ x: root.note.target.x + root.note.target.w * 0.6, y: root.note.target.y + root.note.target.h * 0.6, shape: "left_ptr" }) : null

	PanelWindow {
		id: window

		screen: root.place
		visible: root.shown || stage.opacity > 0
		anchors.top: true
		anchors.left: true
		anchors.bottom: true
		anchors.right: true
		exclusiveZone: -1
		color: "transparent"

		WlrLayershell.layer: WlrLayer.Overlay
		WlrLayershell.namespace: "lupa"
		WlrLayershell.keyboardFocus: !root.shown || panel.shown ? WlrKeyboardFocus.None : store.confirm !== null ? (root.centred ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None) : store.acting && !over.held ? WlrKeyboardFocus.None : store.busy && !store.listening ? WlrKeyboardFocus.OnDemand : root.stays || store.listening ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand

		mask: Region {
			x: grip.x
			y: grip.y
			width: root.shown ? grip.width : 0
			height: root.shown ? grip.height : 0

			Region {
				x: grip.x + pill.x
				y: grip.y + pill.y
				width: root.shown ? pill.width : 0
				height: root.shown ? pill.height : 0
			}

			Region {
				readonly property bool live: root.shown && talk.visible && (root.store.confirm !== null || talk.retry)

				x: grip.x + talk.x
				y: grip.y + talk.y
				width: live ? talk.width : 0
				height: live ? talk.height : 0
			}
		}

		Item {
			id: stage

			anchors.fill: parent
			opacity: root.shown ? 1 : 0

			Fade on opacity {
			}

			HoverHandler {
				id: over

				readonly property bool on: over.hovered && root.shown
				property var rest: null
				property bool held: false

				onOnChanged: root.store.hover(over.on || grip.dragging)

				onHoveredChanged: {
					over.rest = null;
					over.held = false;
				}

				onPointChanged: {
					const at = over.point.scenePosition;

					if (over.rest !== null && (at.x !== over.rest.x || at.y !== over.rest.y))
						over.held = over.hovered;

					over.rest = at;
				}
			}

			Movable {
				id: grip

				readonly property real wide: 0.52
				readonly property real tall: 0.46
				readonly property real size: root.corner ? Config.lupaTuckedSize : Config.lupaFaceSize
				readonly property real homeX: grip.placed ? grip.placeX : grip.defaultX
				readonly property real homeY: grip.placed ? grip.placeY : grip.defaultY

				defaultX: Math.round((window.width - Config.lupaFaceSize * grip.wide) / 2)
				defaultY: (root.bar ? root.bar.outerMargin + root.bar.implicitHeight : 0) + Config.spacing
				x: root.corner ? root.corner.x : grip.homeX
				y: root.corner ? root.corner.y : grip.homeY
				width: grip.size * grip.wide
				height: grip.size * grip.tall + Config.lupaPillHeight

				onMoved: function (x, y) {
					if (!over.on)
						root.store.hover(false);

					if (Config.lupaMove !== "forget")
						root.store.keepAt(Math.round(x), Math.round(y));
				}

				function within(width) {
					return Math.max(Config.gapsOut - grip.x, Math.min((grip.width - width) / 2, window.width - Config.gapsOut - width - grip.x));
				}

				AgentFace {
					id: face

					anchors.horizontalCenter: parent.horizontalCenter
					y: grip.size * (grip.tall - 0.72)
					width: grip.size
					height: grip.size
					shadow: true
					mood: root.store.face
					voice: root.store.level
					paused: !window.visible
					followCursor: root.aim !== null
					gazeX: root.aim ? Math.tanh((root.aim.x - root.eyes.x) / Config.lupaGaze) : 0
					gazeY: root.aim ? Math.tanh((root.aim.y - root.eyes.y) / (Config.lupaGaze * 2)) : 0
				}

				LupaPill {
					id: pill

					x: grip.within(pill.width)
					y: grip.size * grip.tall
					store: root.store
					focus: !root.centred || root.store.confirm === null
					onEdited: root.stays = true
					onSubmitted: root.submit()
					onCloseRequested: root.dismiss()
					onMoreRequested: panel.open()
				}

				LupaTalk {
					id: talk

					readonly property real below: pill.y + pill.height + Config.spacing

					x: grip.within(talk.width)
					y: grip.y + below + height > window.height ? -height - Config.spacing : below
					width: implicitWidth
					height: implicitHeight
					visible: root.centred
					look: root.store.look
					text: root.store.confirm ? (root.store.confirm.want === "pick" && root.store.line !== "" ? "" : root.store.confirm.text) : root.note ? root.note.text : ""
					want: root.store.confirm ? root.store.confirm.want : ""
					choices: root.store.confirm ? root.store.confirm.loose : []
					retry: root.store.confirm === null && root.store.retry
					onVisibleChanged: if (visible && root.store.confirm !== null) talk.take()
					onAnswered: function (yes, text) { root.store.answer(yes, text); }
					onRetried: root.store.again()
				}
			}
		}
	}

	readonly property var aim: root.pointer || root.guide || (store.marks.length > 0 && (store.confirm !== null || root.notes) ? Qt.point(store.marks[0].x + store.marks[0].w / 2, store.marks[0].y + store.marks[0].h / 2) : null)
	readonly property point eyes: root.place ? Qt.point(root.place.x + grip.x + grip.width / 2, root.place.y + grip.y + face.y + grip.size / 2) : Qt.point(0, 0)
}

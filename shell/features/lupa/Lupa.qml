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
		if (store.listening)
			store.keep();

		root.shown = false;
		root.stays = false;
	}

	function reveal() {
		root.shown = true;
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

	function meets(spot) {
		if (!spot || !root.place)
			return false;

		const half = Config.lupaFaceSize * 0.3;
		const x = root.place.x + root.place.width / 2;
		const y = root.place.y + root.place.height / 2;
		const w = Math.max(half, stage.pillReach);

		return spot.x < x + w && spot.x + (spot.w || 1) > x - w && spot.y < y + half + Config.lupaPillHeight * 2 && spot.y + (spot.h || 1) > y - half;
	}

	readonly property bool tucked: {
		const spots = store.marks.concat([root.pointer, root.note ? root.note.box : null, root.note ? root.note.to : null, store.confirm ? store.confirm.box : null]);

		if (store.confirm)
			for (const choice of store.confirm.placed)
				spots.push(choice.bubble);

		return spots.some(root.meets);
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

		readonly property real size: root.tucked ? Config.lupaTuckedSize : Config.lupaFaceSize
		readonly property real pad: Config.lupaShadowY * 3

		screen: root.place
		visible: root.shown || stage.opacity > 0
		anchors.top: true
		anchors.left: true
		margins.left: root.place ? (root.tucked ? root.place.width - width - Config.gapsOut : (root.place.width - width) / 2) : 0
		margins.top: root.place ? (root.tucked ? root.place.height - height - Config.gapsOut : root.place.height / 2 - Config.lupaFaceSize / 2) : 0
		implicitWidth: Config.lupaWidth + window.pad * 2
		implicitHeight: Math.ceil(window.size * 0.72 + Config.lupaPillHeight + window.pad + (talk.visible ? talk.implicitHeight + Config.spacing : 0))
		exclusiveZone: -1
		color: "transparent"

		WlrLayershell.layer: WlrLayer.Overlay
		WlrLayershell.namespace: "lupa"
		WlrLayershell.keyboardFocus: !root.shown || panel.shown ? WlrKeyboardFocus.None : store.confirm !== null ? (root.centred ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None) : store.acting ? WlrKeyboardFocus.None : store.busy && !store.listening ? WlrKeyboardFocus.OnDemand : root.stays || store.listening ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand

		mask: Region {
			item: root.shown ? pill : null

			Region {
				item: root.shown && talk.visible && (root.store.confirm !== null || talk.retry) ? talk : null
			}
		}

		Item {
			id: stage

			readonly property real pillReach: pill.width / 2

			anchors.fill: parent
			opacity: root.shown ? 1 : 0

			Fade on opacity {
			}

			HoverHandler {
				id: over

				property var rest: null
				property bool held: false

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

			AgentFace {
				id: face

				anchors.horizontalCenter: parent.horizontalCenter
				width: window.size
				height: window.size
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

				anchors.horizontalCenter: parent.horizontalCenter
				y: window.size * 0.72
				store: root.store
				focus: !root.centred || root.store.confirm === null
				onEdited: root.stays = true
				onSubmitted: root.submit()
				onCloseRequested: root.dismiss()
				onMoreRequested: panel.open()
			}

			LupaTalk {
				id: talk

				anchors.horizontalCenter: parent.horizontalCenter
				y: pill.y + pill.height + Config.spacing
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

	readonly property var aim: root.pointer || root.guide || (store.marks.length > 0 && (store.confirm !== null || root.notes) ? Qt.point(store.marks[0].x + store.marks[0].w / 2, store.marks[0].y + store.marks[0].h / 2) : null)
	readonly property point eyes: root.place ? Qt.point(root.place.x + window.margins.left + window.width / 2, root.place.y + window.margins.top + window.size / 2) : Qt.point(0, 0)
}

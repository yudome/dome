import QtQuick
import qs
import qs.ui

FocusScope {
	id: root

	required property Store store
	property alias text: field.text
	property real room: Config.lupaWidth

	signal edited()
	signal submitted()
	signal closeRequested()
	signal moreRequested()

	readonly property string face: root.store.face
	readonly property bool ready: root.face === "idle" && !root.store.busy
	readonly property bool waits: root.face === "blocked"
	readonly property bool works: root.face === "thinking" || root.face === "working" || root.face === "controlling"
	readonly property color fill: (root.waits ? root.store.look.say : root.store.look.pill) || Config.foreground
	readonly property color ink: (root.waits ? root.store.look.ink : root.store.look.dark) || Config.surface
	readonly property string words: root.store.line !== "" ? root.store.line : ({
		listening: root.store.paused ? Config.lupaPaused : Config.lupaListening,
		thinking: Config.lupaThinking,
		working: Config.lupaWorking,
		controlling: Config.lupaControlling,
		blocked: Config.lupaWaiting,
		error: Config.lupaFailed,
		done: Config.lupaDone
	})[root.face] || ""

	implicitWidth: line.implicitWidth + Config.lupaPillHeight / 2 + (root.waits || root.face === "done" || root.face === "error" ? Config.lupaPillHeight / 2 : Config.gapsOut)
	implicitHeight: Config.lupaPillHeight
	width: implicitWidth
	height: implicitHeight
	clip: false

	function focusInput() {
		if (root.ready)
			field.focusInput();
		else
			root.forceActiveFocus();
	}

	onReadyChanged: if (root.activeFocus) root.focusInput()

	Keys.onPressed: function (event) {
		if (Input.cancel(event)) {
			root.closeRequested();
		} else if (root.store.listening && Input.accept(event)) {
			root.store.listen();
		} else if (root.store.listening && event.text !== "") {
			field.text = root.store.heard;
			root.store.keep();
		} else {
			return;
		}

		event.accepted = true;
	}

	Fade on width {
	}

	LupaCapsule {
		anchors.fill: parent
		corner: Config.lupaPillHeight / 2
		fill: root.fill
	}

	Item {
		anchors.fill: parent
		clip: true

		Row {
			id: line

			x: Config.lupaPillHeight / 2
			height: parent.height
			spacing: Config.gapsOut

			LupaField {
				id: field

				anchors.verticalCenter: parent.verticalCenter
				visible: root.ready
				focus: true
				ink: root.ink
				over: root.fill
				hint: Config.lupaPrompt
				last: root.store.last
				onEdited: root.edited()
				onSubmitted: root.submitted()
				onCancelled: root.closeRequested()
			}

			Label {
				id: said

				anchors.verticalCenter: parent.verticalCenter
				visible: !root.ready
				width: Math.min(Math.ceil(implicitWidth), root.room - Config.lupaPillHeight * 3)
				elide: root.store.listening ? Text.ElideLeft : Text.ElideRight
				textFormat: Text.PlainText
				font.pixelSize: Config.lupaTextSize
				ink: root.ink
				text: root.words
			}

			LupaWave {
				anchors.verticalCenter: parent.verticalCenter
				visible: root.store.listening
				level: root.store.level
				paused: root.store.paused
				ink: root.ink
				onClicked: root.store.pause()
			}

			LupaKey {
				anchors.verticalCenter: parent.verticalCenter
				visible: root.ready
				name: "input"
				label: Config.lupaListen
				ink: root.ink
				onClicked: root.store.listen()
			}

			LupaKey {
				anchors.verticalCenter: parent.verticalCenter
				visible: root.ready
				name: "more"
				label: Config.lupaMore
				ink: root.ink
				onClicked: root.moreRequested()
			}

			LupaKey {
				anchors.verticalCenter: parent.verticalCenter
				visible: root.ready
				filled: true
				name: "enter"
				label: Config.lupaSend
				ink: root.ink
				over: root.fill
				onClicked: root.submitted()
			}

			LupaKey {
				anchors.verticalCenter: parent.verticalCenter
				visible: root.works || root.store.listening
				filled: true
				name: "close"
				label: Config.lupaStop
				ink: root.ink
				over: root.fill
				onClicked: root.store.stop()
			}
		}
	}
}

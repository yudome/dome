import QtQuick
import qs
import qs.ui

Rectangle {
	id: root

	property alias text: edit.text
	property bool listening: false
	property bool paused: false
	property bool busy: false
	property string heard: ""
	property string last: ""
	property real level: 0
	property bool hidden: false

	signal submitted()
	signal listenRequested()
	signal stopRequested()
	signal pauseRequested()
	signal keepRequested()
	signal closeRequested()
	signal hideRequested()

	implicitHeight: Math.max(actions.height, Math.min(edit.implicitHeight, Config.lupaComposerHeight)) + Config.gapsOut * 2
	color: Config.surfaceRaised

	function focusInput() {
		edit.forceActiveFocus();
	}

	function keepHeard() {
		if (!root.listening)
			return;

		if (root.heard !== "")
			edit.text = edit.text === "" ? root.heard : edit.text + " " + root.heard;

		edit.cursorPosition = edit.length;
		root.keepRequested();
	}

	Rectangle {
		anchors.left: parent.left
		anchors.bottom: parent.bottom
		width: parent.width * root.level
		height: Config.popupBorderWidth * 2
		visible: root.listening
		color: Config.foreground
	}

	Flickable {
		id: scroll

		anchors.left: parent.left
		anchors.right: actions.left
		anchors.top: parent.top
		anchors.bottom: parent.bottom
		anchors.margins: Config.gapsOut
		contentWidth: width
		contentHeight: edit.implicitHeight
		boundsBehavior: Flickable.StopAtBounds
		clip: true

		TextEdit {
			id: edit

			width: scroll.width
			height: Math.max(implicitHeight, scroll.height)
			verticalAlignment: implicitHeight < scroll.height ? TextEdit.AlignVCenter : TextEdit.AlignTop
			wrapMode: TextEdit.Wrap
			textFormat: TextEdit.PlainText
			selectByMouse: true
			font.family: Config.fontFamily
			font.pixelSize: Config.fontSize
			color: Config.foreground
			selectionColor: Config.selection
			selectedTextColor: Config.selectionText

			Accessible.role: Accessible.EditableText
			Accessible.name: Config.lupaPrompt

			onCursorRectangleChanged: {
				if (cursorRectangle.y < scroll.contentY)
					scroll.contentY = cursorRectangle.y;
				else if (cursorRectangle.y + cursorRectangle.height > scroll.contentY + scroll.height)
					scroll.contentY = cursorRectangle.y + cursorRectangle.height - scroll.height;
			}

			Keys.onPressed: function (event) {
				if (Input.cancel(event)) {
					root.closeRequested();
					event.accepted = true;
				} else if (Input.accept(event) && !(event.modifiers & Qt.ShiftModifier)) {
					if (root.listening)
						root.listenRequested();
					else
						root.submitted();
					event.accepted = true;
				} else if (Input.arrows[event.key] === "up" && edit.text === "" && root.last !== "" && !root.listening) {
					edit.text = root.last;
					edit.cursorPosition = edit.length;
					event.accepted = true;
				} else if (event.text !== "") {
					root.keepHeard();
				}
			}
		}

		Label {
			width: scroll.width
			height: scroll.height
			visible: edit.text === "" && !edit.inputMethodComposing
			verticalAlignment: Text.AlignVCenter
			wrapMode: Text.Wrap
			textFormat: Text.PlainText
			ink: root.heard !== "" ? Config.foreground : Config.muted
			text: root.heard !== "" ? root.heard : Config.lupaPrompt
		}
	}

	Row {
		id: actions

		anchors.right: parent.right
		anchors.bottom: parent.bottom
		anchors.margins: Config.gapsOut
		spacing: Config.gapsIn

		IconButton {
			name: "lock"
			label: Config.lupaPrivate
			selected: root.hidden
			onClicked: root.hideRequested()
		}

		IconButton {
			name: "input"
			label: Config.lupaListen
			selected: root.listening
			onClicked: root.listenRequested()
		}

		IconButton {
			visible: root.listening
			name: root.paused ? "play" : "pause"
			label: root.paused ? Config.lupaResume : Config.lupaPause
			onClicked: root.pauseRequested()
		}

		IconButton {
			visible: root.busy
			name: "close"
			label: Config.lupaStop
			onClicked: root.stopRequested()
		}

		IconButton {
			name: "enter"
			label: Config.lupaSend
			enabled: root.text.trim() !== ""
			onClicked: root.submitted()
		}
	}
}

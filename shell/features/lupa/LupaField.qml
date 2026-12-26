import QtQuick
import qs
import qs.ui

Item {
	id: root

	property alias text: edit.text
	property string hint: ""
	property string last: ""
	property color ink: Config.surface
	property color over: Config.foreground

	signal edited()
	signal submitted()
	signal cancelled()

	implicitWidth: Config.lupaFieldWidth
	implicitHeight: edit.implicitHeight

	function focusInput() {
		edit.forceActiveFocus();
	}

	TextInput {
		id: edit

		anchors.fill: parent
		clip: true
		focus: root.visible
		color: root.ink
		selectionColor: root.ink
		selectedTextColor: root.over
		selectByMouse: true
		verticalAlignment: TextInput.AlignVCenter
		font.family: Config.fontFamily
		font.pixelSize: Config.lupaTextSize

		onTextEdited: root.edited()

		Accessible.role: Accessible.EditableText
		Accessible.name: root.hint

		Keys.onPressed: function (event) {
			if (Input.cancel(event))
				root.cancelled();
			else if (Input.accept(event))
				root.submitted();
			else if (Input.arrows[event.key] === "up" && edit.text === "" && root.last !== "")
				edit.text = root.last;
			else
				return;

			event.accepted = true;
		}
	}

	Label {
		anchors.fill: parent
		visible: edit.text === "" && !edit.inputMethodComposing
		verticalAlignment: Text.AlignVCenter
		font.pixelSize: Config.lupaTextSize
		ink: root.ink
		text: root.hint
	}
}

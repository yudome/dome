import QtQuick
import qs
import qs.ui

Column {
	id: root

	required property var row
	property bool keepable: false
	property bool sure: false

	signal pinRequested()
	signal corrected(string text)
	signal forgetRequested()

	spacing: Config.gapsIn

	Item {
		width: root.width
		height: Math.max(title.height, actions.height)

		Label {
			id: title

			anchors.left: parent.left
			anchors.right: actions.left
			anchors.rightMargin: Config.gapsOut
			anchors.verticalCenter: parent.verticalCenter
			textFormat: Text.PlainText
			text: root.row.title
		}

		Row {
			id: actions

			anchors.right: parent.right
			visible: root.row.id > 0
			spacing: Config.gapsIn

			IconButton {
				visible: root.keepable
				name: "pin"
				label: root.row.pinned ? Config.lupaUnpin : Config.lupaPin
				selected: root.row.pinned
				onClicked: root.pinRequested()
			}

			IconButton {
				visible: root.row.editable
				name: "nf-md-pencil"
				label: Config.lupaCorrect
				selected: editor.visible
				onClicked: {
					editor.visible = !editor.visible;

					if (editor.visible)
						editor.focusInput();
				}
			}

			IconButton {
				visible: !root.sure
				name: "remove"
				label: Config.lupaForget
				onClicked: root.sure = true
			}

			Button {
				visible: root.sure
				text: Config.lupaForgetSure
				onClicked: root.forgetRequested()
			}
		}
	}

	Label {
		width: root.width
		visible: root.row.text !== "" && root.row.text !== root.row.title && !editor.visible
		wrapMode: Text.Wrap
		elide: Text.ElideNone
		textFormat: Text.PlainText
		ink: Config.muted
		text: root.row.text
	}

	TextField {
		id: editor

		width: root.width
		visible: false
		label: Config.lupaCorrect
		text: root.row.text
		onCommitted: function (text) {
			editor.visible = false;
			root.corrected(text);
		}
	}

	Label {
		width: root.width
		role: "caption"
		wrapMode: Text.Wrap
		elide: Text.ElideNone
		textFormat: Text.PlainText
		text: root.row.note
	}
}

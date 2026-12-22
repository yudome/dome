import QtQuick
import qs
import qs.ui

Column {
	id: root

	required property var turn

	spacing: Config.gapsIn

	Rectangle {
		width: root.width
		height: Math.max(source.height, asked.height) + Config.gapsIn * 2
		color: Config.surfaceRaised

		Icon {
			id: source

			x: Config.gapsIn
			y: Config.gapsIn
			visible: root.turn.from === "voice"
			width: Config.fontSize
			height: Config.fontSize
			size: Config.fontSize
			name: "input"
			ink: Config.muted
		}

		Label {
			id: asked

			anchors.left: parent.left
			anchors.leftMargin: Config.gapsIn + (source.visible ? source.width + Config.gapsOut : 0)
			anchors.right: parent.right
			anchors.rightMargin: Config.gapsIn
			y: Config.gapsIn
			wrapMode: Text.Wrap
			elide: Text.ElideNone
			textFormat: Text.PlainText
			text: root.turn.text
		}
	}

	Repeater {
		model: root.turn.asked

		Label {
			required property var modelData

			width: root.width
			wrapMode: Text.Wrap
			elide: Text.ElideNone
			textFormat: Text.PlainText
			ink: Config.muted
			text: modelData.text + " " + (modelData.yes ? Config.lupaYes : Config.lupaNo)
		}
	}

	Label {
		width: root.width
		visible: root.turn.reply !== ""
		wrapMode: Text.Wrap
		elide: Text.ElideNone
		textFormat: Text.PlainText
		text: root.turn.reply
	}

	Badge {
		visible: root.turn.end !== "" && root.turn.end !== "completed"
		tone: root.turn.end === "failed" ? "danger" : (root.turn.end === "partial" || root.turn.end === "timed_out") ? "warning" : "plain"
		text: root.turn.end.replace("_", " ")
	}
}

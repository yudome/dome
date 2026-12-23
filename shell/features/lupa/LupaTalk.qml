import QtQuick
import qs
import qs.ui

FocusScope {
	id: root

	property string text: ""
	property string want: ""
	property var choices: []
	property bool retry: false
	property real room: Config.lupaWidth
	property var look: ({})
	property int origin: Item.Center

	signal answered(bool yes, string text)
	signal retried()

	readonly property bool asks: root.want !== ""
	readonly property color ink: root.look.ink || Config.surface
	readonly property color fill: root.look.say || Config.foreground
	readonly property real side: Config.lupaBubbleHeight / 2 - Config.gapsIn / 2
	readonly property real gap: root.text !== "" && acts.visible ? Config.spacing : 0
	readonly property real actsWidth: acts.visible ? acts.implicitWidth : 0
	readonly property bool stacked: acts.visible && root.text !== "" && root.side * 2 + measure.implicitWidth + root.gap + root.actsWidth > root.room

	implicitWidth: root.stacked ? Math.min(root.room, root.side * 2 + Math.max(words.width, root.actsWidth)) : (root.text !== "" ? root.side : Config.gapsOut) + words.width + root.gap + root.actsWidth + (acts.visible ? Config.gapsOut : root.side)
	implicitHeight: root.stacked ? words.height + acts.height + Config.gapsOut * 3 : Math.max(Config.lupaBubbleHeight, words.height + Config.gapsOut * 2)

	function take() {
		if (root.want === "fill")
			field.focusInput();
		else
			rest.forceActiveFocus();
	}

	Keys.onEscapePressed: root.answered(false, "")

	NumberAnimation {
		id: pop

		target: shape
		property: "scale"
		from: 0.55
		to: 1
		duration: Config.lupaPopMs
		easing.type: Easing.OutBack
	}

	onVisibleChanged: if (visible) pop.restart()
	Component.onCompleted: pop.restart()

	Item {
		id: rest

		focus: true
	}

	Item {
		id: shape

		anchors.fill: parent
		transformOrigin: root.origin

		LupaCapsule {
			anchors.fill: parent
			fill: root.fill
		}

		Label {
			id: measure

			visible: false
			textFormat: Text.PlainText
			elide: Text.ElideNone
			font.pixelSize: Config.lupaTextSize
			text: root.text
		}

		Label {
			id: words

			visible: root.text !== ""
			x: root.side
			y: root.stacked ? Config.gapsOut : (root.height - height) / 2
			width: root.text === "" ? 0 : Math.min(Math.ceil(measure.implicitWidth), root.room - root.side * 2 - (root.stacked ? 0 : root.gap + root.actsWidth))
			wrapMode: Text.Wrap
			maximumLineCount: root.asks ? 8 : 5
			elide: Text.ElideRight
			textFormat: Text.PlainText
			font.pixelSize: Config.lupaTextSize
			ink: root.ink
			text: root.text
		}

		Row {
			id: acts

			visible: root.want === "pick" ? root.choices.length > 0 : root.asks || root.retry
			x: root.stacked ? root.side : root.width - width - Config.gapsOut
			y: root.stacked ? words.y + words.height + Config.gapsOut : (root.height - height) / 2
			spacing: Config.gapsOut

			LupaKey {
				visible: root.want === "yes"
				filled: true
				ink: root.ink
				over: root.fill
				label: Config.lupaYes
				onClicked: root.answered(true, "")
			}

			LupaKey {
				visible: root.want === "yes"
				soft: true
				ink: root.ink
				label: Config.lupaNo
				onClicked: root.answered(false, "")
			}

			Repeater {
				model: root.want === "pick" ? root.choices : []

				LupaKey {
					required property var modelData

					soft: true
					ink: root.ink
					label: modelData.label
					onClicked: root.answered(true, modelData.label)
				}
			}

			LupaField {
				id: field

				anchors.verticalCenter: parent.verticalCenter
				visible: root.want === "fill"
				enabled: visible
				width: root.stacked ? Math.max(implicitWidth, words.width - Config.lupaBubbleHeight) : implicitWidth
				ink: root.ink
				over: root.fill
				hint: Config.lupaType
				onSubmitted: if (root.want === "fill" && field.text.trim() !== "") root.answered(true, field.text.trim())
				onCancelled: root.answered(false, "")
			}

			LupaKey {
				visible: root.want === "fill"
				filled: true
				enabled: field.text.trim() !== ""
				ink: root.ink
				over: root.fill
				name: "enter"
				label: Config.lupaSend
				onClicked: field.submitted()
			}

			LupaKey {
				visible: root.retry && !root.asks
				filled: true
				ink: root.ink
				over: root.fill
				label: Config.lupaRetry
				onClicked: root.retried()
			}
		}
	}
}

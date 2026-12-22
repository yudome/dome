import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.services
import qs.surfacekit
import qs.ui

PanelWindow {
	id: root

	readonly property var state: Yudae.speech
	readonly property string use: root.state["for"] || ""
	readonly property bool live: root.use === "dictation" || root.use === "captions"
	readonly property string kept: root.state.kept || ""
	readonly property string failure: root.state.failure || ""
	readonly property string words: root.use === "captions" ? (root.state.captions || "") : root.live ? "" : root.kept
	readonly property bool shown: root.live || root.failure !== ""

	anchors.bottom: true
	margins.bottom: Config.gapsOut * 2
	implicitWidth: Config.speechWidth
	implicitHeight: card.height
	exclusiveZone: 0
	color: "transparent"
	visible: root.shown

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "speech"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	mask: Region {
		item: root.live ? null : card
	}

	HyprBorder {
		id: card

		width: parent.width
		height: body.height + (card.inset + Config.gapsOut) * 2

		Column {
			id: body

			x: card.inset + Config.gapsOut
			y: card.inset + Config.gapsOut
			width: card.width - x * 2
			spacing: Config.gapsIn

			Row {
				width: parent.width
				spacing: Config.gapsOut

				Icon {
					id: source

					size: Config.fontSize
					width: size
					height: size
					name: "input"
					ink: root.live ? Config.foreground : Config.muted
				}

				Label {
					width: parent.width - source.width - parent.spacing
					role: "caption"
					wrapMode: Text.Wrap
					text: !root.live ? root.failure : root.use === "captions" ? Config.speechCaptions : root.state.phase === "reading" ? Config.speechReading : Config.speechDictating
				}
			}

			Label {
				width: parent.width
				visible: root.words !== ""
				wrapMode: Text.Wrap
				elide: Text.ElideNone
				textFormat: Text.PlainText
				text: root.words
			}

			Rectangle {
				width: parent.width * Number(root.state.level || 0)
				height: Config.popupBorderWidth * 2
				visible: root.live
				color: Config.foreground
			}

			Row {
				visible: !root.live
				spacing: Config.gapsOut

				Button {
					text: Config.speechDismiss
					onClicked: Yudae.request("speech", "cancel", {})
				}

				Button {
					visible: root.kept !== ""
					kind: "primary"
					text: Config.speechInsert
					onClicked: Yudae.request("speech", "insert", {})
				}
			}
		}
	}
}

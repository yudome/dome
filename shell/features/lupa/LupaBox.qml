import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import qs
import qs.ui

PanelWindow {
	id: root

	property bool toggled: false
	readonly property bool configured: root.screen !== null
	readonly property bool active: store.running || store.listening
	readonly property bool shown: root.configured && (root.active || root.toggled)

	property bool haveSeen: false
	property bool seenPlaced: false
	property real seenX: 0
	property real seenY: 0
	property double nowMs: Date.now()

	readonly property var pending: store.confirm
	readonly property real remainingMs: root.pending ? Math.max(0, root.pending.deadlineMs - root.nowMs) : 0
	readonly property int remainingSeconds: Math.ceil(root.remainingMs / 1000)
	readonly property string confirmAgent: root.pending && root.pending.agent ? root.pending.agent : ""
	readonly property string confirmName: {
		const agent = store.agentById(root.confirmAgent);
		return agent ? (agent.name || agent.id) : root.confirmAgent;
	}

	function toggle() {
		root.toggled = !root.toggled;
	}

	function syncPlace() {
		const box = store.box;
		const placed = box.placed === true;
		const x = placed ? Number(box.x || 0) : 0;
		const y = placed ? Number(box.y || 0) : 0;

		if (root.haveSeen && placed === root.seenPlaced && x === root.seenX && y === root.seenY)
			return;

		root.haveSeen = true;
		root.seenPlaced = placed;
		root.seenX = x;
		root.seenY = y;

		if (placed)
			card.place(x, y);
		else
			card.placed = false;
	}

	Store {
		id: store
	}

	anchors {
		top: true
		left: true
		bottom: true
		right: true
	}

	implicitWidth: root.screen ? root.screen.width : 1
	implicitHeight: root.screen ? root.screen.height : 1
	exclusiveZone: -1
	color: "transparent"
	visible: root.configured && (root.shown || card.opacity > 0)

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-box"
	WlrLayershell.keyboardFocus: root.shown ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None
	WlrLayershell.focusable: true

	mask: root.shown ? boxRegion : emptyRegion

	Region {
		id: emptyRegion

		width: 0
		height: 0
	}

	Region {
		id: boxRegion

		item: card
	}

	Connections {
		target: store

		function onBoxChanged() {
			root.syncPlace();
		}
	}

	Component.onCompleted: root.syncPlace()

	Timer {
		interval: 100
		repeat: true
		running: root.pending !== null

		onTriggered: root.nowMs = Date.now()
	}

	MovableBox {
		id: card

		readonly property real screenWidth: root.screen ? root.screen.width : root.width
		readonly property real screenHeight: root.screen ? root.screen.height : root.height

		defaultX: Math.round((screenWidth - card.width) / 2)
		defaultY: Math.round(screenHeight * Config.lupaTop)
		clampEnabled: root.configured
		dragModifier: Qt.NoModifier
		width: Config.lupaWidth
		height: column.implicitHeight + card.inset * 2
		padding: Config.lupaPadding
		backgroundColor: Config.surfaceTranslucent
		opacity: root.shown ? 1 : 0
		visible: root.configured && (root.shown || opacity > 0)

		onMoved: function (x, y) {
			store.place(x, y);
		}

		Fade on opacity {
		}

		Column {
			id: column

			width: parent.width
			spacing: Config.lupaGap

			Row {
				width: parent.width
				spacing: Config.spacing

				LupaSound {
					id: sound

					anchors.verticalCenter: parent.verticalCenter
					listening: store.listening
					speaking: store.speaking
					levels: store.levels
					ttsLevels: store.ttsLevels
					userAccent: store.accent
					replyAccent: store.replyAccent
				}

				Column {
					anchors.verticalCenter: parent.verticalCenter
					width: parent.width - sound.width - Config.spacing
					spacing: Config.gapsIn

					Label {
						width: parent.width
						visible: text !== ""
						wrapMode: Text.WordWrap
						maximumLineCount: Config.lupaTranscriptLines
						elide: Text.ElideRight
						text: store.transcript
					}

					Label {
						width: parent.width
						visible: text !== ""
						role: "caption"
						ink: Config.muted
						elide: Text.ElideRight
						text: store.partial
					}
				}
			}

			TextField {
				id: field

				width: parent.width
				placeholder: Config.lupaPrompt
				label: Config.lupaPrompt

				onCommitted: function (text) {
					if (text.trim() === "")
						return;

					store.send(text);
					field.text = "";
				}
			}

			Row {
				width: parent.width
				spacing: Config.gapsOut

				Label {
					anchors.verticalCenter: parent.verticalCenter
					ink: Config.muted
					text: Config.lupaAutonomyLabel
				}

				Switch {
					anchors.verticalCenter: parent.verticalCenter
					checked: store.autonomous
					label: Config.lupaAutonomyLabel

					onToggled: function (checked) {
						store.autonomy(checked);
					}
				}
			}

			Column {
				id: agents

				width: parent.width
				spacing: Config.gapsIn
				visible: store.agents.length > 0

				Repeater {
					model: store.agents

					RowLayout {
						id: agentRow

						required property var modelData
						required property int index

						width: agents.width
						height: Config.lupaRowHeight
						spacing: Config.gapsOut

						Rectangle {
							Layout.alignment: Qt.AlignVCenter
							Layout.preferredWidth: Config.lupaDotSize
							Layout.preferredHeight: Config.lupaDotSize
							radius: Config.lupaDotSize / 2
							color: store.color(agentRow.modelData.color)
						}

						Label {
							Layout.alignment: Qt.AlignVCenter
							Layout.fillWidth: true
							elide: Text.ElideRight
							text: agentRow.modelData.name || agentRow.modelData.id || ""
						}

						Label {
							Layout.alignment: Qt.AlignVCenter
							Layout.maximumWidth: Math.max(0, agents.width * 0.4)
							role: "caption"
							ink: Config.muted
							elide: Text.ElideRight
							text: agentRow.modelData.status || ""
						}
					}
				}
			}

			Rectangle {
				visible: root.pending !== null
				width: parent.width
				height: confirmBody.implicitHeight + Config.gapsOut * 2
				color: Config.surfaceRaised
				border.width: Config.popupBorderWidth
				border.color: Config.rule

				Column {
					id: confirmBody

					anchors.left: parent.left
					anchors.right: parent.right
					anchors.top: parent.top
					anchors.margins: Config.gapsOut
					spacing: Config.gapsIn

					Row {
						width: parent.width
						spacing: Config.gapsOut

						Label {
							id: confirmLabel

							width: parent.width - countdown.width - parent.spacing
							elide: Text.ElideRight
							text: root.pending ? (root.confirmName !== "" ? root.confirmName + ": " + root.pending.action : root.pending.action) : ""
						}

						Label {
							id: countdown

							role: "value"
							text: root.remainingSeconds + Config.lupaCountdownSuffix
						}
					}

					Row {
						spacing: Config.gapsOut

						Button {
							text: Config.lupaConfirmYes
							kind: "primary"

							onClicked: if (root.pending)
								store.confirmAction(root.pending.id, true)
						}

						Button {
							text: Config.lupaConfirmNo
							kind: "secondary"

							onClicked: if (root.pending)
								store.confirmAction(root.pending.id, false)
						}
					}
				}
			}
		}
	}
}

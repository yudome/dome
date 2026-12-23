import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.appkit
import qs.services
import qs.surfacekit
import qs.ui

PanelWindow {
	id: root

	required property Store store

	property var bar: null
	property bool shown: false

	readonly property real barEdge: root.bar ? root.bar.outerMargin + root.bar.implicitHeight : 0

	screen: root.bar ? root.bar.screen : null
	anchors.top: true
	anchors.left: true
	anchors.bottom: true
	anchors.right: true
	exclusiveZone: -1
	color: "transparent"
	visible: root.shown || card.opacity > 0

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-panel"
	WlrLayershell.keyboardFocus: root.shown ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

	mask: Region {
		item: root.shown ? catcher : null
	}

	MouseArea {
		id: catcher

		anchors.fill: parent
		onClicked: root.shown = false
	}

	function open() {
		if (store.tab !== "chat")
			store.browse("chat", "");

		root.shown = true;
		page.forceActiveFocus();
	}

	HyprBorder {
		id: card

		anchors.horizontalCenter: parent.horizontalCenter
		y: root.barEdge + Config.tooltipHang
		width: Math.min(Config.lupaWidth, parent.width - Config.gapsOut * 2)
		height: page.implicitHeight + card.inset * 2
		opacity: root.shown ? 1 : 0

		Fade on opacity {
		}

		PanelPage {
			id: page

			Keys.onEscapePressed: root.shown = false

			padding: Config.panelPadding
			contentWidth: card.width - card.inset * 2 - page.padding * 2

			Column {
				width: page.contentWidth
				spacing: Config.spacing

				Item {
					width: parent.width
					height: tabs.height

					Tabs {
						id: tabs

						model: [{ label: Config.lupaTabChat, value: "chat" }, { label: Config.lupaTabMemory, value: "memory" }, { label: Config.lupaTabHistory, value: "history" }, { label: Config.lupaTabUsage, value: "usage" }]
						current: store.tab
						onPicked: function (value) {
							find.setText("");
							store.browse(value, "");
						}
					}

					Row {
						anchors.right: parent.right
						spacing: Config.gapsOut

						Select {
							visible: store.models.length > 1
							label: Config.lupaModel
							options: store.models.map(function (name) { return { label: name, value: name }; })
							value: store.model
							onPicked: function (value) { store.use(value); }
						}

						Button {
							visible: store.local
							text: store.loaded ? Config.lupaUnload : Config.lupaLoad
							onClicked: store.load()
						}
					}
				}

				SearchField {
					id: find

					width: parent.width
					visible: store.tab === "memory" || store.tab === "history"
					size: Config.fontSize
					placeholder: Config.lupaFind
					onEdited: store.browse(store.tab, find.text)
				}

				AppScroll {
					width: parent.width
					height: Math.min(rows.height, Config.lupaTranscriptHeight)
					visible: store.tab !== "chat" && store.rows.length > 0

					Column {
						id: rows

						width: parent.width - Config.scrollbarHoverWidth
						spacing: Config.spacing

						Repeater {
							model: store.rows

							LupaRow {
								required property var modelData

								width: rows.width
								row: modelData
								keepable: store.tab !== "usage"
								onPinRequested: store.pin(modelData.id, !modelData.pinned)
								onCorrected: function (text) { store.correct(modelData.id, text); }
								onForgetRequested: store.forget(modelData.id)
							}
						}
					}
				}

				EmptyState {
					anchors.horizontalCenter: parent.horizontalCenter
					visible: store.tab !== "chat" && store.rows.length === 0
					text: Config.lupaNothing
				}

				AppScroll {
					id: transcript

					width: parent.width
					height: Math.min(turns.height, Config.lupaTranscriptHeight)
					visible: store.tab === "chat" && store.turns.length > 0
					onContentHeightChanged: transcript.contentY = Math.max(0, transcript.contentHeight - transcript.height)

					Column {
						id: turns

						width: transcript.width - Config.scrollbarHoverWidth
						spacing: Config.spacing

						Repeater {
							model: store.turns

							LupaTurn {
								required property var modelData

								width: turns.width
								turn: modelData
							}
						}
					}
				}

				Label {
					width: parent.width
					visible: store.failure !== ""
					ink: Config.red
					wrapMode: Text.Wrap
					text: store.failure
				}

				Row {
					width: parent.width
					spacing: Config.gapsOut

					Switch {
						id: hidden

						anchors.verticalCenter: parent.verticalCenter
						checked: store.hidden
						label: Config.lupaPrivate
						onToggled: store.hidden = !store.hidden
					}

					Label {
						anchors.verticalCenter: parent.verticalCenter
						width: parent.width - hidden.width - parent.spacing
						text: Config.lupaPrivate
					}
				}
			}
		}
	}
}

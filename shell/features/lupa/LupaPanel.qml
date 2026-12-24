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
	property rect beside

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

	onShownChanged: if (!root.shown && store.tab !== "closed") store.browse("closed", "")

	Connections {
		target: root.store

		function onTabChanged() {
			if (root.store.tab === "closed")
				root.shown = false;
		}
	}

	function open() {
		if (store.tab === "closed")
			store.browse("memory", "");

		root.shown = true;
		page.forceActiveFocus();
	}

	HyprBorder {
		id: card

		readonly property real below: root.beside.y + root.beside.height + Config.spacing
		readonly property real above: root.beside.y - Config.spacing - height

		x: Math.max(Config.gapsOut, Math.min(root.beside.x + (root.beside.width - width) / 2, parent.width - width - Config.gapsOut))
		y: below + height <= parent.height || above < 0 ? Math.max(0, Math.min(below, parent.height - height)) : above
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

						model: [{ label: Config.lupaTabMemory, value: "memory" }, { label: Config.lupaTabHistory, value: "history" }, { label: Config.lupaTabUsage, value: "usage" }]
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

				Row {
					spacing: Config.gapsOut
					visible: store.tab === "usage" && store.plan !== "off"

					Button {
						text: store.plan === "in" ? Config.lupaPlanOut : store.plan === "waiting" ? Config.lupaPlanWaiting : Config.lupaPlanIn
						onClicked: store.sign(store.plan === "out" ? "in" : "out")
					}

					Button {
						visible: store.plan === "in"
						text: Config.lupaPlanUsage
						onClicked: store.sign("usage")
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
					visible: store.rows.length > 0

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
					visible: store.tab !== "closed" && store.rows.length === 0
					text: Config.lupaNothing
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

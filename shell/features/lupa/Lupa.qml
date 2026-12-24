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
	WlrLayershell.namespace: "lupa"
	WlrLayershell.keyboardFocus: !root.shown ? WlrKeyboardFocus.None : store.confirm !== null ? WlrKeyboardFocus.Exclusive : store.acting ? WlrKeyboardFocus.None : store.busy ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.Exclusive

	mask: Region {
		item: root.shown ? card : null
	}

	function toggle() {
		if (root.shown) {
			root.dismiss();
			return;
		}

		store.open();
		root.reveal();
	}

	function dismiss() {
		if (store.listening)
			store.keep();

		root.shown = false;
	}

	function reveal() {
		root.shown = true;
		composer.focusInput();
	}

	function submit() {
		const text = composer.text;

		if (text.trim() === "")
			return;

		store.send(text, function (result) {
			if (result !== null && composer.text === text)
				composer.text = "";
		});
	}

	Connections {
		target: root.store

		function onListeningChanged() {
			if (root.store.listening)
				root.reveal();
		}

		function onConfirmChanged() {
			if (root.store.confirm === null)
				composer.focusInput();
			else
				root.reveal();
		}

		function onDraftChanged() {
			if (root.store.draft !== "" && composer.text === "")
				composer.text = root.store.draft;
		}
	}

	Component.onCompleted: if (store.listening || store.confirm !== null) root.reveal()

	LupaBubble {
		bubble: store.bubble
		hushed: root.shown
	}

	LupaCursor {
		pointer: Yudae.lupaPointer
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
					visible: store.tab === "chat" && (store.turns.length > 0 || store.confirm !== null)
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

						Column {
							visible: store.confirm !== null
							width: parent.width
							spacing: Config.gapsOut

							Label {
								width: parent.width
								wrapMode: Text.Wrap
								elide: Text.ElideNone
								textFormat: Text.PlainText
								text: store.confirm ? store.confirm.text : ""
							}

							Row {
								spacing: Config.gapsOut

								Button {
									id: no

									text: Config.lupaNo
									KeyNavigation.tab: yes
									Keys.onEscapePressed: store.answer(false)
									onClicked: store.answer(false)
								}

								Button {
									id: yes

									kind: "primary"
									text: Config.lupaYes
									KeyNavigation.tab: no
									Keys.onEscapePressed: store.answer(false)
									onClicked: store.answer(true)
								}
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

				Column {
					width: parent.width
					visible: store.steps.length > 0 && store.confirm === null
					spacing: Config.gapsIn

					Repeater {
						model: store.steps

						Label {
							required property var modelData

							width: parent.width
							role: "caption"
							textFormat: Text.PlainText
							text: modelData
						}
					}
				}

				Row {
					visible: store.microphone || store.looking
					spacing: Config.gapsOut

					Badge {
						visible: store.microphone
						tone: "danger"
						text: Config.lupaMicrophone
					}

					Badge {
						visible: store.looking
						tone: "warning"
						text: Config.lupaLooking
					}
				}

				Label {
					width: parent.width
					visible: store.control
					ink: Config.yellow
					wrapMode: Text.Wrap
					elide: Text.ElideNone
					text: Config.lupaControl
				}

				Row {
					visible: store.busy && store.confirm === null
					width: parent.width
					spacing: Config.gapsOut

					Braille {
						id: spinner

						anchors.verticalCenter: parent.verticalCenter
						running: store.busy && root.shown
						ink: Config.foreground
					}

					Label {
						width: parent.width - spinner.width - parent.spacing
						role: "caption"
						text: store.listening ? (composer.text !== "" && store.heard !== "" ? store.heard : store.paused ? Config.lupaPaused : Config.lupaListening) : store.status !== "" ? store.status : Config.lupaThinking
					}
				}

				LupaComposer {
					id: composer

					width: parent.width
					listening: store.listening
					busy: store.busy
					paused: store.paused
					heard: store.heard
					last: store.last
					level: store.level
					onSubmitted: root.submit()
					onListenRequested: store.listen()
					onStopRequested: store.stop()
					onPauseRequested: store.pause()
					onKeepRequested: store.keep()
					onCloseRequested: store.confirm !== null ? store.answer(false) : root.dismiss()
					hidden: store.hidden
					onHideRequested: store.hidden = !store.hidden
				}
			}
		}
	}
}

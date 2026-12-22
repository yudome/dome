import QtQuick
import qs
import qs.appkit
import qs.surfacekit
import qs.ui

HyprBorder {
	id: root

	property var memory: null
	property bool confirmAll: false
	property string note: ""
	property real nowMs: Date.now()

	readonly property var items: root.memory && root.memory.items !== undefined && root.memory.items !== null ? root.memory.items : []
	readonly property int count: root.memory && root.memory.count !== undefined && root.memory.count !== null ? Number(root.memory.count) : root.items.length
	readonly property bool paused: root.memory ? root.memory.paused === true : false
	readonly property bool empty: root.items.length === 0
	readonly property string countText: root.count === 1 ? "1 " + Config.lupaMemoryItem : root.count + " " + Config.lupaMemoryItems

	width: panel.implicitWidth + root.inset * 2
	height: panel.implicitHeight + root.inset * 2

	padding: Config.gapsIn
	borderWidth: -1
	backgroundColor: Config.surfaceTranslucent
	shadowEnabled: true
	shadowTopReach: -1
	shadowBottomReach: -1

	signal forgetRequested(var id)
	signal forgetAllRequested()
	signal learningToggled(bool on)
	signal exportRequested()

	onVisibleChanged: {
		if (root.visible) {
			root.nowMs = Date.now();
			return;
		}

		root.confirmAll = false;
		root.note = "";
		noteTimer.stop();
	}
	onCountChanged: if (root.count === 0)
		root.confirmAll = false

	function relativeTime(created) {
		const stamp = Number(created);

		if (!isFinite(stamp) || stamp <= 0)
			return "";

		const seconds = Math.max(0, Math.floor(root.nowMs / 1000) - Math.floor(stamp));

		if (seconds < 60)
			return "now";

		const minutes = Math.floor(seconds / 60);

		if (minutes < 60)
			return minutes + "m";

		const hours = Math.floor(minutes / 60);

		if (hours < 24)
			return hours + "h";

		return Math.floor(hours / 24) + "d";
	}

	function kindText(kind) {
		if (kind === "preference")
			return Config.lupaMemoryKindPreference;

		if (kind === "note")
			return Config.lupaMemoryKindNote;

		return Config.lupaMemoryKindFact;
	}

	Timer {
		id: noteTimer

		interval: Config.lupaMemoryNoteMs
		onTriggered: root.note = ""
	}

	Timer {
		interval: 30000
		repeat: true
		running: root.visible
		onTriggered: root.nowMs = Date.now()
	}

	component MemoryRow: ListRow {
		id: row

		property var item: null

		implicitHeight: Math.max(Config.rowHeight, content.height + Config.gapsOut * 2)
		hoverable: false
		rule: true

		body: Item {
			id: content

			anchors.left: parent.left
			anchors.right: parent.right
			anchors.verticalCenter: parent.verticalCenter
			height: column.implicitHeight

			Column {
				id: column

				width: parent.width
				spacing: Config.gapsIn

				Item {
					width: parent.width
					height: Math.max(tag.implicitHeight, age.implicitHeight)

					Badge {
						id: tag

						anchors.left: parent.left
						anchors.verticalCenter: parent.verticalCenter
						text: row.item ? root.kindText(row.item.kind) : ""
					}

					Label {
						id: age

						anchors.right: parent.right
						anchors.verticalCenter: parent.verticalCenter
						role: "caption"
						text: row.item ? root.relativeTime(row.item.created) : ""
					}
				}

				Label {
					width: parent.width
					wrapMode: Text.WordWrap
					text: row.item ? String(row.item.text || "") : ""
				}
			}
		}

		IconButton {
			anchors.verticalCenter: parent.verticalCenter
			box: Config.appChipHeight
			size: Config.fontSize
			name: "remove"
			label: Config.lupaMemoryForget
			onClicked: root.forgetRequested(row.item ? row.item.id : -1)
		}
	}

	PanelPage {
		id: panel

		anchors.fill: parent
		padding: Config.lupaBoxPadding
		contentWidth: Config.lupaMemoryWidth
		contentHeight: column.implicitHeight
		focus: false

		Column {
			id: column

			width: Config.lupaMemoryWidth
			spacing: Config.gapsOut

			PanelHeader {
				width: column.width
				title: Config.lupaMemoryTitle
				value: root.countText

				Badge {
					anchors.verticalCenter: parent.verticalCenter
					visible: root.paused
					text: Config.lupaMemoryPaused
					tone: "warning"
				}

				Label {
					anchors.verticalCenter: parent.verticalCenter
					role: "caption"
					text: Config.lupaMemoryLearning
				}

				Switch {
					anchors.verticalCenter: parent.verticalCenter
					checked: !root.paused
					label: Config.lupaMemoryLearning

					onToggled: function (on) { root.learningToggled(on); }
				}
			}

			Item {
				id: listArea

				width: column.width
				height: root.empty ? Config.lupaMemoryEmptyHeight : Math.min(rows.implicitHeight, Config.lupaMemoryListHeight)

				AppScroll {
					id: scroll

					anchors.fill: parent
					visible: !root.empty

					Column {
						id: rows

						width: scroll.width
						spacing: 0

						Repeater {
							model: root.visible ? root.items : []

							delegate: MemoryRow {
								required property var modelData

								width: rows.width
								item: modelData
							}
						}
					}
				}

				EmptyState {
					id: emptyState

					anchors.centerIn: parent
					visible: root.empty
					icon: "memory"
					text: Config.lupaMemoryEmpty
				}
			}

			Item {
				id: actions

				width: column.width
				height: exportButton.height
				visible: !root.confirmAll

				Button {
					id: exportButton

					anchors.left: parent.left
					anchors.verticalCenter: parent.verticalCenter
					text: Config.lupaMemoryExport

					onClicked: {
						root.exportRequested();
						root.note = Config.lupaMemoryExported;
						noteTimer.restart();
					}
				}

				Button {
					anchors.right: parent.right
					anchors.verticalCenter: parent.verticalCenter
					kind: "danger"
					enabled: root.count > 0
					text: Config.lupaMemoryForgetAll

					onClicked: root.confirmAll = true
				}
			}

			Item {
				id: confirmRow

				width: column.width
				height: Math.max(confirmButtons.height, confirmLabel.implicitHeight)
				visible: root.confirmAll

				Label {
					id: confirmLabel

					anchors.left: parent.left
					anchors.right: confirmButtons.left
					anchors.rightMargin: Config.gapsOut
					anchors.verticalCenter: parent.verticalCenter
					role: "caption"
					text: Config.lupaMemoryForgetAllConfirm
				}

				Row {
					id: confirmButtons

					anchors.right: parent.right
					anchors.verticalCenter: parent.verticalCenter
					spacing: Config.gapsOut

					Button {
						text: Config.lupaMemoryForgetAll
						kind: "danger"

						onClicked: {
							root.confirmAll = false;
							root.forgetAllRequested();
						}
					}

					Button {
						text: Config.lupaMemoryCancel

						onClicked: root.confirmAll = false
					}
				}
			}

			Label {
				width: column.width
				visible: root.note !== ""
				role: "caption"
				text: root.note
			}
		}
	}
}

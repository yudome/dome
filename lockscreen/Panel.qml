import QtQuick
import Quickshell
import qs
import qs.ui
import qs.appkit

Item {
	id: root

	required property var view

	readonly property var store: root.view.store
	readonly property bool choosing: root.view.greeter && root.store.choosing

	SystemClock {
		id: clock

		precision: Config.lockClockFormat.indexOf("s") >= 0 ? SystemClock.Seconds : SystemClock.Minutes
	}

	HyprBorder {
		id: card

		anchors.horizontalCenter: parent.horizontalCenter
		anchors.verticalCenter: parent.verticalCenter
		width: Config.lockCardWidth + card.inset * 2
		height: column.implicitHeight + card.inset * 2
		padding: Config.launcherPadding
		backgroundColor: Config.surfaceTranslucent

		Connections {
			target: root.store

			function onShook() {
				shake.restart();
			}
		}

		SequentialAnimation {
			id: shake

			loops: 2
			NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: Config.launcherPadding; duration: Motion.toggleMs / 2 }
			NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: -Config.launcherPadding; duration: Motion.toggleMs }
			NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: 0; duration: Motion.toggleMs / 2 }
		}

		Column {
			id: column

			width: parent.width
			visible: !root.choosing
			spacing: Config.launcherGap

			Label {
				width: parent.width
				horizontalAlignment: Text.AlignHCenter
				font.pixelSize: Config.lockClockSize
				font.weight: Font.Medium
				font.features: ({ "tnum": 1 })
				text: Qt.formatTime(clock.date, Config.lockClockFormat)
			}

			Label {
				width: parent.width
				horizontalAlignment: Text.AlignHCenter
				font.pixelSize: Config.lockDateSize
				ink: Config.muted
				text: Qt.formatDate(clock.date, Config.lockDateFormat)
			}

			Label {
				width: parent.width
				opacity: root.store.message !== "" ? 1 : 0
				horizontalAlignment: Text.AlignHCenter
				role: "caption"
				ink: Config.red
				text: root.store.message
			}

			SearchField {
				id: field

				width: parent.width
				boxHeight: Config.lockFieldHeight
				glyph: Config.iconLock
				size: Config.launcherFontSize
				centered: true
				text: root.store.reveal ? root.store.password : ""
				placeholder: root.store.mode === "checking" ? Config.lockCheckingText : ""

				MouseArea {
					anchors.fill: parent
					onClicked: root.store.wake()
				}

				Hint {
					anchors.centerIn: parent
					shown: root.store.password === "" && root.store.mode !== "checking" && mask.rowWidth === 0
					text: Config.lockUnlockHint
					shortcut: ""
					size: Config.launcherFontSize
					maxWidth: field.width - 2 * field.padding
				}

				Item {
					id: mask

					readonly property real dot: Math.round(Config.lockFieldHeight / 5)
					readonly property real step: mask.dot + Config.gapsIn
					readonly property int fit: Math.max(1, Math.floor((mask.width - mask.dot) / Math.max(1, mask.step)) + 1)
					readonly property int count: Math.min(root.store.password.length, mask.fit)
					readonly property real rowWidth: marks.width

					anchors.fill: parent
					clip: true
					visible: !root.store.reveal

					Item {
						id: marks

						x: Math.round((mask.width - width) / 2)
						anchors.verticalCenter: parent.verticalCenter
						width: Math.max(0, mask.count * mask.step - Config.gapsIn)
						height: mask.dot

						Behavior on width {
							NumberAnimation {
								duration: Motion.toggleMs
								easing.type: Easing.OutCubic
							}
						}

						Row {
							spacing: Config.gapsIn

							Repeater {
								model: mask.fit

								delegate: Rectangle {
									id: mark

									required property int index
									readonly property bool live: mark.index < mask.count

									width: mask.dot
									height: mask.dot
									radius: width / 2
									color: Config.foreground
									scale: 0
									opacity: mark.live ? 1 : 0

									Component.onCompleted: mark.scale = mark.live ? 1 : 0
									onLiveChanged: (mark.live ? popIn : popOut).restart()

									NumberAnimation {
										id: popIn

										target: mark
										property: "scale"
										from: 0
										to: 1
										duration: Motion.toggleMs
										easing.type: Easing.OutBack
										easing.overshoot: 4
									}

									NumberAnimation {
										id: popOut

										target: mark
										property: "scale"
										from: 1
										to: 0
										duration: Motion.toggleMs
										easing.type: Easing.InBack
										easing.overshoot: 2
									}

									Fade on opacity {
										duration: Motion.toggleMs
									}
								}
							}
						}
					}
				}

				RevealToggle {
					anchors.right: parent.right
					anchors.rightMargin: Config.gapsIn
					anchors.verticalCenter: parent.verticalCenter
					box: Config.lockFieldHeight - Config.gapsIn * 2
					shown: root.store.reveal
					activeFocusOnTab: false
					onToggle: root.store.reveal = !root.store.reveal
				}
			}

			IconRow {
				id: power

				property int at: -1
				readonly property var actions: root.view.greeter ? [{ name: "Switch", glyph: Config.iconUser }].concat(root.store.actions) : root.store.actions

				anchors.horizontalCenter: parent.horizontalCenter
				columns: power.actions.length
				cell: Config.lockCellSize
				iconSize: Math.round(power.cell * Config.powerIconSize / Config.powerCellSize)
				highlightSize: power.hovered ? Math.round(power.cell * Config.powerHighlightSize / Config.powerCellSize) : 0
				labelSize: Config.powerLabelSize
				labeled: power.hovered
				model: power.actions
				index: Math.max(0, power.at)
				interactive: true
				onHover: index => power.at = index
				onPicked: index => {
					const action = power.actions[index];
					if (action.power)
						root.store.power(action.power);
					else
						root.store.choosing = true;
				}
			}
		}

		Item {
			id: menu

			width: parent.width
			height: column.implicitHeight
			visible: root.choosing

			IconButton {
				glyph: Config.iconReturn
				label: "Back"
				size: Config.lockMenuTextSize
				box: Config.lockMenuRowHeight
				onClicked: root.store.choosing = false
			}

			Loader {
				anchors.centerIn: parent
				active: root.view.greeter
				sourceComponent: Choices {
					auth: root.view.auth
				}
			}
		}
	}
}

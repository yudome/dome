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

		precision: (Config.lockHourFormat + Config.lockMinuteFormat).indexOf("s") >= 0 ? SystemClock.Seconds : SystemClock.Minutes
	}

	readonly property string hour: Qt.formatTime(clock.date, Config.lockHourFormat + (Config.lockMeridiemFormat ? " " + Config.lockMeridiemFormat : "")).split(" ")[0]
	readonly property string weekday: Qt.formatDate(clock.date, Config.lockWeekdayFormat).toUpperCase()
	readonly property string month: Qt.formatDate(clock.date, Config.lockMonthFormat).toUpperCase()
	readonly property bool caretShown: root.store.password !== "" || root.fieldTouched

	property bool fieldTouched: false
	property bool alert: false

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
				root.alert = true;
				flash.restart();
				shake.restart();
			}
		}

		Timer {
			id: flash

			interval: Motion.toggleMs / 2
			onTriggered: root.alert = false
		}

		SequentialAnimation {
			id: shake

			NumberAnimation { target: field; property: "anchors.horizontalCenterOffset"; to: Config.launcherPadding / 2; duration: Motion.toggleMs / 2; easing.type: Easing.InOutSine }
			NumberAnimation { target: field; property: "anchors.horizontalCenterOffset"; to: -Config.launcherPadding / 4; duration: Motion.toggleMs / 2; easing.type: Easing.InOutSine }
			NumberAnimation { target: field; property: "anchors.horizontalCenterOffset"; to: Config.launcherPadding / 8; duration: Motion.toggleMs / 2; easing.type: Easing.InOutSine }
			NumberAnimation { target: field; property: "anchors.horizontalCenterOffset"; to: 0; duration: Motion.toggleMs / 2; easing.type: Easing.InOutSine }
		}

		Column {
			id: column

			width: parent.width
			visible: !root.choosing
			spacing: Config.launcherGap

			Item {
				id: dial

				width: parent.width
				height: minutesLabel.y + minutesLabel.inkBottom

				Label {
					id: hoursLabel

					anchors.horizontalCenter: parent.horizontalCenter
					anchors.top: parent.top
					anchors.topMargin: -hoursLabel.inkTop
					font.pixelSize: Config.lockClockSize
					font.weight: Font.Medium
					font.features: ({ "tnum": 1 })
					text: root.hour
				}

				Label {
					id: minutesLabel

					anchors.horizontalCenter: parent.horizontalCenter
					anchors.top: hoursLabel.top
					anchors.topMargin: hoursLabel.inkBottom + Config.gapsOut - minutesLabel.inkTop
					font.pixelSize: Config.lockClockSize
					font.weight: Font.Medium
					font.features: ({ "tnum": 1 })
					text: Qt.formatTime(clock.date, Config.lockMinuteFormat)
				}
			}

			Label {
				width: parent.width
				horizontalAlignment: Text.AlignHCenter
				font.pixelSize: Config.lockDateSize
				text: root.weekday + " " + root.month
			}

			Label {
				width: parent.width
				opacity: root.store.message !== "" ? 1 : 0
				horizontalAlignment: Text.AlignHCenter
				role: "caption"
				font.pixelSize: Config.launcherFontSize
				ink: Config.red
				text: root.store.message
			}

			SearchField {
				id: field

				width: parent.width
				anchors.horizontalCenter: parent.horizontalCenter
				boxHeight: Config.lockFieldHeight
				glyph: Config.iconLock
				size: Config.launcherFontSize
				centered: true

				MouseArea {
					id: hitArea

					property point origin

					anchors.fill: parent

					onPressed: mouse => {
						root.store.selected = false;
						hitArea.origin = Qt.point(mouse.x, mouse.y);
					}
					onClicked: {
						root.store.wake();
						root.fieldTouched = true;
					}
					onDoubleClicked: root.store.selectAll()
					onPositionChanged: mouse => {
						if (hitArea.pressed && (Math.abs(mouse.x - hitArea.origin.x) > Config.gapsOut || Math.abs(mouse.y - hitArea.origin.y) > Config.gapsOut))
							root.store.selectAll();
					}
				}

				Hint {
					anchors.centerIn: parent
					shown: !root.caretShown && root.store.mode !== "checking"
					text: Config.lockUnlockHint
					shortcut: ""
					size: Config.launcherFontSize
					maxWidth: field.width - 2 * field.padding
				}

				Rectangle {
					id: revealSelection

					anchors.verticalCenter: parent.verticalCenter
					visible: root.store.selected && root.store.reveal
					x: field.width / 2 - revealMetrics.width / 2 - Config.gapsIn
					width: Math.max(0, revealMetrics.width + 2 * Config.gapsIn)
					height: Math.round(Config.lockFieldHeight / 2)
					color: Config.selection
				}

				Label {
					anchors.left: parent.left
					anchors.right: parent.right
					anchors.leftMargin: field.padding
					anchors.rightMargin: field.padding
					anchors.verticalCenter: parent.verticalCenter
					visible: root.store.reveal
					horizontalAlignment: Text.AlignHCenter
					font.pixelSize: Config.launcherFontSize
					ink: root.store.selected ? Config.selectionText : Config.foreground
					text: root.store.password
				}

				Item {
					id: mask

					readonly property real dot: Math.round(Config.lockFieldHeight / 5)
					readonly property real step: mask.dot + Config.gapsIn
					readonly property int fit: Math.max(1, Math.floor((mask.width - mask.dot) / Math.max(1, mask.step)) + 1)
					readonly property int count: Math.min(root.store.password.length, mask.fit)

					anchors.fill: parent
					clip: true
					visible: !root.store.reveal

					Rectangle {
						anchors.verticalCenter: parent.verticalCenter
						visible: root.store.selected
						x: marks.x - Config.gapsIn
						width: Math.max(0, marks.width + 2 * Config.gapsIn)
						height: Math.round(Config.lockFieldHeight / 2)
						color: Config.selection
					}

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
									color: root.alert ? Config.red : (root.store.selected ? Config.selectionText : Config.foreground)
									scale: 0
									opacity: mark.live ? 1 : 0

									Behavior on color {
										ColorAnimation {
											duration: Motion.toggleMs / 2
											easing.type: Motion.easing
										}
									}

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

				TextMetrics {
					id: revealMetrics

					font.family: Config.fontFamily
					font.pixelSize: Config.launcherFontSize
					font.features: ({ "liga": 0, "calt": 0, "dlig": 0 })
					text: root.store.password
				}

				Rectangle {
					id: caret

					property bool lit: true

					readonly property real textEnd: root.store.reveal ? field.width / 2 + revealMetrics.width / 2 : marks.x + marks.width + (marks.width > 0 ? Config.gapsIn : 0)

					x: Math.min(caret.textEnd, field.width - field.padding - caret.width)
					y: Math.round((field.height - caret.height) / 2)
					width: Math.round(Config.lockFieldHeight / 20)
					height: Math.round(Config.lockFieldHeight / 2)
					color: Config.foreground
					visible: root.caretShown && !root.store.selected && caret.lit

					Timer {
						running: root.caretShown
						repeat: true
						interval: Qt.styleHints.cursorFlashTime / 2
						onTriggered: caret.lit = !caret.lit
						onRunningChanged: caret.lit = true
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

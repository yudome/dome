import QtQuick
import qs
import qs.services
import qs.ui

BarStat {
	id: root

	readonly property string tailState: Tailscale.state
	readonly property bool waving: Tailscale.busy || root.tailState === "starting"

	iconWidth: root.iconInkHeight + Config.gapsIn
	iconHeight: root.iconWidth

	iconComponent: Component {
		Item {
			id: grid

			readonly property color paint: parent.ink
			readonly property real dot: Math.max(2, Math.round(Math.min(width, height) * 0.24))
			readonly property real gap: Math.max(1, Math.floor((Math.min(width, height) - grid.dot * 3) / 2))
			readonly property real side: grid.dot * 3 + grid.gap * 2
			readonly property real originX: Math.round((grid.width - grid.side) / 2)
			readonly property real originY: Math.round((grid.height - grid.side) / 2)
			readonly property var mask: [1, 1, 1, 0, 1, 0, 0, 1, 0]
			readonly property var ring: [0, 1, 2, 5, 8, 7, 6, 3]
			property int step: 0

			width: parent.width
			height: parent.height

			Timer {
				interval: Config.tailscaleWaveMs
				repeat: true
				running: root.waving && root.onScreen

				onTriggered: grid.step = (grid.step + 1) % grid.ring.length
			}

			Repeater {
				model: 9

				delegate: Rectangle {
					required property int index

					readonly property bool lit: root.waving
						? grid.ring[grid.step] === index
						: root.tailState === "running" && grid.mask[index] === 1

					x: grid.originX + (index % 3) * (grid.dot + grid.gap)
					y: grid.originY + Math.floor(index / 3) * (grid.dot + grid.gap)
					width: grid.dot
					height: grid.dot
					radius: grid.dot / 2
					color: lit ? grid.paint : Config.dim
				}
			}
		}
	}

	popupAlignRight: true

	popupContent: Component {
		TailscalePanel {
			onCloseRequested: root.closePopup()
		}
	}
}

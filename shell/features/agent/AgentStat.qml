import QtQuick
import qs
import qs.services
import qs.ui

BarStat {
	id: root

	property bool sampleOnly: false

	inkId: "agent"

	iconWidth: root.iconInkHeight / 0.88

	iconComponent: Component {
		AgentFace {
			width: parent.width
			height: parent.height

			mood: root.sampleOnly ? "idle" : Yudae.state
			paused: root.sampleOnly || !root.onScreen
		}
	}

	popupContent: Component {
		AgentPanel {
			source: root
		}
	}

	popupAlignRight: true

	popupPreload: true
}

import QtQuick
import Quickshell
import qs.ui
import qs

BarText {
	id: root

	inkId: "clock"

	property var settings: null

	readonly property string format: root.settings && root.settings.format ? root.settings.format : Config.clockFormat
	readonly property string stamp: Qt.formatDateTime(clock.date, root.format)

	text: root.stamp

	SystemClock {
		id: clock
		precision: root.format.indexOf("s") >= 0 ? SystemClock.Seconds : SystemClock.Minutes
		enabled: root.onScreen
	}

	popupContent: Component {
		Calendar {
			onCloseRequested: root.closePopup()
		}
	}
}

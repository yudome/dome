import QtQuick
import qs

Item {
	id: root

	property var entries: []
	property real rowHeight: Config.launcherRowHeight
	property int rows: Config.launcherRows
	property real fontSize: Config.launcherFontSize

	readonly property int count: root.entries.length
	readonly property int activeIndex: Math.max(0, root.entries.findIndex(function (entry) { return !!entry.active; }))
	readonly property string listing: root.entries.map(function (entry) { return entry.id; }).join("\n")

	default property alias content: body.data

	signal reselect()

	onListingChanged: root.reselect()
	Component.onCompleted: root.reselect()

	Item {
		id: body

		anchors.fill: parent
		visible: root.count > 0
	}

	LauncherEmpty {
		anchors.fill: parent
		visible: root.count === 0
		size: root.fontSize
	}
}

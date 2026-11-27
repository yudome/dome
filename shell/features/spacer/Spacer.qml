import QtQuick
import qs

Item {
	id: root

	property var settings: null

	implicitWidth: root.settings && root.settings.size ? root.settings.size : Config.spacing
	implicitHeight: 1
}

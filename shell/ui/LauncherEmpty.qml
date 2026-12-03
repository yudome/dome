import QtQuick
import qs

Item {
	id: root

	property real size: Config.launcherFontSize

	Label {
		anchors.left: parent.left
		anchors.right: parent.right
		anchors.leftMargin: Config.launcherPadding
		anchors.rightMargin: Config.launcherPadding
		anchors.verticalCenter: parent.verticalCenter
		horizontalAlignment: Text.AlignHCenter
		font.pixelSize: root.size
		ink: Config.muted
		text: Config.launcherEmpty
	}
}

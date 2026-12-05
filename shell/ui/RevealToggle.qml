import QtQuick
import qs

IconButton {
	id: root

	property bool shown: false
	property string actionShow: "Show"
	property string actionHide: "Hide"

	signal toggle()

	glyph: root.shown ? Config.iconEyeOff : Config.iconEye
	Accessible.name: root.shown ? root.actionHide : root.actionShow
	onClicked: root.toggle()
}

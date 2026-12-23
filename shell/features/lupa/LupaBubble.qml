import QtQuick
import Quickshell
import Quickshell.Wayland
import qs

PanelWindow {
	id: root

	required property Store store
	required property var box
	property string text: ""
	property string want: ""
	property string label: ""
	property bool retry: false
	property bool shown: true
	property bool holds: false

	readonly property var place: Yard.screenAt(root.box)
	readonly property bool live: root.want !== "" || root.retry || root.label !== ""
	readonly property real pad: Config.lupaShadowY * 3
	readonly property bool leans: root.box && root.box.side === "left"

	screen: root.place
	visible: root.shown && root.place !== null && (root.text !== "" || root.label !== "")
	anchors.top: true
	anchors.left: true
	margins.left: root.place ? root.box.x - root.place.x - root.pad : 0
	margins.top: root.place ? root.box.y - root.place.y - root.pad : 0
	implicitWidth: root.box ? root.box.w + root.pad * 2 : 1
	implicitHeight: root.box ? root.box.h + root.pad * 2 : 1
	exclusiveZone: -1
	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-bubble"
	WlrLayershell.keyboardFocus: root.holds && root.visible ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

	mask: Region {
		item: root.live ? talk : null
	}

	onVisibleChanged: if (visible && root.holds) talk.take()

	LupaTalk {
		id: talk

		x: root.leans ? root.width - root.pad - width : root.box && (root.box.side === "above" || root.box.side === "below") ? (root.width - width) / 2 : root.pad
		y: root.box && root.box.side === "below" ? root.pad : root.box && root.box.side === "above" ? root.height - root.pad - height : (root.height - height) / 2
		width: implicitWidth
		height: implicitHeight
		focus: true
		origin: root.leans ? Item.Right : Item.Left
		look: root.store.look
		room: root.box ? root.box.w : Config.lupaWidth
		text: root.label === "" ? root.text : ""
		want: root.label !== "" ? "pick" : root.want
		choices: root.label !== "" ? [{ label: root.label }] : []
		retry: root.retry
		onAnswered: function (yes, text) { root.store.answer(yes, text); }
		onRetried: root.store.again()
	}
}

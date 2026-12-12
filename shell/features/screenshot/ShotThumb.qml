import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.services
import qs.ui

PanelWindow {
	id: root

	property var latest: Screenshot.latest
	property string after: Screenshot.after
	property var thumb: Screenshot.thumb

	readonly property string path: root.latest ? (root.latest.path || "") : ""
	readonly property real gap: Config.gapsOut
	readonly property real longest: Math.max(1, Number(root.thumb.size) || 0)
	readonly property real aspect: root.latest && root.latest.width > 0 && root.latest.height > 0 ? root.latest.width / root.latest.height : 1
	readonly property real cardWidth: root.aspect >= 1 ? root.longest : root.longest * root.aspect
	readonly property real cardHeight: root.aspect >= 1 ? root.longest / root.aspect : root.longest
	readonly property bool right: String(root.thumb.corner || "").indexOf("Right") >= 0
	readonly property bool bottom: String(root.thumb.corner || "").indexOf("bottom") >= 0
	readonly property int edgeX: root.right ? 1 : -1
	readonly property int edgeY: root.bottom ? 1 : -1
	readonly property int ms: Math.max(0, Math.round(Number(root.thumb.ms) || 0))

	property var dismissed: null
	property int revision: 0
	property real dragX: 0
	property real dragY: 0

	readonly property bool shown: root.after === "thumbnail" && root.latest !== null && root.path !== "" && root.latest !== root.dismissed
	readonly property url imageSource: root.path === "" ? "" : Qt.resolvedUrl(root.path) + "?v=" + root.revision

	anchors.left: !root.right
	anchors.right: root.right
	anchors.top: !root.bottom
	anchors.bottom: root.bottom

	screen: {
		const name = root.latest ? String(root.latest.monitor || "") : ""
		const screens = Quickshell.screens

		for (var i = 0; i < screens.length; i++)
			if (screens[i].name === name)
				return screens[i]

		return screens.length > 0 ? screens[0] : null
	}

	implicitWidth: root.cardWidth + root.gap * 2
	implicitHeight: root.cardHeight + root.gap * 2
	visible: root.shown || slide.opacity > 0
	color: "transparent"
	exclusiveZone: -1

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "screenshot-thumb"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	onLatestChanged: {
		root.revision = root.revision + 1;

		if (root.shown && root.ms > 0 && !hover.hovered)
			life.restart();
	}

	HoverHandler {
		id: hover
	}

	Timer {
		id: life

		interval: root.ms
		running: root.shown && root.ms > 0 && !hover.hovered && !area.pressed && !area.draggingOut
		repeat: false
		onTriggered: root.dismissed = root.latest
	}

	function activate() {
		root.dismissed = root.latest;
		Screenshot.open();
	}

	function dismiss() {
		root.dismissed = root.latest;
		Screenshot.dismiss();
	}

	Item {
		id: slide

		x: root.shown ? root.gap : (root.right ? root.implicitWidth : -root.cardWidth)
		y: root.shown ? root.gap : (root.bottom ? root.implicitHeight : -root.cardHeight)
		width: root.cardWidth
		height: root.cardHeight
		opacity: root.shown ? 1 : 0

		Behavior on x {
			NumberAnimation {
				duration: Config.popupSlideMs
				easing.type: Easing.OutCubic
			}
		}

		Behavior on y {
			NumberAnimation {
				duration: Config.popupSlideMs
				easing.type: Easing.OutCubic
			}
		}

		Fade on opacity {}

		Item {
			id: card

			x: root.dragX
			y: root.dragY
			width: root.cardWidth
			height: root.cardHeight

			Behavior on x {
				enabled: !area.pressed

				NumberAnimation {
					duration: Config.popupSlideMs
					easing.type: Easing.OutCubic
				}
			}

			Behavior on y {
				enabled: !area.pressed

				NumberAnimation {
					duration: Config.popupSlideMs
					easing.type: Easing.OutCubic
				}
			}

			Accessible.role: Accessible.Button
			Accessible.name: "Open"
			Accessible.onPressAction: root.activate()

			Rectangle {
				anchors.fill: parent
				color: Config.surfaceRaised
				border.width: Config.popupBorderWidth
				border.color: Config.rule
			}

			Image {
				anchors.fill: parent
				source: root.imageSource
				sourceSize.width: Math.round(root.cardWidth * Screen.devicePixelRatio)
				sourceSize.height: Math.round(root.cardHeight * Screen.devicePixelRatio)
				fillMode: Image.PreserveAspectFit
				asynchronous: true
				cache: false
				visible: status === Image.Ready
			}

			Rectangle {
				id: closeBack

				anchors.top: parent.top
				anchors.right: parent.right
				width: close.width
				height: close.height
				color: Config.surfaceRaised
				visible: close.visibleNow
				z: 1
			}

			IconButton {
				id: close

				anchors.top: parent.top
				anchors.right: parent.right
				name: "close"
				glyph: Config.iconClose
				box: Math.min(Config.appChipHeight, root.cardWidth, root.cardHeight)
				size: Math.min(Config.iconSize, close.box)
				reveal: true
				shown: hover.hovered
				onClicked: root.dismiss()
				z: 2
			}

			MouseArea {
				id: area

				anchors.fill: parent
				acceptedButtons: Qt.LeftButton
				cursorShape: Qt.PointingHandCursor

				property point pressAt
				property real hotX: 0
				property real hotY: 0
				property bool swiping: false
				property bool draggingOut: false
				property bool dragStarted: false

				Drag.active: area.draggingOut
				Drag.dragType: Drag.Automatic
				Drag.source: card
				Drag.hotSpot: Qt.point(area.hotX, area.hotY)
				Drag.mimeData: root.path === "" ? ({}) : ({ "text/uri-list": [String(Qt.resolvedUrl(root.path))] })
				Drag.supportedActions: Qt.CopyAction

				Drag.onDragFinished: {
					area.draggingOut = false;
					root.dragX = 0;
					root.dragY = 0;
				}

				onPressed: function (mouse) {
					area.pressAt = area.mapToItem(root.contentItem, mouse.x, mouse.y);
					area.hotX = mouse.x;
					area.hotY = mouse.y;
					area.swiping = false;
					area.draggingOut = false;
					area.dragStarted = false;
					root.dragX = 0;
					root.dragY = 0;
				}

				onPositionChanged: function (mouse) {
					if (!area.pressed || area.dragStarted)
						return;

					const at = area.mapToItem(root.contentItem, mouse.x, mouse.y);
					const dx = at.x - area.pressAt.x;
					const dy = at.y - area.pressAt.y;

					if (!area.swiping && Math.max(Math.abs(dx), Math.abs(dy)) >= Config.appChipHeight) {
						if (dx * root.edgeX + dy * root.edgeY >= 0) {
							area.swiping = true;
						} else {
							area.draggingOut = true;
							area.dragStarted = true;
							return;
						}
					}

					if (area.swiping) {
						root.dragX = root.edgeX > 0 ? Math.max(0, dx) : Math.min(0, dx);
						root.dragY = root.edgeY > 0 ? Math.max(0, dy) : Math.min(0, dy);
					}
				}

				onReleased: {
					const swipe = area.swiping;
					const dragged = area.dragStarted;

					area.swiping = false;
					area.draggingOut = false;
					root.dragX = 0;
					root.dragY = 0;

					if (swipe)
						root.dismiss();
					else if (!dragged)
						root.activate();
				}

				onCanceled: {
					area.swiping = false;
					area.draggingOut = false;
					root.dragX = 0;
					root.dragY = 0;
				}
			}
		}
	}
}

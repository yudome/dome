import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs
import qs.services

PanelWindow {
	id: root

	default property alias content: border.content

	property Item anchorItem
	property var anchorWindow
	property var borderColors: null
	property real borderWidth: Config.popupBorderWidth
	property color backgroundColor: Config.surfaceTranslucent
	property bool wantsKeyboard: false
	property bool preload: false
	property bool slideExit: false
	property bool alignRight: false
	property bool centered: false
	property bool alwaysCentered: false
	property bool centerScreen: false
	readonly property bool fullscreen: Hyprland.focusedWorkspace !== null && Hyprland.focusedWorkspace.hasFullscreen
	readonly property string side: root.alignRight ? "right" : !root.centered ? "anchor" : root.alwaysCentered ? "center" : root.fullscreen ? "float" : "anchor"
	readonly property bool centeredSide: root.centered && root.side !== "right"
	readonly property bool pinnedSide: root.alwaysCentered && root.side !== "right"
	property real contentPadding: -1
	property Component contentSource: null

	property real anchorX: 0
	property bool shown: false
	property bool beside: false

	readonly property bool shut: !root.shown && card.opacity === 0

	readonly property bool wide: root.wantsKeyboard && !root.shut
	readonly property bool atBottom: root.anchorWindow !== null && root.anchorWindow.atBottom === true
	readonly property real outerMargin: root.anchorWindow !== null ? root.anchorWindow.outerMargin : Config.gapsOut
	readonly property real wantedX: root.outerMargin + root.anchorX + (root.anchorItem ? root.anchorItem.width : 0) / 2 - root.cardWidth / 2
	readonly property var besidePoint: root.beside && root.anchorItem ? root.anchorItem.mapToItem(null, 0, 0) : null
	readonly property real besideX: root.besidePoint ? root.besidePoint.x + root.anchorItem.width + Config.gapsIn + border.inset : 0
	readonly property bool besideLeft: root.besidePoint !== null && root.besideX + root.cardWidth > root.screenWidth - root.outerMargin
	readonly property real limitX: (root.anchorWindow ? root.anchorWindow.width : 0) + root.outerMargin - root.cardWidth - Config.tooltipGapRight
	readonly property real hang: Config.tooltipHang
	readonly property real screenWidth: root.screen ? root.screen.width : root.cardWidth
	readonly property real screenHeight: root.screen ? root.screen.height : root.cardHeight
	readonly property real barReserve: root.outerMargin + (root.anchorWindow ? root.anchorWindow.implicitHeight : 0)

	screen: root.anchorWindow ? root.anchorWindow.screen : null

	readonly property real scale: border.scale
	readonly property real cardWidth: Math.round((border.contentWidth + 2 * border.inset) * root.scale) / root.scale
	readonly property real cardHeight: Math.round((border.contentHeight + 2 * border.inset) * root.scale) / root.scale
	readonly property real restX: root.screenWidth - root.cardWidth
	readonly property real restY: root.screenHeight - root.cardHeight
	readonly property bool posLeft: Config.popupPos.indexOf("left") >= 0
	readonly property bool posRight: Config.popupPos.indexOf("right") >= 0
	readonly property bool posBottom: Config.popupPos.indexOf("bottom") >= 0
	readonly property bool slideBelow: Config.popupY >= 0 ? Config.popupY > root.restY / 2 : root.posBottom
	readonly property real floatX: Config.popupX >= 0
		? Calc.clamp(Config.popupX, 0, root.restX)
		: root.posRight ? root.restX - Config.gapsOut
			: root.posLeft ? Config.gapsOut
				: root.restX / 2
	readonly property real floatY: Config.popupY >= 0
		? Calc.clamp(Config.popupY, 0, root.restY)
		: root.posBottom ? root.restY - Config.gapsOut
			: Config.gapsOut
	readonly property real cardX: root.beside
		? (root.besidePoint === null ? 0 : root.besideLeft ? Math.round(root.besidePoint.x - root.cardWidth - Config.gapsIn) : Math.round(root.besideX))
		: root.side === "right"
		? Math.round((root.screenWidth - root.cardWidth - root.outerMargin - Config.tooltipGapRight) * root.scale) / root.scale
		: Math.round((root.centerScreen || root.side === "center" ? (root.screenWidth - root.cardWidth) / 2
			: root.side === "float" ? root.floatX
				: Calc.clamp(root.wantedX + Config.tooltipOffsetX, root.outerMargin + Config.tooltipGap, root.limitX)) * root.scale) / root.scale
	readonly property real cardY: root.beside
		? (root.besidePoint === null ? 0 : Calc.clamp(Math.round(root.besidePoint.y - border.inset), root.outerMargin, Math.max(root.outerMargin, root.screenHeight - root.cardHeight - root.outerMargin)))
		: root.centerScreen
		? Math.round((root.screenHeight - root.cardHeight) / 2)
		: root.fullscreen
			? Math.round(root.floatY)
			: root.atBottom
				? Math.round(root.screenHeight - root.barReserve - root.hang - root.cardHeight)
				: Math.round(root.barReserve + root.hang)
	readonly property real slideX: root.screenWidth

	visible: root.shown || (root.slideExit ? card.sliding : card.opacity > 0)

	anchors.top: !root.atBottom
	anchors.bottom: root.atBottom
	anchors.left: true

	exclusiveZone: -1

	margins.top: root.shut && !root.atBottom ? root.screenHeight : 0
	margins.bottom: root.shut && root.atBottom ? root.screenHeight : 0
	margins.left: 0

	implicitWidth: root.screenWidth
	implicitHeight: root.screenHeight

	color: "transparent"

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "tooltip"
	WlrLayershell.keyboardFocus: root.wantsKeyboard && root.shown ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

	Connections {
		target: Hyprland

		function onRawEvent(event) {
			if (event.name === "fullscreen")
				Hyprland.refreshWorkspaces();
		}
	}

	Region {
		id: cardRegion

		item: card
	}

	mask: root.wantsKeyboard ? null : cardRegion

	function refreshAnchor() {
		if (root.anchorItem === null || root.anchorWindow === null)
			return;

		root.anchorX = root.anchorItem.mapToItem(root.anchorWindow.contentItem, 0, 0).x;
	}

	function open() {
		const fresh = root.slideExit && !root.shown && !root.pinnedSide;

		root.refreshAnchor();
		root.shown = true;

		if (fresh) {
			if (!slideAnim.running)
				card.slideOffset = root.slideX - root.cardX;

			slideAnim.from = card.slideOffset;
			slideAnim.to = 0;
			slideAnim.restart();
		} else {
			slideAnim.stop();
			card.slideOffset = 0;
		}

		Qt.callLater(function () {
			for (let i = 0; i < border.content.length; i++) {
				const entry = border.content[i];
				const target = entry && entry.item ? entry.item : entry;

				if (target && typeof target.forceActiveFocus === "function") {
					target.forceActiveFocus();
					return;
				}
			}

			border.forceActiveFocus();
		});
	}

	function close() {
		const slide = root.slideExit && root.shown && !root.pinnedSide;
		const from = card.slideOffset;
		const to = root.slideX - root.cardX;

		// The slide starts before the popup is marked closed, otherwise the
		// card is hidden for a frame and the toast flashes on its way out.
		if (slide) {
			slideAnim.from = from;
			slideAnim.to = to;
			slideAnim.restart();
		}

		root.shown = false;
	}

	function toggle() {
		if (root.shown)
			root.close();
		else
			root.open();
	}

	function insideCard(x, y) {
		return x >= root.cardLeft && x <= root.cardLeft + root.cardWidth && y >= root.cardTop && y <= root.cardTop + root.cardHeight;
	}

	function forwarded(x, y) {
		const bar = root.anchorWindow;

		if (bar && typeof bar.clickAt === "function")
			bar.clickAt(x, y);
		else
			root.close();
	}

	readonly property real cardLeft: root.cardX
	readonly property real cardTop: root.cardY

	onAnchorItemChanged: root.refreshAnchor()
	onAnchorWindowChanged: root.refreshAnchor()


	MouseArea {
		id: backdrop

		anchors.fill: parent
		visible: root.wide
		acceptedButtons: Qt.AllButtons

		onPressed: function (mouse) {
			if (mouse.button !== Qt.LeftButton)
				return;

			if (root.insideCard(mouse.x, mouse.y))
				return;

			root.forwarded(mouse.x, mouse.y);
		}
	}

	Item {
		id: card

		property real slideOffset: 0
		readonly property bool sliding: slideAnim.running

		x: root.cardLeft + card.slideOffset
		y: root.fullscreen && root.centeredSide && !root.shown ? (root.slideBelow ? root.screenHeight : -root.cardHeight) : root.cardTop
		width: root.cardWidth
		height: root.cardHeight
		opacity: root.shown || (root.slideExit && sliding) ? 1 : 0

		Behavior on y {
			enabled: root.fullscreen && root.centered

			NumberAnimation { duration: Config.popupFadeMs; easing.type: Easing.InOutCubic }
		}

		Fade on opacity {}

		HyprBorder {
			id: border

			focus: true
			anchors.fill: parent
			padding: root.contentPadding >= 0 ? root.contentPadding : Config.gapsIn
			backgroundColor: root.backgroundColor
			borderColors: root.borderColors
			borderWidth: root.borderWidth
			borderOpacity: 1
			shadowTopReach: root.fullscreen || root.centerScreen || root.atBottom ? -1 : Math.max(root.hang, 0)
			shadowBottomReach: !root.fullscreen && !root.centerScreen && root.atBottom ? Math.max(root.hang, 0) : -1

			Keys.onPressed: function (event) {
				if (!Input.cancel(event))
					return;

				root.close();
				event.accepted = true;
			}

			Loader {
				sourceComponent: root.contentSource
				active: root.contentSource !== null && (root.preload || root.shown || card.opacity > 0)
			}
		}

		NumberAnimation {
			id: slideAnim

			target: card
			property: "slideOffset"
			from: 0
			to: root.slideX - root.cardX
			duration: Config.popupSlideMs
			easing.type: Easing.InOutCubic
		}
	}
}

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs
import qs.services
import qs.surfacekit
import qs.ui

PanelWindow {
	id: root

	required property Store store

	property var bar: null
	property bool toggled: false
	property bool closed: false
	property bool shown: false
	property bool typeOpen: false
	property bool memoryOpen: false
	property bool typingHold: false
	property bool hoverHold: false
	property real offsetX: 0
	property real offsetY: 0

	readonly property bool configured: root.bar !== null && root.screen !== null
	readonly property bool active: store.running || store.listening
	readonly property var ownBubble: store.bubbleFor(0)
	readonly property var pending: store.confirm
	readonly property bool hasConfirm: root.pending !== null
	readonly property bool typing: root.typeOpen || root.typingHold || input.text.length > 0
	readonly property bool idle: !store.listening && !root.typing && !store.thinking
	readonly property bool hovered: drag.containsMouse || cardHover.hovered || hitHover.hovered || tools.hovered
	readonly property bool toolsRevealed: store.hasActiveTool || root.typeOpen || root.memoryOpen || root.hovered || root.hoverHold
	readonly property bool wanted: root.configured && (root.toggled || root.hasConfirm || root.ownBubble !== null || store.hasActiveTool || root.typeOpen || root.memoryOpen || store.thinking || (root.active && !root.closed))
	readonly property bool fullscreen: Hyprland.focusedWorkspace !== null && Hyprland.focusedWorkspace.hasFullscreen

	readonly property var hyprBorder: Config.hyprBorder || ({})
	readonly property real stripWidth: root.hyprBorder.strip ? Number(root.hyprBorder.strip.width || 0) : 0
	readonly property real borderThemeWidth: root.hyprBorder.width == null ? Config.borderFallbackWidth : Number(root.hyprBorder.width)
	readonly property real borderInset: root.stripWidth + root.borderThemeWidth + Config.gapsIn
	readonly property real pillsRowWidth: Config.lupaPillCount * Config.lupaPillWidth + (Config.lupaPillCount - 1) * Config.lupaPillGap
	readonly property real contentWidth: pills.width
	readonly property real contentHeight: pills.height
	readonly property real cardWidth: root.contentWidth + Config.lupaBoxPadding * 2 + root.borderInset * 2
	readonly property real cardHeight: root.contentHeight + Config.lupaBoxPadding * 2 + root.borderInset * 2
	readonly property real baseX: root.screen ? Math.round((root.screen.width - root.cardWidth) / 2) : 0
	readonly property real baseY: root.screen ? (root.fullscreen ? Config.gapsOut : (root.bar ? root.bar.outerMargin + root.bar.implicitHeight : 0) + Config.tooltipHang) : 0
	readonly property real boxX: root.baseX + root.offsetX
	readonly property real boxY: root.baseY + root.offsetY
	readonly property real boxWidth: root.cardWidth
	readonly property real boxHeight: root.cardHeight
	readonly property real toolSurfaceSize: root.cardHeight

	readonly property var sideTools: {
		const list = [];
		const appTools = store.tools || [];

		for (let i = 0; i < appTools.length; i++) {
			const tool = appTools[i];

			if (!tool)
				continue;

			list.push({
				id: String(tool.id),
				label: tool.label !== undefined && tool.label !== "" ? String(tool.label) : String(tool.id),
				icon: tool.icon !== undefined ? String(tool.icon) : "",
				active: tool.active === true,
				local: false
			});
		}

		list.push({
			id: "type",
			label: Config.lupaTypeLabel,
			icon: "type",
			active: root.typeOpen,
			local: true
		});

		list.push({
			id: "memory",
			label: Config.lupaMemoryLabel,
			icon: "memory",
			active: root.memoryOpen,
			local: true
		});

		return list;
	}
	readonly property int leftToolCount: Math.ceil(root.sideTools.length / 2)
	readonly property var leftTools: root.sideTools.slice(0, root.leftToolCount)
	readonly property var rightTools: root.sideTools.slice(root.leftToolCount)
	readonly property real leftToolsWidth: root.leftTools.length > 0 ? root.leftTools.length * root.toolSurfaceSize + (root.leftTools.length - 1) * Config.lupaToolSideGap : 0
	readonly property real rightToolsWidth: root.rightTools.length > 0 ? root.rightTools.length * root.toolSurfaceSize + (root.rightTools.length - 1) * Config.lupaToolSideGap : 0
	readonly property real barBlock: root.fullscreen ? 0 : (root.bar ? root.bar.outerMargin + root.bar.implicitHeight : 0)
	readonly property real hitLeft: Math.min(root.boxX - Config.lupaToolProximity, root.boxX - Config.lupaToolGap - root.leftToolsWidth)
	readonly property real hitRight: Math.max(root.boxX + root.cardWidth + Config.lupaToolProximity, root.boxX + root.cardWidth + Config.lupaToolGap + root.rightToolsWidth)
	readonly property real hitTop: Math.max(0, root.boxY - Math.min(Config.lupaToolProximity, Math.max(0, root.boxY - root.barBlock)))
	readonly property real hitBottom: root.boxY + root.cardHeight + Config.lupaToolProximity

	screen: root.bar ? root.bar.screen : null

	anchors {
		top: true
		left: true
		bottom: true
		right: true
	}

	implicitWidth: root.screen ? root.screen.width : 1
	implicitHeight: root.screen ? root.screen.height : 1
	exclusiveZone: -1
	color: "transparent"
	visible: root.configured && (root.shown || card.opacity > 0)

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "lupa-box"
	WlrLayershell.keyboardFocus: !root.shown ? WlrKeyboardFocus.None : root.pending !== null ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand
	WlrLayershell.focusable: true

	mask: root.shown ? boxRegion : emptyRegion

	Region {
		id: emptyRegion

		width: 0
		height: 0
	}

	Region {
		id: boxRegion

		x: root.hitLeft
		y: root.hitTop
		width: Math.max(0, root.hitRight - root.hitLeft)
		height: Math.max(0, root.hitBottom - root.hitTop)

		Region {
			x: root.typeOpen ? typePill.x : 0
			y: root.typeOpen ? typePill.y : 0
			width: root.typeOpen ? typePill.width : 0
			height: root.typeOpen ? typePill.height : 0
		}

		Region {
			x: root.memoryOpen ? memorySurface.x : 0
			y: root.memoryOpen ? memorySurface.y : 0
			width: root.memoryOpen ? memorySurface.width : 0
			height: root.memoryOpen ? memorySurface.height : 0
		}
	}

	onWantedChanged: root.syncWanted()
	onHoveredChanged: {
		if (root.hovered) {
			root.hoverHold = true;
			hoverTimer.stop();
			return;
		}

		hoverTimer.restart();
	}
	onTypeOpenChanged: {
		if (root.typeOpen) {
			typePill.clear();
			Qt.callLater(function () {
				if (root.typeOpen)
					typePill.focusInput();
			});
		}
	}

	onShownChanged: {
		if (!root.shown) {
			root.hoverHold = false;
			root.typeOpen = false;
			root.memoryOpen = false;
			root.typingHold = false;
			hoverTimer.stop();
			typingTimer.stop();
			typePill.clear();
			input.focus = false;
			return;
		}

		root.grabFocus();
	}

	Timer {
		id: hoverTimer

		interval: Config.lupaToolHideDelayMs
		onTriggered: root.hoverHold = false
	}

	Timer {
		id: typingTimer

		interval: Config.lupaTypingIdleMs
		onTriggered: root.typingHold = false
	}

	Component.onCompleted: root.syncWanted()

	function grabFocus() {
		input.forceActiveFocus();
		Qt.callLater(function () {
			if (root.shown)
				input.forceActiveFocus();
		});
	}

	function syncWanted() {
		if (root.wanted) {
			if (!root.shown) {
				root.offsetX = 0;
				root.offsetY = 0;
				root.shown = true;
			}

			return;
		}

		if (root.shown)
			root.shown = false;

		root.typeOpen = false;
		root.memoryOpen = false;
		typePill.clear();
		input.focus = false;
		input.text = "";
	}

	function toggle() {
		if (root.shown) {
			root.closeBox();
			return;
		}

		root.closed = false;
		root.toggled = true;
		root.syncWanted();
	}

	function closeBox() {
		if (store.listening)
			store.listen(false);

		input.text = "";
		input.focus = false;
		root.typeOpen = false;
		root.memoryOpen = false;
		typePill.clear();
		root.closed = true;
		root.toggled = false;
		root.syncWanted();
	}

	function submit() {
		const text = input.text.trim();

		if (text !== "")
			store.send(text);

		input.text = "";
	}

	function openType() {
		if (root.typeOpen) {
			typePill.focusInput();
			return;
		}

		root.memoryOpen = false;
		root.typeOpen = true;
	}

	function closeType() {
		if (!root.typeOpen)
			return;

		root.typeOpen = false;
		typePill.clear();
		root.grabFocus();
	}

	function toggleType() {
		if (root.typeOpen) {
			root.closeType();
			return;
		}

		root.openType();
	}

	function submitType() {
		const text = typePill.typedText.trim();

		if (text !== "")
			store.send(text);

		root.closeType();
	}

	function openMemory() {
		if (root.memoryOpen)
			return;

		root.typeOpen = false;
		typePill.clear();
		root.memoryOpen = true;
	}

	function closeMemory() {
		if (!root.memoryOpen)
			return;

		root.memoryOpen = false;
		root.grabFocus();
	}

	function toggleMemory() {
		if (root.memoryOpen) {
			root.closeMemory();
			return;
		}

		root.openMemory();
	}

	function holdTyping() {
		root.typingHold = true;
		typingTimer.restart();
	}

	function triggerTool(tool) {
		if (!tool)
			return;

		if (tool.local === true) {
			if (tool.id === "memory")
				root.toggleMemory();
			else
				root.toggleType();
			return;
		}

		store.tool(tool.id, !(tool.active === true));
	}

	function handleKey(event) {
		if (root.typeOpen) {
			if (event.key === Qt.Key_Escape) {
				root.closeType();
				event.accepted = true;
				return;
			}

			if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
				root.submitType();
				event.accepted = true;
			}

			return;
		}

		if (root.pending) {
			if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
				store.confirmAction(root.pending.id, true);
				event.accepted = true;
				return;
			}

			if (event.key === Qt.Key_Escape) {
				store.confirmAction(root.pending.id, false);
				event.accepted = true;
				return;
			}
		}

		if (root.memoryOpen && event.key === Qt.Key_Escape) {
			if (memorySurface.confirmAll)
				memorySurface.confirmAll = false;
			else
				root.closeMemory();

			event.accepted = true;
			return;
		}

		if (event.key === Qt.Key_Escape) {
			root.closeBox();
			event.accepted = true;
			return;
		}

		if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
			root.submit();
			event.accepted = true;
			return;
		}

		if (event.key === Qt.Key_Shift || event.key === Qt.Key_Control || event.key === Qt.Key_Alt || event.key === Qt.Key_Meta)
			return;

		root.holdTyping();
		pills.kick(event.key);
	}

	function clampX(value) {
		const width = root.screen ? root.screen.width : 0;
		const min = -root.baseX;
		const max = Math.max(min, width - root.cardWidth - root.baseX);
		return Math.min(Math.max(value, min), max);
	}

	function clampY(value) {
		const height = root.screen ? root.screen.height : 0;
		const min = -root.baseY;
		const max = Math.max(min, height - root.cardHeight - root.baseY);
		return Math.min(Math.max(value, min), max);
	}

	function computeTypeLayout() {
		const width = root.screen ? root.screen.width : 0;
		const height = root.screen ? root.screen.height : 0;
		const margin = Config.lupaBubbleEdge;
		const gap = Config.lupaBubbleGap;
		const itemWidth = typePill.width;
		const itemHeight = typePill.height;
		const maxX = Math.max(margin, width - margin - itemWidth);
		const maxY = Math.max(margin, height - margin - itemHeight);
		const clampX = (value) => Math.min(Math.max(value, margin), maxX);
		const clampY = (value) => Math.min(Math.max(value, margin), maxY);
		const right = root.boxX + root.cardWidth + gap;
		const left = root.boxX - gap - itemWidth;
		let x = right;
		let y = root.boxY + (root.cardHeight - itemHeight) / 2;

		if (right > width - margin) {
			if (left >= margin) {
				x = left;
			} else {
				x = root.boxX + (root.cardWidth - itemWidth) / 2;
				const below = root.boxY + root.cardHeight + gap;
				const above = root.boxY - gap - itemHeight;
				y = below <= height - margin ? below : above;
			}
		}

		return { x: clampX(x), y: clampY(y) };
	}

	readonly property var typeGeometry: root.computeTypeLayout()

	function computeMemoryLayout() {
		const width = root.screen ? root.screen.width : 0;
		const height = root.screen ? root.screen.height : 0;
		const margin = Config.lupaBubbleEdge;
		const gap = Config.lupaBubbleGap;
		const itemWidth = memorySurface.width;
		const itemHeight = memorySurface.height;
		const maxX = Math.max(margin, width - margin - itemWidth);
		const maxY = Math.max(margin, height - margin - itemHeight);
		const clampX = (value) => Math.min(Math.max(value, margin), maxX);
		const clampY = (value) => Math.min(Math.max(value, margin), maxY);
		const centered = root.boxX + (root.cardWidth - itemWidth) / 2;
		const below = root.boxY + root.cardHeight + gap;
		const above = root.boxY - gap - itemHeight;
		let y = below;

		if (below + itemHeight > height - margin)
			y = above >= margin ? above : clampY(below);

		return { x: clampX(centered), y: clampY(y) };
	}

	readonly property var memoryGeometry: root.computeMemoryLayout()

	function overlayPress(globalX, globalY) {
		if (!root.shown)
			return false;

		const localX = globalX - (root.screen ? root.screen.x : 0);
		const localY = globalY - (root.screen ? root.screen.y : 0);

		if (root.toolsRevealed && tools.clickAt(localX, localY))
			return true;

		const at = card.mapToItem(null, 0, 0);

		if (localX >= at.x && localX <= at.x + card.width && localY >= at.y && localY <= at.y + card.height)
			return true;

		if (root.typeOpen && localX >= typePill.x && localX <= typePill.x + typePill.width && localY >= typePill.y && localY <= typePill.y + typePill.height)
			return true;

		if (root.memoryOpen && localX >= memorySurface.x && localX <= memorySurface.x + memorySurface.width && localY >= memorySurface.y && localY <= memorySurface.y + memorySurface.height)
			return true;

		return false;
	}

	Connections {
		target: store

		function onConfirmChanged() {
			if (store.confirm !== null) {
				root.closed = false;
				root.typeOpen = false;
				typePill.clear();
				root.grabFocus();
			}
		}

		function onListeningChanged() {
			if (store.listening)
				root.closed = false;
		}
	}

	Item {
		id: hitArea

		x: root.hitLeft
		y: root.hitTop
		width: Math.max(0, root.hitRight - root.hitLeft)
		height: Math.max(0, root.hitBottom - root.hitTop)

		HoverHandler {
			id: hitHover
		}
	}

	Item {
		id: card

		x: root.boxX
		y: root.boxY
		width: root.cardWidth
		height: root.cardHeight
		opacity: root.shown ? 1 : 0

		Fade on opacity {
		}

		HoverHandler {
			id: cardHover
		}

		MouseArea {
			id: drag

			x: 0
			y: 0
			z: 100
			width: parent.width
			height: parent.height
			acceptedButtons: Qt.LeftButton
			hoverEnabled: true
			preventStealing: true

			property real pressX: 0
			property real pressY: 0
			property real startX: 0
			property real startY: 0

			onPressed: function (mouse) {
				drag.pressX = card.x + mouse.x;
				drag.pressY = card.y + mouse.y;
				drag.startX = root.offsetX;
				drag.startY = root.offsetY;

				if (root.typeOpen)
					typePill.focusInput();
				else
					root.grabFocus();
			}

			onPositionChanged: function (mouse) {
				if (!drag.pressed)
					return;

				root.offsetX = root.clampX(drag.startX + card.x + mouse.x - drag.pressX);
				root.offsetY = root.clampY(drag.startY + card.y + mouse.y - drag.pressY);
			}
		}

		HyprBorder {
			id: border

			anchors.fill: parent
			padding: Config.gapsIn
			borderWidth: -1
			backgroundColor: Config.surfaceTranslucent
			shadowEnabled: true
			shadowTopReach: root.fullscreen ? -1 : Math.max(Config.tooltipHang, 0)
			shadowBottomReach: -1

			FocusScope {
				id: box

				focus: true
				width: panel.implicitWidth
				height: panel.implicitHeight

				TextInput {
					id: input

					width: 1
					height: 1
					opacity: 0
					clip: true
					color: "transparent"
					selectionColor: "transparent"
					selectedTextColor: "transparent"
					font.family: Config.fontFamily
					font.pixelSize: Config.fontSize
					selectByMouse: false
					focus: true
					activeFocusOnPress: false
					Keys.priority: Keys.BeforeItem
					Keys.onPressed: function (event) { root.handleKey(event); }
				}

				PanelPage {
					id: panel

					anchors.fill: parent
					padding: Config.lupaBoxPadding
					focus: false
					contentWidth: root.contentWidth
					contentHeight: root.contentHeight

					LupaPills {
						id: pills

						x: Math.round((root.contentWidth - pills.width) / 2)
						levels: store.levels
						thinking: store.thinking
						idle: root.idle
					}
				}
			}
		}
	}

	LupaTools {
		id: tools

		anchors.fill: parent
		z: 150
		leftTools: root.leftTools
		rightTools: root.rightTools
		boxX: root.boxX
		boxY: root.boxY
		boxWidth: root.cardWidth
		boxHeight: root.cardHeight
		buttonSize: root.toolSurfaceSize
		revealed: root.toolsRevealed

		onTriggered: function (tool) { root.triggerTool(tool); }
	}

	LupaMemory {
		id: memorySurface

		visible: root.memoryOpen
		z: 190
		x: root.memoryGeometry.x
		y: root.memoryGeometry.y
		memory: store.memory

		onForgetRequested: function (id) { store.memoryForget(id); }
		onForgetAllRequested: store.memoryForgetAll()
		onLearningToggled: function (on) {
			if (on)
				store.memoryResume();
			else
				store.memoryPause();
		}
		onExportRequested: store.memoryExport()
	}

	TextPill {
		id: typePill

		visible: root.typeOpen
		z: 200
		x: root.typeGeometry.x
		y: root.typeGeometry.y
		editable: true
		size: "regular"
		maxWidth: Config.textPillMaxWidth
		minWidth: Config.lupaTypeWidth
		placeholder: Config.lupaTypePrompt
		shadow: true

		onAccepted: root.submitType()
		onCanceled: root.closeType()
	}
}

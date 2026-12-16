import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs
import qs.services
import qs.ui
import qs.surfacekit

PanelWindow {
	id: root

	property real barEdge: 0
	property var notification: null
	property bool retracting: false

	readonly property var focusedScreen: {
		const monitor = Hyprland.focusedMonitor;
		const screens = Quickshell.screens;

		if (!monitor)
			return screens.length > 0 ? screens[0] : null;

		for (let i = 0; i < screens.length; i++)
			if (screens[i].name === monitor.name)
				return screens[i];

		return screens.length > 0 ? screens[0] : null;
	}
	readonly property string harness: root.notification && root.notification.appName ? String(root.notification.appName) : ""
	readonly property bool knownHarness: root.harness === "opencode" || root.harness === "claude" || root.harness === "codex"
	readonly property string harnessIcon: root.knownHarness ? "file://" + Quickshell.shellDir + "/assets/providers/" + root.harness + ".svg" : ""
	readonly property string agentName: root.harness === "claude" ? "Claude" : root.harness === "opencode" ? "OpenCode" : root.harness === "codex" ? "Codex" : root.harness
	readonly property string machine: root.notification ? (root.notification.body || "") : ""
	readonly property real barMargin: Config.barFloating ? Config.gapsOut : 0
	readonly property bool shown: root.notification !== null || drip.progress > 0
	readonly property real padX: Config.notifyPadding + Config.gapsOut
	readonly property real maxContentWidth: Math.max(Config.liquidIconBox, Config.notifyWidth - root.padX * 2)
	readonly property real textWidth: Math.max(Math.ceil(agentMetrics.advanceWidth), Math.ceil(machineMetrics.advanceWidth))
	readonly property real contentWidth: Math.min(root.maxContentWidth, Math.max(Config.liquidIconBox, root.textWidth))

	screen: root.focusedScreen

	anchors.top: true
	anchors.left: true

	implicitWidth: root.screen ? root.screen.width : 1
	implicitHeight: root.screen ? root.screen.height : 1

	exclusiveZone: -1
	color: "transparent"
	visible: root.shown

	WlrLayershell.layer: WlrLayer.Overlay
	WlrLayershell.namespace: "vm-notice"
	WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

	mask: blobRegion

	TextMetrics {
		id: agentMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.fontSize
		text: root.agentName
	}

	TextMetrics {
		id: machineMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.appCaptionSize
		text: root.machine
	}

	Region {
		id: blobRegion

		item: drip.maskItem
	}

	Connections {
		target: Notifications

		function onArrived(notification) {
			root.receive(notification);
		}
	}

	Item {
		id: panel

		anchors.top: parent.top
		anchors.right: parent.right
		anchors.topMargin: root.barEdge
		anchors.rightMargin: root.barMargin
		width: Config.liquidSlope + root.contentWidth + root.padX * 2
		height: content.implicitHeight + Config.gapsIn * 2

		LiquidEdge {
			id: drip

			anchors.fill: parent
			fill: Config.surfaceTranslucent

			Column {
				id: content

				x: drip.body.x + (drip.body.width - width) / 2
				y: Config.gapsIn
				width: root.contentWidth
				spacing: Config.gapsIn

				Rectangle {
					x: (parent.width - width) / 2
					width: Config.liquidIconBox
					height: Config.liquidIconBox
					radius: Config.liquidRadius
					color: Config.surfaceRaised

					Icon {
						anchors.centerIn: parent
						size: Config.liquidIconBox - Config.gapsIn * 2
						name: "agent"
						source: root.harnessIcon
						ink: Config.foreground
					}
				}

				Label {
					width: content.width
					role: "body"
					horizontalAlignment: Text.AlignHCenter
					text: root.agentName
				}

				Label {
					width: content.width
					role: "caption"
					horizontalAlignment: Text.AlignHCenter
					ink: Config.muted
					text: root.machine
				}
			}
		}

		MouseArea {
			anchors.fill: parent
			enabled: !root.retracting && root.notification !== null && drip.progress > 0
			cursorShape: Qt.PointingHandCursor
			onClicked: root.retract(true)
		}
	}

	NumberAnimation {
		id: showAnimation

		target: drip
		property: "progress"
		to: 1
		duration: Config.liquidInMs
		easing.type: Easing.OutCubic
	}

	NumberAnimation {
		id: hideAnimation

		target: drip
		property: "progress"
		to: 0
		duration: Config.liquidOutMs
		easing.type: Easing.InCubic

		onFinished: {
			if (!root.retracting)
				return;

			root.retracting = false;
			root.notification = null;
		}
	}

	Timer {
		id: expiry

		onTriggered: root.retract(false)
	}

	function receive(notification) {
		if (!notification || notification.kind !== "vm")
			return;

		root.retracting = false;
		hideAnimation.stop();
		root.notification = notification;

		if (drip.progress < 1)
			showAnimation.restart();

		const timeout = Notifications.timeoutOf(notification);

		if (timeout > 0) {
			expiry.interval = timeout;
			expiry.restart();
		} else {
			expiry.stop();
		}
	}

	function retract(dismiss) {
		if (root.retracting)
			return;

		expiry.stop();
		showAnimation.stop();

		if (dismiss && root.notification)
			Notifications.dismiss(root.notification);

		root.retracting = true;
		hideAnimation.restart();
	}
}

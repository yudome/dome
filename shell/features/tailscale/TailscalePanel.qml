import QtQuick
import qs
import qs.services
import qs.surfacekit
import qs.ui

PanelPage {
	id: root

	property string copied: ""
	property bool ipsShown: false

	readonly property string tailState: Tailscale.state
	readonly property bool switchedOn: root.tailState === "running" || root.tailState === "starting"
	readonly property string stateText: root.tailState === "running" ? "Connected"
		: root.tailState === "starting" ? "Starting"
			: root.tailState === "needsLogin" ? "Needs login"
				: root.tailState === "stopped" ? "Stopped"
					: "Off"
	readonly property var user: Tailscale.user
	readonly property var peers: Tailscale.peers
	readonly property bool known: (root.user.name || "") !== ""
		|| (root.user.login || "") !== ""
		|| (root.user.avatar || "") !== ""
	readonly property string identity: root.user.login || Tailscale.tailnet

	contentWidth: Config.tailscalePanelWidth

	Timer {
		id: copiedTimer

		interval: Config.confirmMs

		onTriggered: root.copied = ""
	}

	onVisibleChanged: {
		if (root.visible)
			return;

		root.copied = "";
		copiedTimer.stop();
	}

	function copy(ip) {
		const value = String(ip || "");

		if (value === "")
			return;

		Tailscale.copy(value);
		root.copied = value;
		copiedTimer.restart();
	}

	function masked(value) {
		if (root.ipsShown)
			return value || "";

		return "\u2022".repeat(String(value || "").length);
	}

	Keys.onPressed: function (event) {
		Input.act(event, {
			escape: () => root.closeRequested()
		});
	}

	Column {
		id: panelColumn

		width: root.contentWidth
		spacing: 6

		PanelHeader {
			title: "Tailscale"
			value: Tailscale.tailnet
			valueInk: Config.muted
		}

		Item {
			id: identity

			width: panelColumn.width
			height: root.known ? Math.max(avatar.height, names.height) : 0
			visible: root.known

			Avatar {
				id: avatar

				anchors.left: parent.left
				anchors.verticalCenter: parent.verticalCenter
				size: Config.tailscaleAvatar
				background: Config.surfaceRaised
				source: root.user.avatar || ""
				fallback: Config.iconUser
				ink: Config.foreground
			}

			Column {
				id: names

				anchors.left: avatar.right
				anchors.leftMargin: Config.spacing
				anchors.right: parent.right
				anchors.verticalCenter: parent.verticalCenter
				spacing: 2

				Label {
					width: parent.width
					visible: text !== ""
					elide: Text.ElideRight
					text: root.user.name || ""
				}

				Label {
					width: parent.width
					visible: text !== ""
					role: "caption"
					elide: Text.ElideRight
					text: root.identity
				}
			}
		}

		PanelRow {
			width: panelColumn.width
			hoverable: false
			title: root.stateText

			Switch {
				checked: root.switchedOn
				label: "Tailscale"

				onToggled: function (on) {
					if (on)
						Tailscale.up();
					else
						Tailscale.down();
				}
			}
		}

		Hint {
			shown: Tailscale.error === "operator"
			text: Config.tailscaleOperatorHint
			maxWidth: panelColumn.width
		}

		Hint {
			shown: root.tailState === "needsLogin"
			text: Config.tailscaleLoginHint
			maxWidth: panelColumn.width
		}

		PanelBand {
			width: panelColumn.width
			bleed: root.padding + Config.gapsIn
			visible: root.peers.length > 0
			title: "Peers"

			RevealToggle {
				anchors.right: parent.right
				anchors.rightMargin: Config.gapsIn
				anchors.verticalCenter: parent.verticalCenter
				box: parent.height
				shown: root.ipsShown
				actionShow: "Show IP addresses"
				actionHide: "Hide IP addresses"
				onToggle: root.ipsShown = !root.ipsShown
			}
		}

		Repeater {
			model: root.peers

			delegate: PanelRow {
				id: peer

				required property var modelData

				readonly property bool own: peer.modelData.self === true
				readonly property string label: peer.modelData.name || peer.modelData.ip

				width: panelColumn.width
				dim: peer.modelData.online !== true
				Accessible.name: peer.label + (peer.own ? " this device" : "") + " " + (peer.modelData.online === true ? "online" : "offline") + (root.copied === peer.modelData.ip ? " copied" : "")

				onActivated: root.copy(peer.modelData.ip)

				leading: Component {
					Rectangle {
						width: Config.stepBarDot * 2
						height: width
						radius: width / 2
						color: peer.modelData.online === true ? Config.tailscaleOnline : Config.dim
					}
				}

				body: Item {
					anchors.left: parent.left
					anchors.right: parent.right
					anchors.verticalCenter: parent.verticalCenter
					height: peerName.implicitHeight

					Label {
						id: peerName

						anchors.verticalCenter: parent.verticalCenter
						width: Math.min(implicitWidth, parent.width - (peerIcon.visible ? peerIcon.width + Config.gapsIn * 2 : 0))
						ink: peer.ink
						text: peer.label
					}

					Glyph {
						id: peerIcon

						anchors.left: peerName.right
						anchors.leftMargin: peerIcon.visible ? Config.gapsIn * 2 : 0
						anchors.verticalCenter: parent.verticalCenter
						anchors.verticalCenterOffset: peerName.capOffset
						visible: peer.own
						glyph: Config.iconMonitor
						size: Config.appCaptionSize
						color: Config.muted
					}
				}

				Label {
					role: "value"
					ink: root.copied === peer.modelData.ip ? Config.muted : Config.foreground
					text: root.copied === peer.modelData.ip ? "copied" : root.masked(peer.modelData.ip)
				}
			}
		}
	}
}

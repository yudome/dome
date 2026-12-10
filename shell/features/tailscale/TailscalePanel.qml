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
	readonly property string service: Tailscale.service
	readonly property bool serviceRunning: root.service === "running"
	readonly property bool needsLogin: root.tailState === "needsLogin"
	readonly property bool switchedOn: root.tailState === "running" || root.tailState === "starting"
	readonly property string stateText: root.tailState === "running" ? "Connected"
		: root.tailState === "starting" ? "Starting"
			: root.tailState === "needsLogin" ? "Needs login"
				: root.tailState === "stopped" ? "Stopped"
					: "Off"
	readonly property string serviceText: root.service === "missing" ? "Tailscale is not installed" : "Tailscale is not running"
	readonly property var user: Tailscale.user
	readonly property var peers: Tailscale.peers
	readonly property bool known: (root.user.name || "") !== ""
		|| (root.user.login || "") !== ""
		|| (root.user.avatar || "") !== ""
	readonly property string identity: root.user.login || Tailscale.tailnet
	readonly property real tailnetRoom: root.contentWidth - titleMetrics.advanceWidth - Config.appChipHeight - Config.stepBarDot * 2 - Config.gapsIn * 6
	readonly property bool tailnetFits: tailnetMetrics.advanceWidth <= root.tailnetRoom

	contentWidth: Config.tailscalePanelWidth

	TextMetrics {
		id: titleMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.fontSize
		text: "Tailscale"
	}

	TextMetrics {
		id: tailnetMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.fontSize
		text: Tailscale.tailnet
	}

	TextMetrics {
		id: ipMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.fontSize
		text: "000.000.000.000"
	}

	TextMetrics {
		id: maskMetrics

		font.family: Config.fontFamily
		font.pixelSize: Config.fontSize
		text: "\u2022\u2022\u2022\u2022"
	}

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

		return "\u2022\u2022\u2022\u2022";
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
			id: header

			visible: root.serviceRunning
			title: "Tailscale"

			Label {
				anchors.verticalCenter: parent.verticalCenter
				visible: text !== ""
				role: "value"
				ink: Config.muted
				text: root.tailnetFits ? Tailscale.tailnet : ""
			}
		}

		Item {
			id: body

			width: panelColumn.width
			height: root.needsLogin ? Config.tailscaleLoginHeight
				: root.serviceRunning ? live.height
					: Config.tailscaleLoginHeight + header.implicitHeight + panelColumn.spacing

			Column {
				id: live

				width: parent.width
				spacing: 6
				visible: !root.needsLogin && root.serviceRunning

				Item {
					id: profile

					width: live.width
					height: root.known ? Math.max(avatar.height, names.height) : toggle.height

					Avatar {
						id: avatar

						anchors.left: parent.left
						anchors.verticalCenter: parent.verticalCenter
						visible: root.known
						size: Config.tailscaleAvatar
						background: Config.surfaceRaised
						source: root.user.avatar || ""
						fallback: Config.iconUser
						ink: Config.foreground
					}

					Column {
						id: names

						anchors.left: root.known ? avatar.right : parent.left
						anchors.leftMargin: root.known ? Config.spacing : 0
						anchors.right: toggle.left
						anchors.rightMargin: Config.spacing
						anchors.verticalCenter: parent.verticalCenter
						spacing: 2

						Label {
							width: parent.width
							visible: text !== ""
							text: root.user.name || ""
						}

						Label {
							width: parent.width
							visible: text !== ""
							role: "caption"
							text: root.identity
						}

						Label {
							width: parent.width
							role: "caption"
							text: root.stateText
						}
					}

					Switch {
						id: toggle

						anchors.right: parent.right
						anchors.verticalCenter: parent.verticalCenter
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

				PanelBand {
					width: live.width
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

				Column {
					width: live.width
					spacing: 0

					Repeater {
						model: root.peers

						delegate: PanelRow {
							id: peer

							required property var modelData

							readonly property bool own: peer.modelData.self === true
							readonly property string label: peer.modelData.name || peer.modelData.ip

							width: live.width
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
								width: root.ipsShown ? ipMetrics.advanceWidth
									: root.copied === peer.modelData.ip ? implicitWidth : maskMetrics.advanceWidth
								role: "value"
								ink: root.copied === peer.modelData.ip ? Config.muted : Config.foreground
								text: root.copied === peer.modelData.ip ? "copied" : root.masked(peer.modelData.ip)
							}
						}
					}
				}
			}

			Column {
				anchors.centerIn: parent
				spacing: Config.gapsOut
				visible: !root.needsLogin && !root.serviceRunning

				Label {
					anchors.horizontalCenter: parent.horizontalCenter
					width: Math.min(implicitWidth, body.width - Config.spacing * 2)
					horizontalAlignment: Text.AlignHCenter
					wrapMode: Text.WordWrap
					text: root.serviceText
				}

				Button {
					anchors.horizontalCenter: parent.horizontalCenter
					visible: root.service === "stopped"
					kind: "primary"
					text: "Start"

					onClicked: Tailscale.startService()
				}
			}

			Button {
				anchors.centerIn: parent
				visible: root.needsLogin
				kind: "primary"
				text: "Log in"

				onClicked: Tailscale.login()
			}
		}
	}
}

import QtQuick
import Quickshell
import Quickshell.Io
import qs
import qs.ui
import qs.panelkit
import qs.services

ProcessPanel {
	id: root

	readonly property string cursor: rowCursor.shown ? root.stops[rowCursor.index] : ""
	property bool dnsTyping: false
	property string dnsDraft: ""
	property string wifiTarget: ""
	property bool listOpen: false
	property bool othersOpen: false

	readonly property var net: Yudae.network
	readonly property var speed: root.net.speed || ({})
	readonly property var wifi: root.net.wifi || []
	readonly property string dns: root.net.dns || ""
	readonly property bool linked: root.net.connected === true
	readonly property bool isWifi: root.net.kind === "wifi"
	readonly property bool radio: root.net.radio !== false
	readonly property bool hasWifi: root.net.hasWifi === true
	readonly property bool showList: root.hasWifi && root.radio
	readonly property var adapters: root.net.adapters || []
	readonly property var knownWifi: root.wifi.filter((entry) => entry.saved === true || entry.inUse === true)
	readonly property var otherWifi: root.wifi.filter((entry) => entry.saved !== true && entry.inUse !== true)
	readonly property bool othersShown: root.othersOpen || root.knownWifi.length === 0
	readonly property var stops: {
		const list = [];

		if (root.hasWifi && root.adapterOf("ethernet") !== null)
			list.push("lan");

		if (root.hasWifi)
			list.push("wifi");

		if (root.showList && root.listOpen) {
			root.knownWifi.forEach((entry) => list.push("ssid:" + entry.ssid));

			if (root.otherWifi.length > 0 && root.knownWifi.length > 0)
				list.push("others");

			if (root.othersShown)
				root.otherWifi.forEach((entry) => list.push("ssid:" + entry.ssid));
		}

		if (dnsRow.visible)
			list.push("dns");

		list.push("run");
		return list;
	}
	readonly property int litBars: {
		for (let i = 0; i < root.wifi.length; i++) {
			if (root.wifi[i].inUse === true)
				return Calc.clamp(root.wifi[i].bars, 1, 4);
		}

		return 0;
	}
	readonly property string wifiError: root.net.wifiError || ""
	readonly property string wifiAsk: root.net.wifiAsk || ""
	readonly property var radioModes: [
		{ value: false, label: Config.iconWifiOff },
		{ value: true, label: Config.iconWifi4 }
	]
	readonly property color downInk: Config.foreground
	readonly property color upInk: Config.foreground
	property bool tested: false
	readonly property bool testing: (root.speed.stage || "") !== ""
	readonly property bool done: root.tested && !root.testing && (root.speed.down || 0) > 0
	readonly property real hero: root.testing ? (root.speed.live || 0) : root.tested ? (root.speed.down || 0) : 0
	readonly property real ceiling: root.speed.ceiling || 1
	readonly property color testInk: root.speed.stage === "up" ? root.upInk : root.downInk
	readonly property string gaugeText: root.testing || root.tested ? (root.speed.text || "0") : "0"
	readonly property string buttonText: root.testing
		? (root.speed.stage === "down" ? Config.networkSpeedTestingDown : Config.networkSpeedTestingUp)
		: root.done ? "\u{2193} " + root.speed.downText + "  \u{2191} " + root.speed.upText
			: Config.networkSpeedNone

	title: Config.networkTitle
	detailColor: root.downInk
	totalInk: root.downInk
	showTotal: false
	keyAction: function(event) {
		if (root.wifiTarget !== "") {
			if (Input.cancel(event)) {
				root.cancelWifi();
				event.accepted = true;
				return true;
			}

			return false;
		}

		if (root.dnsTyping) {
			if (Input.accept(event)) {
				root.sendDns();
				event.accepted = true;
				return true;
			}

			return false;
		}

		return Input.network(event, root);
	}
	contentWidth: Config.networkTooltipWidth

	RowCursor {
		id: rowCursor

		count: root.stops.length
		live: root.onScreen
	}

	function move(step) {
		rowCursor.move(step);
	}

	function point(stop) {
		rowCursor.index = root.stops.indexOf(stop);
	}

	function side(on) {
		if (root.cursor === "wifi")
			Yudae.cmd("network", { radio: { on: on } });
	}

	function activate() {
		const stop = root.cursor;

		if (stop === "lan")
			root.useKind("ethernet");
		else if (stop === "wifi")
			root.pickWifiRow();
		else if (stop === "others")
			root.othersOpen = !root.othersOpen;
		else if (stop === "dns")
			root.openDns();
		else if (stop === "run" || stop === "")
			root.primaryAction();
		else if (stop.startsWith("ssid:")) {
			const entry = root.wifi.find((item) => item.ssid === stop.slice(5));

			if (entry)
				root.openWifi(entry);
		}
	}

	function pickWifiRow() {
		const adapter = root.adapterOf("wifi");

		if (root.radio)
			root.listOpen = !root.listOpen;

		if (adapter && adapter.connected && !adapter.active)
			root.useKind("wifi");
	}

	function openDns() {
		root.point("dns");
		root.dnsTyping = true;
		root.dnsDraft = root.dns;
		Yudae.cmd("network", { dns: { action: "show", server: "" } });
	}

	onCursorChanged: {
		if (root.cursor === "run" || root.cursor === "")
			runButton.forceActiveFocus();
		else if (runButton.activeFocus)
			root.forceActiveFocus();
	}

	function adapterOf(kind) {
		for (let i = 0; i < root.adapters.length; i++) {
			if (root.adapters[i].kind === kind)
				return root.adapters[i];
		}

		return null;
	}

	function useKind(kind) {
		Yudae.cmd("network", { use: { kind: kind } });
	}

	function openWifi(entry) {
		if (entry.locked && !entry.saved) {
			root.wifiTarget = entry.ssid;
			return;
		}

		Yudae.cmd("network", { connect: { ssid: entry.ssid, password: "" } });
	}

	onWifiAskChanged: {
		if (root.wifiAsk === "")
			return;

		root.wifiTarget = root.wifiAsk;
		root.listOpen = true;
		root.othersOpen = true;
	}

	function sendPassword(password) {
		if (root.wifiTarget === "")
			return;

		Yudae.cmd("network", { connect: { ssid: root.wifiTarget, password: password } });
		root.cancelWifi();
	}

	function cancelWifi() {
		root.wifiTarget = "";
		root.forceActiveFocus();
	}

	function primaryAction() {
		if (root.testing)
			Yudae.cmd("network", { speedCancel: true });
		else
			Yudae.cmd("network", { speed: true });
	}

	function sendDns() {
		const draft = root.dnsDraft.trim();

		root.dnsTyping = false;
		Yudae.cmd("network", { dns: { action: draft === "" ? "reset" : "set", server: draft } });
		root.forceActiveFocus();
	}

	onDnsTypingChanged: if (root.dnsTyping) dnsField.setText(root.dnsDraft, true)

	viz: [
		Column {
			id: adapterBlock

			width: parent.width
			height: root.hasWifi ? implicitHeight : 0
			visible: root.hasWifi
			spacing: Config.networkRowGap

			Column {
				id: adapterColumn

				width: parent.width
				spacing: Config.networkRowGap

				PanelRow {
					id: lanRow

					readonly property var adapter: root.adapterOf("ethernet")

					width: parent.width
					visible: lanRow.adapter !== null
					height: visible ? implicitHeight : 0
					glyph: Config.iconEthernet
					title: lanRow.adapter && lanRow.adapter.connected ? (lanRow.adapter.connection || Config.networkEthernetLabel) : Config.networkEthernetLabel
					current: lanRow.adapter !== null && lanRow.adapter.active
					selected: root.cursor === "lan"
					dim: lanRow.adapter !== null && !lanRow.adapter.connected

					onActivated: root.useKind("ethernet")
				}

				PanelRow {
					id: radioRow

					readonly property var adapter: root.adapterOf("wifi")

					width: parent.width
					glyph: !root.radio ? Config.iconWifiOff
						: Config.wifiGlyph(root.litBars > 0 ? root.litBars : 4)
					title: !root.radio ? Config.networkWifiOff
						: radioRow.adapter && radioRow.adapter.connected ? (radioRow.adapter.connection || Config.networkWifiLabel)
						: Config.networkWifiIdle
					current: radioRow.adapter !== null && radioRow.adapter.active
					selected: root.cursor === "wifi"
					dim: !root.radio || radioRow.adapter === null || !radioRow.adapter.connected

					onActivated: root.pickWifiRow()

					IconButton {
						box: Config.toggleHeight
						size: Config.fontSize
						visible: root.radio
						selected: root.listOpen
						name: root.listOpen ? "up" : "down"
						label: "Networks"
						onClicked: root.listOpen = !root.listOpen
					}

					PillSwitch {
						model: root.radioModes
						selected: root.radio ? 1 : 0
						ink: root.downInk

						onPick: (value) => Yudae.cmd("network", { radio: { on: value === true } })
					}
				}
			}

			Drawer {
				id: wifiDrawer

				width: parent.width
				maxHeight: Config.networkDropdownRows * (Config.rowHeight + Config.networkRowGap) + 2 * Config.rowInset
				open: root.showList && root.listOpen

				Repeater {
					model: root.knownWifi

					delegate: NetworkEntry {
						width: parent.width
						pendingSsid: root.net.wifiPending || ""
						targetSsid: root.wifiTarget
						picked: root.cursor === "ssid:" + modelData.ssid
						errorText: root.wifiError
						errorInk: root.upInk

						onActivated: root.openWifi(modelData)
						onSubmitted: (password) => root.sendPassword(password)
						onCancelled: root.cancelWifi()
					}
				}

				PanelRow {
					width: parent.width
					visible: root.otherWifi.length > 0 && root.knownWifi.length > 0
					height: visible ? implicitHeight : 0
					glyph: root.othersOpen ? Config.iconUp : Config.iconDown
					title: Config.networkOtherLabel
					selected: root.cursor === "others"

					onActivated: root.othersOpen = !root.othersOpen
				}

				Repeater {
					model: root.othersShown ? root.otherWifi : []

					delegate: NetworkEntry {
						width: parent.width
						pendingSsid: root.net.wifiPending || ""
						targetSsid: root.wifiTarget
						picked: root.cursor === "ssid:" + modelData.ssid
						errorText: root.wifiError
						errorInk: root.upInk

						onActivated: root.openWifi(modelData)
						onSubmitted: (password) => root.sendPassword(password)
						onCancelled: root.cancelWifi()
					}
				}
			}
		},

		Separator {
			width: parent.width
			visible: root.hasWifi
			height: root.hasWifi ? implicitHeight : 0
		},

		Item {
			width: parent.width
			height: Math.max(rateDown.implicitHeight, rateUp.implicitHeight)

			Label {
				id: rateDown

				ink: root.downInk
				text: "\u{2193} " + root.net.downText
			}

			Label {
				id: rateUp

				anchors.left: rateDown.right
				anchors.leftMargin: Config.networkGraphGap * 3

				ink: root.upInk
				text: "\u{2191} " + root.net.upText
			}
		},
		Item {
			width: parent.width
			height: Config.networkGraphHeight
			clip: true

			DotGraph {
				width: parent.width
				height: Config.networkGraphHeight / 2
				levels: root.net.graph ? root.net.graph.up : []
				ink: root.upInk
			}

			DotGraph {
				y: Config.networkGraphHeight / 2
				width: parent.width
				height: Config.networkGraphHeight / 2
				flip: true
				levels: root.net.graph ? root.net.graph.down : []
				ink: root.downInk
			}
		},

		Separator {
			width: parent.width
		},

		Repeater {
			model: root.net.details || []

			delegate: Item {
				required property var modelData

				width: parent.width
				height: Math.max(detailLabel.implicitHeight, detailValue.implicitHeight)

				Label {
					id: detailLabel

					ink: modelData.ink === "up" ? root.upInk : Config.foreground
					text: modelData.label
				}

				Label {
					id: detailValue

					anchors.right: parent.right
					width: parent.width - detailLabel.width - 8
					elide: Text.ElideRight
					horizontalAlignment: Text.AlignRight

					ink: modelData.ink === "up" ? root.upInk : Config.foreground
					text: modelData.text || Config.networkWiredNothing
				}
			}
		},

		Item {
			id: dnsRow

			visible: root.dns !== "" || root.net.dnsError !== ""
			width: parent.width
			height: Math.max(dnsLabel.implicitHeight, dnsValue.implicitHeight)

			readonly property bool hot: !dnsRow.live && (root.cursor === "dns" || dnsHit.containsMouse)
			readonly property bool live: root.dnsTyping || root.net.dnsPending === true

			Label {
				id: dnsLabel

				ink: Config.foreground
				text: "dns"
			}

			Highlight {
				active: dnsRow.hot
				fillParent: false
				anchors.right: parent.right
				anchors.verticalCenter: parent.verticalCenter
				width: dnsValue.implicitWidth + 8
				height: dnsValue.implicitHeight + 4
			}

			Label {
				id: dnsValue

				visible: !dnsRow.live
				anchors.right: parent.right
				width: parent.width - dnsLabel.width - 8
				elide: Text.ElideRight
				horizontalAlignment: Text.AlignRight

				ink: dnsRow.hot ? Config.foreground : Config.foreground
				text: root.net.dnsError || root.dns
			}

			InlineEdit {
				id: dnsField

				visible: dnsRow.live
				editing: root.dnsTyping
				anchors.right: parent.right
				anchors.verticalCenter: parent.verticalCenter
				width: parent.width - dnsLabel.width - 8
				height: dnsValue.implicitHeight
				horizontalAlignment: TextInput.AlignRight
				selectByMouse: true

				text: root.dnsDraft

				onEdited: root.dnsDraft = text
				onAccepted: root.sendDns()
				onCancelled: {
					root.dnsTyping = false;
					root.forceActiveFocus();
				}
			}

			MouseArea {
				id: dnsHit
				anchors.fill: parent
				hoverEnabled: true
				visible: !dnsRow.live

				onClicked: root.openDns()
			}
		},

		Item {
			width: parent.width
			height: Config.speedGaugeSize

			SpeedGauge {
				anchors.horizontalCenter: parent.horizontalCenter

				value: root.hero
				ceiling: root.ceiling
				ink: root.testInk
				valueText: root.gaugeText
				arrow: root.speed.stage === "down" ? "\u{2193}" : root.speed.stage === "up" ? "\u{2191}" : ""
				arrowSide: root.speed.stage === "up" ? "left" : "right"
			}
		},
		Button {
			id: runButton

			anchors.horizontalCenter: parent.horizontalCenter
			width: Math.min(implicitWidth, parent.width)
			focus: true
			hoverFill: Config.toggleTrack
			text: root.buttonText
			onClicked: root.primaryAction()
		},

	]

	Connections {
		target: root

		function onOnScreenChanged() {
			if (!root.onScreen)
				return;

			root.tested = root.testing;
			Yudae.cmd("network", { scan: true });
		}

		function onTestingChanged() {
			if (root.testing)
				root.tested = true;
		}
	}

	function takePending() {
		if (!root.source || !root.source.testPending)
			return;

		root.source.clearSpeedTest();
		rowCursor.reset();
		Yudae.cmd("network", { speed: true });
	}

	Component.onCompleted: root.takePending()

	Connections {
		target: root.source

		function onTestPendingChanged() {
			root.takePending();
		}
	}
}

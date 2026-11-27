pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Wayland
import qs

Scope {
	id: root

	readonly property var body: profileFile.body
	readonly property var greeter: root.body.greeter || ({})

	ProfileFile {
		id: profileFile

		folder: Quickshell.shellDir + "/cache/lockscreen"
	}

	GreetdAuth {
		id: greetd

		defaultUser: Quickshell.env("QS_GREETER_USER") || ""
		profile: root.body
	}

	Store {
		id: greeterStore

		auth: greetd
		user: greetd.userName
		onUnlocked: greetd.launch()
	}

	Variants {
		model: Quickshell.screens

		PanelWindow {
			id: panel

			required property var modelData

			screen: panel.modelData
			anchors.top: true
			anchors.bottom: true
			anchors.left: true
			anchors.right: true
			exclusionMode: ExclusionMode.Ignore
			color: Config.surface
			WlrLayershell.layer: WlrLayer.Overlay
			WlrLayershell.namespace: "yudae-greeter"
			WlrLayershell.keyboardFocus: panel.modelData === Quickshell.screens[0] ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand

			Surface {
				anchors.fill: parent
				store: greeterStore
				auth: greetd
				entry: root.greeter
			}
		}
	}
}

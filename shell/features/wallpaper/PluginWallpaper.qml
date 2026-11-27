import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.services

Variants {
	model: Quickshell.screens

	PanelWindow {
		id: window

		required property var modelData
		readonly property bool active: !!Yudae.wallpaper.plugin

		screen: window.modelData
		visible: window.active || wall.opacity > 0
		color: "transparent"
		exclusionMode: ExclusionMode.Ignore
		WlrLayershell.layer: WlrLayer.Bottom
		WlrLayershell.namespace: "yudae-wallpaper-plugin"
		mask: Region {}

		anchors {
			left: true
			right: true
			top: true
			bottom: true
		}

		GridWall {
			id: wall

			anchors.fill: parent
			live: window.active
			opacity: window.active && wall.ready ? 1 : 0

			Behavior on opacity {
				NumberAnimation {
					duration: Config.wallpaperTransitionMs
				}
			}
		}
	}
}

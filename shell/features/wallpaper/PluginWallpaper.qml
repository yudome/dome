import QtQuick
import Quickshell
import Quickshell.Wayland
import qs
import qs.services

Variants {
	id: root

	property bool handing: false

	signal presented

	model: Quickshell.screens

	PanelWindow {
		id: window

		required property var modelData
		readonly property bool active: !!Yudae.wallpaper.plugin
		property bool remapped: true
		readonly property string scene: Yudae.wallpaper.plugin ? Yudae.wallpaper.plugin.id + ":" + Yudae.wallpaper.plugin.state : ""

		function saveStill() {
			const plugin = Yudae.wallpaper.plugin;
			if (!plugin || plugin.state !== "settled" || !wall.ready || !window.visible || window.modelData !== Quickshell.screens[0])
				return;

			const path = (Quickshell.env("XDG_CACHE_HOME") || Quickshell.env("HOME") + "/.cache") + "/yudae/scene-" + plugin.id + ".png";
			wall.grabToImage(function (result) {
				if (result.saveToFile(path))
					Yudae.cmd("wallpaper", { still: plugin.id });
			});
		}

		onSceneChanged: window.saveStill()

		screen: window.modelData
		visible: (window.active || wall.opacity > 0) && window.remapped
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

			property bool settled: false

			anchors.fill: parent
			live: window.active
			snapshot: (Yudae.lockscreen.profile && Yudae.lockscreen.profile.lock && Yudae.lockscreen.profile.lock.grid) || ""
			opacity: window.active && wall.ready ? 1 : 0
			onReadyChanged: if (wall.ready)
				Qt.callLater(() => wall.settled = true)

			Behavior on opacity {
				enabled: wall.settled

				NumberAnimation {
					duration: Config.wallpaperTransitionMs
				}
			}
		}

		Connections {
			target: root

			function onHandingChanged() {
				if (!root.handing || !window.active)
					return;

				window.remapped = false;
				Qt.callLater(() => window.remapped = true);
			}
		}

		Connections {
			target: wall.Window.window

			function onFrameSwapped() {
				if (root.handing && window.remapped && wall.ready)
					root.presented();
			}
		}
	}
}

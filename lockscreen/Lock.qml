import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs
import qs.services

Scope {
	id: root

	property bool locked: false
	property bool held: false
	property bool handing: false
	readonly property var profile: Yudae.lockscreen.profile ? Yudae.lockscreen.profile : profileFile.body

	function lock(idle) {
		if (root.locked)
			return;

		lockStore.reset(!idle);
		root.locked = true;
		root.held = true;
		Yudae.cmd("lockscreen", { lock: true });
	}

	function unlock() {
		Yudae.cmd("lockscreen", { unlock: true });
		if (!Yudae.wallpaper.plugin)
			return root.release();

		root.handing = true;
		handoff.restart();
	}

	function release() {
		handoff.stop();
		root.handing = false;
		root.held = false;
		Qt.callLater(() => root.locked = false);
	}

	Timer {
		id: handoff

		interval: Config.lockHandoffMs
		onTriggered: root.release()
	}

	PamAuth {
		id: pam
	}

	ProfileFile {
		id: profileFile

		folder: Quickshell.shellDir + "/../cache/.shell/lockscreen"
	}

	Store {
		id: lockStore

		auth: pam
		user: Quickshell.env("USER") || ""
		onUnlocked: root.unlock()
	}

	LazyLoader {
		active: root.locked

		WlSessionLock {
			locked: root.held

			WlSessionLockSurface {
				color: Config.surface

				Surface {
					anchors.fill: parent
					store: lockStore
					entry: root.profile.lock || ({})
				}
			}
		}
	}

	Connections {
		target: Yudae

		function onLockedChanged() {
			if (Yudae.locked)
				root.lock(false);
		}

	}

	Component.onCompleted: if (Yudae.locked)
		root.lock(false)

	FileView {
		id: started

		path: Quickshell.env("YUDAE_LOCK_AT_START") === "1" ? (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/yudae-started-" + (Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE") || "session") : ""
		printErrors: false
		onLoadFailed: {
			started.setText("started\n");
			root.lock(false);
		}
	}

	Idle {
		armed: root.locked && !Yudae.awakeWanted
		seconds: Config.lockSleepAfterMinutes * 60
		onIdle: lockStore.power("suspend")
	}
}

import QtQuick
import qs
import qs.ui

Item {
	id: root

	required property var store
	property var auth: null
	property var entry: ({})

	readonly property bool greeter: root.auth !== null
	readonly property bool shown: root.store.awake && root.store.mode !== "open"

	property point anchor: Qt.point(-1, -1)

	function replay() {
		backdrop.replay();
	}

	function nudge(x, y) {
		const known = root.anchor.x >= 0 && root.anchor.y >= 0;
		const moved = known && (x !== root.anchor.x || y !== root.anchor.y);

		root.anchor = Qt.point(x, y);
		if (moved)
			root.store.wake();
	}

	Backdrop {
		id: backdrop

		anchors.fill: parent
		entry: root.entry
	}

	Rectangle {
		anchors.fill: parent
		color: Config.surface
		opacity: root.shown ? Config.wallpaperScrim : 0

		Fade on opacity {
			duration: Config.lockFadeMs
		}
	}

	MouseArea {
		anchors.fill: parent
		z: root.shown ? 0 : 1
		hoverEnabled: true
		onEntered: root.anchor = Qt.point(mouseX, mouseY)
		onPositionChanged: mouse => root.nudge(mouse.x, mouse.y)
		onPressed: {
			root.store.wake();
			keys.forceActiveFocus();
		}
	}

	Item {
		id: controls

		anchors.fill: parent
		opacity: root.shown ? 1 : 0
		enabled: root.shown

		Fade on opacity {
			duration: Config.lockFadeMs
		}

		Panel {
			anchors.fill: parent
			view: root
		}
	}

	Item {
		id: keys

		anchors.fill: parent
		focus: true

		Component.onCompleted: keys.forceActiveFocus()

		Keys.onPressed: event => {
			root.store.wake();
			event.accepted = true;

			if (event.key === Qt.Key_Escape && root.store.choosing)
				root.store.choosing = false;
			else if (event.key === Qt.Key_Escape)
				root.store.clear();
			else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
				root.store.submit();
			else if (event.key === Qt.Key_Backspace)
				root.store.back();
			else if (event.key === Qt.Key_Delete && root.store.selected)
				root.store.back();
			else if (root.greeter && (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab))
				root.auth.stepSession(event.key === Qt.Key_Tab ? 1 : -1);
			else if (root.greeter && (event.key === Qt.Key_Up || event.key === Qt.Key_Down))
				root.auth.stepUser(event.key === Qt.Key_Down ? 1 : -1);
			else if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_A)
				root.store.selectAll();
			else if (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
				event.accepted = false;
			else if (event.text.length > 0 && event.text.charCodeAt(0) >= 0x20)
				root.store.type(event.text);
			else
				event.accepted = false;
		}
	}
}

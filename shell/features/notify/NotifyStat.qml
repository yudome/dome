import QtQuick
import qs.ui
import qs.services
import qs

BarStat {
	id: root

	inkId: "notify"

	property bool keyboardPopup: false

	icon: Config.iconBell

	function wantKeyboard(flag) {
		root.keyboardPopup = flag === true;
	}

	function isPopupOpen() {
		return root.popupVisible && root.keyboardPopup;
	}

	function clicked() {
		if (root.bar)
			root.bar.activateWidget(root, true);
		else
			root.openPopup();
	}

	function toast(notification) {
		if (notification && notification.kind === "vm")
			return;

		if (root.isPopupOpen()) {
			toastTimer.stop();
			return;
		}

		if (!root.popupVisible) {
			root.keyboardPopup = false;

			if (root.bar)
				root.bar.openExclusive(root);
			else
				root.openPopup();
		}

		const timeout = Notifications.timeoutOf(notification);

		if (timeout <= 0) {
			toastTimer.stop();
			return;
		}

		toastTimer.interval = timeout;
		toastTimer.restart();
	}

	Connections {
		target: Notifications

		function onArrived(notification) {
			root.toast(notification);
		}
	}

	Timer {
		id: toastTimer

		onTriggered: {
			if (!root.keyboardPopup)
				root.closePopup();
		}
	}

	popupKeyboard: root.keyboardPopup
	popupAlignRight: root.keyboardPopup === false
	popupCentered: true
	popupAlwaysCentered: true
	popupPreload: true
	popupSlide: root.keyboardPopup === false

	popupContent: Component {
		NotificationList {
			single: root.keyboardPopup === false
			closing: !root.popupVisible
			onCloseRequested: root.closePopup()
		}
	}
}

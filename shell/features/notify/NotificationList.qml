import QtQuick
import qs.ui
import qs.surfacekit
import qs.appkit
import qs.services
import qs

PanelPage {
	id: root

	property bool single: false
	property bool closing: false
	property alias selected: cursor.index
	property int detail: -1

	readonly property int count: Notifications.count
	readonly property var entries: Notifications.list
	readonly property var ordered: root.newestFirst()
	readonly property bool opened: root.detail >= 0 && root.detail < root.count
	readonly property var model: root.opened
		? [root.ordered[root.detail]]
		: (root.single ? root.ordered.slice(0, 1) : root.ordered)
	readonly property bool empty: root.count === 0
	readonly property var current: root.opened
		? root.ordered[root.detail]
		: (root.selected >= 0 && root.selected < root.count ? root.ordered[root.selected] : null)
	readonly property int viewport: Math.max(
		root.single ? Config.notifyRowHeight : Config.notifyVisibleRows * Config.notifyRowHeight,
		root.single || root.opened ? list.contentHeight : 0)

	contentWidth: Config.notifyWidth + Config.notifyPadding * 2
	padding: 0
	contentHeight: Config.notifyPaddingY * 2 + root.viewport

	onCountChanged: root.clamp()
	onSelectedChanged: root.reveal()

	function newestFirst() {
		const out = [];

		for (let i = root.entries.length - 1; i >= 0; i--)
			out.push(root.entries[i]);

		return out;
	}

	RowCursor {
		id: cursor

		count: root.single ? 0 : root.count
		live: root.Window.window ? root.Window.window.visible : false
	}

	function clamp() {
		if (root.detail >= root.count)
			root.detail = -1;
	}

	function move(step) {
		if (root.opened) {
			const max = Math.max(0, list.contentHeight - list.height);

			list.contentY = Calc.clamp(list.contentY + step * Config.notifyRowHeight, 0, max);
			return;
		}

		cursor.move(step);
	}

	function reveal() {
		if (root.single || root.selected < 0)
			return;

		const block = list.itemAtIndex(root.selected);

		if (!block) {
			list.positionViewAtIndex(root.selected, ListView.Contain);
			return;
		}

		list.contentY = Math.min(Math.max(block.y < list.contentY ? block.y : (block.y + block.height > list.contentY + list.height ? block.y + block.height - list.height : list.contentY), 0), Math.max(0, list.contentHeight - list.height));
	}

	function open() {
		if (root.single || root.selected < 0 || root.selected >= root.count)
			return;

		root.detail = root.selected;
		list.contentY = 0;
	}

	function back() {
		root.detail = -1;
		Qt.callLater(root.reveal);
	}

	function dismiss() {
		if (root.current !== null) {
			Notifications.dismiss(root.current);
			root.detail = -1;
			root.clamp();
		} else if (root.count > 0) {
			Notifications.dismiss(root.ordered[0]);
		}
	}

	function accept() {
		const row = root.current !== null ? root.current : (root.count > 0 ? root.ordered[0] : null);

		if (row === null)
			return;

		const actions = row.actions || [];

		for (let i = 0; i < actions.length; i++) {
			if (actions[i].key === "default") {
				Notifications.invoke(row, "default");
				break;
			}
		}

		Notifications.dismiss(row);
		root.closeRequested();
	}

	function clearAll() {
		Notifications.dismissAll();
		root.selected = -1;
	}

	Keys.onPressed: function (event) {
		Input.act(event, {
			escape: () => root.closeRequested(),
			up: () => root.move(-1),
			down: () => root.move(1),
			right: () => root.open(),
			left: root.opened ? () => root.back() : undefined,
			[Config.notifyDismissKey]: () => root.dismiss(),
			[Config.notifyClearKey]: () => root.clearAll(),
			accept: () => root.accept()
		});
	}

	ListView {
		id: list

		anchors.left: parent.left
		anchors.top: parent.top
		width: root.implicitWidth
		height: root.viewport
		clip: true
		spacing: 0
		boundsBehavior: Flickable.StopAtBounds
		acceptedButtons: Qt.NoButton
		keyNavigationEnabled: false
		model: root.model

		delegate: Item {
			id: slot

			required property int index
			required property var modelData

			readonly property bool active: root.opened || (!root.single && slot.index === root.selected)
			readonly property real viewport: ListView.view.height
			readonly property real scroll: ListView.view.contentY
			readonly property bool cutTop: slot.y < slot.scroll - 1 && slot.y + slot.height > slot.scroll + 1
			readonly property bool cutBottom: slot.y + slot.height > slot.scroll + slot.viewport - 1 && slot.y < slot.scroll + slot.viewport + 1
			readonly property bool boxed: !root.single && !root.opened && slot.height < slot.viewport

			width: ListView.view.width
			height: root.opened || root.single ? block.implicitHeight : Math.min(block.implicitHeight, ListView.view.height)

			NotificationRow {
				id: block

				anchors.fill: parent
				entry: slot.modelData
				selected: slot.active && !root.opened
				expanded: root.opened
				expandable: !root.single
				single: root.single
				closing: root.closing
			}

			MouseArea {
				anchors.fill: parent

				onClicked: {
					if (root.single) {
						root.dismiss();
						root.closeRequested();
						return;
					}

					if (root.opened) {
						root.back();
						return;
					}

					root.selected = slot.index;
					root.open();
				}
			}

			Separator {
				width: slot.width
				color: Config.rule
				visible: slot.boxed && slot.index === 0
			}

			Separator {
				anchors.bottom: parent.bottom
				width: slot.width
				color: Config.rule
				visible: slot.boxed
			}

			Rectangle {
				id: above

				anchors.right: parent.right
				y: slot.scroll - slot.y
				width: aboveLabel.width + Config.notifyPadding
				height: aboveLabel.height + Config.notifyPadding
				color: Config.surfaceTranslucent
				visible: !root.single && slot.cutTop

				Icon {
					id: aboveLabel

					anchors.centerIn: parent
					size: Config.fontSize
					name: "up"
				}
			}

			Rectangle {
				id: below

				anchors.right: parent.right
				y: slot.scroll + slot.viewport - slot.y - height
				width: belowLabel.width + Config.notifyPadding
				height: belowLabel.height + Config.notifyPadding
				color: Config.surfaceTranslucent
				visible: !root.single && slot.cutBottom

				Icon {
					id: belowLabel

					anchors.centerIn: parent
					size: Config.fontSize
					name: "down"
				}
			}
		}
	}

	AppScroll {
		anchors.fill: list
		view: list
	}

	EmptyState {
		anchors.centerIn: list
		visible: root.empty
		icon: "bell"
		text: Config.notifyEmpty
	}
}

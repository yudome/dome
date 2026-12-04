import QtQuick
import qs
import qs.services

Item {
	id: root

	property alias model: list.model
	property alias delegate: list.delegate
	property alias currentIndex: cursor.index
	property int visibleRows: 5
	property real rowHeight: 0
	property real rowSpacing: Config.procsGap
	property real scrollWidth: Config.scrollbarWidth
	property bool byRow: false

	readonly property int count: list.count
	readonly property var current: list.currentItem ? list.currentItem.modelData : null
	readonly property real gutter: root.scrollWidth > 0 ? root.scrollWidth + root.rowSpacing : 0
	readonly property real rowWidth: root.width - root.gutter

	implicitHeight: root.visibleRows * root.rowHeight + root.rowSpacing * Math.max(0, root.visibleRows - 1)
	height: root.implicitHeight

	onCurrentIndexChanged: root.applyIndex()

	function applyIndex() {
		if (list.currentIndex !== root.currentIndex)
			list.currentIndex = root.currentIndex;
	}

	property real offset: 0
	property int pin: -1

	function center(index) {
		const step = root.rowHeight + root.rowSpacing;
		const top = Math.max(0, index - Math.floor(root.visibleRows / 2)) * step;

		root.offset = Math.max(0, Math.min(top, list.count * step - root.rowSpacing - list.height));
		list.contentY = root.offset;
	}

	function restore(offset) {
		if (root.pin < 0)
			root.place(offset);
		else {
			root.currentIndex = root.pin;
			root.center(root.pin);
		}
	}

	function hold(index) {
		root.pin = index;
		root.currentIndex = index;
		root.center(index);
		Qt.callLater(root.restore, root.offset);
	}

	function place(y) {
		root.offset = Calc.clamp(y, 0, Math.max(0, list.contentHeight - list.height));
		list.contentY = root.offset;
	}

	function scroll(step) {
		root.place(root.offset + step);
	}

	function reset() {
		root.place(0);
	}

	function move(step) {
		root.pin = -1;
		cursor.move(step);
		root.ensureVisible(root.currentIndex);
	}

	RowCursor {
		id: cursor

		count: list.count
		wrap: true
	}

	function handleKey(event) {
		const step = Input.delta(event, 1, root.visibleRows);

		if (step === 0)
			return false;

		root.move(step);
		event.accepted = true;
		return true;
	}

	function ensureVisible(index) {
		if (index < 0 || root.rowHeight <= 0)
			return;

		const step = root.rowHeight + root.rowSpacing;
		const top = index * step;

		root.place(top < root.offset ? top : (top + root.rowHeight > root.offset + list.height ? top + root.rowHeight - list.height : root.offset));
	}

	ListView {
		id: list

		readonly property real rowWidth: root.rowWidth
		readonly property real rowHeight: root.rowHeight

		anchors.fill: parent
		anchors.rightMargin: root.gutter
		clip: true
		spacing: root.rowSpacing
		boundsBehavior: Flickable.StopAtBounds
		acceptedButtons: Qt.NoButton
		keyNavigationEnabled: false
		highlightFollowsCurrentItem: true
		highlightMoveDuration: 0
		highlightResizeDuration: 0

		onContentYChanged: root.offset = list.contentY
		onModelChanged: {
			const keep = root.offset;
			root.restore(keep);
			Qt.callLater(function () { root.restore(keep); });
			root.applyIndex();
			Qt.callLater(root.applyIndex);
		}

		highlight: Highlight {
			fillParent: false
		}
	}

	Scrollbar {
		visible: (root.byRow || root.scrollWidth > 0) && list.contentHeight > list.height + 1
		thickness: root.scrollWidth
		byRow: root.byRow
		rowStep: root.rowHeight + root.rowSpacing
		view: list
	}

}

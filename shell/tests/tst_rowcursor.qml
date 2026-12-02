import QtQuick
import QtTest

TestCase {
	name: "RowCursor"

	function make(count, wrap) {
		const component = Qt.createComponent(Qt.resolvedUrl("RowCursor.qml"));
		verify(component.status === Component.Ready, component.errorString());
		return component.createObject(null, { count: count, wrap: wrap === true });
	}

	function test_firstKeyLandsOnTop() {
		for (const step of [1, -1, 5]) {
			const cursor = make(4);
			cursor.move(step);
			compare(cursor.index, 0, "first move " + step);
		}
	}

	function test_clampsAndWraps() {
		const flat = make(3);
		flat.move(1);
		flat.move(-1);
		compare(flat.index, 0);
		flat.move(9);
		compare(flat.index, 2);

		const ring = make(3, true);
		ring.move(1);
		ring.move(-1);
		compare(ring.index, 2);
	}

	function test_resetsWhenHiddenAndClampsOnShrink() {
		const cursor = make(5);
		cursor.move(1);
		cursor.move(4);
		compare(cursor.index, 4);
		cursor.count = 2;
		compare(cursor.index, 1);
		cursor.live = false;
		compare(cursor.index, -1);
		cursor.live = true;
		cursor.move(1);
		compare(cursor.index, 0);
		cursor.count = 0;
		verify(!cursor.shown);
	}
}

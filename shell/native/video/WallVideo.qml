import QtQuick

Item {
	id: root

	property string source: ""
	property real still: 0
	property int settleMs: 1200
	property real curve: 3
	property bool loop: false
	readonly property bool ready: !!decoder.item && decoder.item.ready
	readonly property bool settled: !!decoder.item && decoder.item.settled
	readonly property bool failed: decoder.status === Loader.Error || (!!decoder.item && decoder.item.failed)

	function restart() {
		if (decoder.item)
			decoder.item.restart();
	}

	Loader {
		id: decoder

		anchors.fill: parent
		active: root.source !== ""
		source: "Decoder.qml"
		property var config: root
	}
}

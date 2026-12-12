import QtQuick
import qs

Rectangle {
	id: root

	property alias text: input.text
	property string glyph: Config.launcherPrompt
	property string placeholder: ""
	property string hintKey: ""
	property string hintText: ""
	property alias candidate: input.candidate
	property int echoMode: TextInput.Normal
	property bool centered: false
	property bool typing: false
	property color boxColor: Config.surfaceRaised
	property real size: Config.launcherFontSize
	property real glyphSize: Math.round(root.size * 1.25)
	property real glyphSlot: 0
	property real gap: Math.round(root.size * 0.625)
	property real padding: Config.procSearchPadding
	property real boxHeight: 0
	property real textOffset: 0

	signal accepted()
	signal edited()
	signal keyPressed(var event)

	readonly property real slot: root.slotWidth
	readonly property real slotWidth: root.glyphSlot > 0 ? root.glyphSlot : (root.glyph === "" ? 0 : root.glyphSize)
	readonly property real lead: root.slotWidth > 0 ? root.gap : 0
	readonly property real lineHeight: Math.round(root.size * 1.6)
	readonly property bool hinting: !root.typing && root.hintKey !== "" && input.text === ""

	implicitWidth: 2 * root.padding + root.slot + (root.hinting ? (hint.visible ? root.lead + hint.implicitWidth : 0) : root.lead + Config.procSearchMinWidth)
	implicitHeight: root.boxHeight > 0 ? root.boxHeight : root.lineHeight + 2 * root.padding
	color: root.boxColor

	function focusInput() {
		input.focusInput();
	}

	function startTyping() {
		root.typing = true;
	}

	function clear() {
		input.text = "";
	}

	function setText(value, select) {
		input.setText(value, select);
	}

	onTypingChanged: {
		if (root.typing)
			root.focusInput();
	}

	Glyph {
		id: icon

		anchors.left: parent.left
		anchors.leftMargin: root.padding
		anchors.verticalCenter: parent.verticalCenter

		width: root.slotWidth
		height: root.glyphSize
		size: root.glyphSize
		color: Config.foreground
		glyph: root.glyph
	}

	Hint {
		id: hint

		anchors.left: icon.right
		anchors.leftMargin: root.lead
		anchors.verticalCenter: parent.verticalCenter
		shown: root.hinting
		line: root.hintText
		size: root.size
		inkMuted: Config.muted
	}

	InlineEdit {
		id: input

		anchors.left: root.centered ? parent.left : icon.right
		anchors.right: parent.right
		anchors.leftMargin: root.centered ? root.padding : root.lead
		anchors.rightMargin: root.padding
		anchors.verticalCenter: parent.verticalCenter
		anchors.verticalCenterOffset: root.textOffset

		height: implicitHeight
		visible: !root.hinting
		editing: root.typing
		echoMode: root.echoMode
		horizontalAlignment: root.centered ? TextInput.AlignHCenter : TextInput.AlignLeft
		font.family: Config.fontFamily
		font.pixelSize: root.size

		onAccepted: root.accepted()
		onEdited: root.edited()
		onGhostCompleted: root.edited()
		onCancelled: root.typing = false
		onKeyPressed: function (event) { root.keyPressed(event); }
	}

	Text {
		anchors.left: input.left
		anchors.right: input.right
		anchors.verticalCenter: parent.verticalCenter
		anchors.verticalCenterOffset: root.textOffset

		visible: !root.hinting && input.text === "" && root.placeholder !== ""
		horizontalAlignment: input.horizontalAlignment
		elide: Text.ElideRight
		font.family: Config.fontFamily
		font.pixelSize: root.size
		color: Config.muted
		text: root.placeholder
	}

	MouseArea {
		anchors.fill: parent

		onClicked: root.startTyping()
	}
}

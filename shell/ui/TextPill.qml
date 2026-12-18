import QtQuick
import QtQuick.Effects
import qs

Item {
	id: root

	property string text: ""
	property string size: "regular"
	property bool wrapping: false
	property real maxWidth: Config.textPillMaxWidth
	property real minWidth: 0
	property bool shadow: false
	property color fill: Config.surfaceRaised
	property color ink: Config.foreground
	property bool editable: false
	property string placeholder: ""

	readonly property bool small: root.size === "small"
	readonly property real textSize: root.small ? Config.textPillSmallTextSize : Config.textPillTextSize
	readonly property real padX: root.small ? Config.textPillSmallPaddingX : Config.textPillPaddingX
	readonly property real padY: root.small ? Config.textPillSmallPaddingY : Config.textPillPaddingY
	readonly property real radius: root.small ? Config.textPillSmallRadius : Config.textPillRadius
	readonly property real limit: root.maxWidth > 0 ? root.maxWidth : Config.textPillMaxWidth
	readonly property string shownText: root.editable ? edit.text : root.text
	readonly property string typedText: root.editable ? edit.text : root.text
	readonly property real naturalWidth: metrics.advanceWidth
	readonly property bool wraps: root.wrapping && root.naturalWidth > root.limit
	readonly property real textWidth: Math.min(root.limit, Math.ceil(root.naturalWidth))
	readonly property real fieldWidth: Math.max(root.textWidth, root.minWidth)
	readonly property real boxWidth: root.fieldWidth + root.padX * 2
	readonly property real boxHeight: Math.max(root.textSize, measure.implicitHeight) + root.padY * 2

	signal accepted()
	signal canceled()
	signal edited(string value)

	implicitWidth: root.boxWidth
	implicitHeight: root.boxHeight
	width: implicitWidth
	height: implicitHeight

	function clear() {
		edit.text = "";
		edit.cursorPosition = 0;
	}

	function focusInput() {
		edit.forceActiveFocus();
	}

	TextMetrics {
		id: metrics

		font.family: Config.fontFamily
		font.pixelSize: root.textSize
		text: root.shownText
	}

	Label {
		id: measure

		visible: false
		width: root.fieldWidth
		font.pixelSize: root.textSize
		wrapMode: root.wraps ? Text.WordWrap : Text.NoWrap
		elide: Text.ElideNone
		text: root.shownText
	}

	Rectangle {
		id: background

		x: 0
		y: 0
		width: root.width
		height: root.height
		radius: root.radius
		color: root.fill
		visible: !root.shadow
	}

	MultiEffect {
		anchors.fill: background
		source: background
		visible: root.shadow
		shadowEnabled: root.shadow
		shadowColor: Config.surface
		shadowOpacity: Config.textPillShadowOpacity
		shadowBlur: Config.textPillShadowBlur
		shadowVerticalOffset: Config.textPillShadowY
		shadowHorizontalOffset: 0
		autoPaddingEnabled: true
	}

	Label {
		id: pillText

		visible: !root.editable
		x: root.padX
		y: root.padY
		width: root.fieldWidth
		height: root.height - root.padY * 2
		font.pixelSize: root.textSize
		ink: root.ink
		wrapMode: root.wraps ? Text.WordWrap : Text.NoWrap
		elide: root.wrapping ? Text.ElideNone : Text.ElideRight
		horizontalAlignment: Text.AlignLeft
		verticalAlignment: root.wrapping ? Text.AlignTop : Text.AlignVCenter
		text: root.text
	}

	Label {
		id: placeholderText

		visible: root.editable && root.shownText === ""
		x: root.padX
		y: root.padY
		width: root.fieldWidth
		height: root.height - root.padY * 2
		font.pixelSize: root.textSize
		ink: Config.muted
		elide: Text.ElideRight
		verticalAlignment: Text.AlignVCenter
		text: root.placeholder
	}

	TextInput {
		id: edit

		visible: root.editable
		x: root.padX
		y: root.padY
		width: root.fieldWidth
		height: root.height - root.padY * 2
		clip: true
		color: root.ink
		selectionColor: Config.selection
		selectedTextColor: Config.selectionText
		font.family: Config.fontFamily
		font.pixelSize: root.textSize
		selectByMouse: true
		verticalAlignment: TextInput.AlignVCenter

		onTextEdited: root.edited(edit.text)

		Keys.onPressed: function (event) {
			if (event.key === Qt.Key_Escape) {
				root.canceled();
				event.accepted = true;
				return;
			}

			if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
				root.accepted();
				event.accepted = true;
			}
		}
	}
}

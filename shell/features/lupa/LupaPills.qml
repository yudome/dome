import QtQuick
import qs

Item {
	id: root

	property var levels: []
	property bool idle: false
	property bool thinking: false
	property real energy: 0
	property int seed: 0
	property real idleMix: root.idle ? 1 : 0
	property real thinkMix: root.thinking ? 1 : 0
	property real idlePulse: 0

	readonly property int slotCount: Config.lupaPillCount
	readonly property real pillWidth: Config.lupaPillWidth
	readonly property real gap: Config.lupaPillGap
	readonly property real rowWidth: root.slotCount * root.pillWidth + (root.slotCount - 1) * root.gap
	readonly property real minHeight: Config.lupaPillMinHeight
	readonly property real maxHeight: Config.lupaPillMaxHeight
	readonly property real idleMinHeight: Config.lupaIdleMinHeight
	readonly property real idleMaxHeight: Config.lupaIdleMaxHeight

	width: root.rowWidth
	height: root.maxHeight + (root.idleMaxHeight - root.maxHeight) * root.idleMix

	Behavior on idleMix {
		NumberAnimation {
			duration: Config.lupaPillMorphMs
			easing.type: Easing.OutCubic
		}
	}

	Behavior on thinkMix {
		NumberAnimation {
			duration: Config.lupaThinkMorphMs
			easing.type: Easing.OutCubic
		}
	}

	SequentialAnimation {
		id: idleBreath

		running: root.idle && !root.thinking && root.Window.window !== null && root.Window.window.visible
		loops: Animation.Infinite

		NumberAnimation {
			target: root
			property: "idlePulse"
			from: 0
			to: 1
			duration: Config.lupaIdleBreathMs
			easing.type: Easing.InOutSine
		}

		NumberAnimation {
			target: root
			property: "idlePulse"
			from: 1
			to: 0
			duration: Config.lupaIdleBreathMs
			easing.type: Easing.InOutSine
		}
	}

	function kick(key) {
		root.seed = Number(key) || 0;
		ripple.restart();
	}

	NumberAnimation {
		id: ripple

		target: root
		property: "energy"
		from: 1
		to: 0
		duration: Config.lupaPillRippleMs
		easing.type: Easing.OutCubic
	}

	Item {
		id: pillsLayer

		width: root.width
		height: root.height
		visible: root.thinkMix < 1
		opacity: 1 - root.thinkMix
		scale: 1 - root.thinkMix * (1 - Config.lupaThinkMorphScale)
		transformOrigin: Item.Center

		Repeater {
			model: root.slotCount

			delegate: Item {
				id: slot

				required property int index

				readonly property real base: Math.max(0, Math.min(1, Number(root.levels[slot.index] || 0)))
				readonly property real weight: {
					const count = Math.max(1, root.slotCount);
					const center = ((root.seed % count) + count) % count;
					const distance = Math.abs(slot.index - center);
					return Math.max(0, 1 - distance / count) * root.energy * Config.lupaPillRipple;
				}
				readonly property real amount: Math.max(0, Math.min(1, slot.base + slot.weight))
				readonly property real activeHeight: Math.round(root.minHeight + (root.maxHeight - root.minHeight) * slot.amount)
				readonly property real settledHeight: Math.round(root.idleMinHeight + (root.idleMaxHeight - root.idleMinHeight) * slot.base)
				readonly property real barHeight: Math.round(slot.activeHeight + (slot.settledHeight - slot.activeHeight) * root.idleMix)
				readonly property real breathOpacity: Config.lupaIdleMinOpacity + (1 - Config.lupaIdleMinOpacity) * root.idlePulse

				x: slot.index * (root.pillWidth + root.gap)
				y: root.height / 2 - slot.barHeight / 2
				width: root.pillWidth
				height: slot.barHeight
				opacity: 1 - root.idleMix + root.idleMix * slot.breathOpacity

				Rectangle {
					anchors.fill: parent
					radius: width / 2
					color: Config.foreground
				}
			}
		}
	}

	LupaThinking {
		anchors.centerIn: parent
		visible: root.thinking || root.thinkMix > 0
		opacity: root.thinkMix
		scale: Config.lupaThinkMorphScale + (1 - Config.lupaThinkMorphScale) * root.thinkMix
	}
}

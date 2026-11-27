import QtQuick
import Yudae.Native
import qs

Item {
	id: root

	property bool live: true
	property string snapshot: ""
	readonly property bool ready: grid.ready
	readonly property int seq: grid.seq
	readonly property string shaders: "qrc:/yudae/shaders/"

	GridSource {
		id: grid

		live: root.live
		snapshot: root.snapshot
		glyphs: Qt.resolvedUrl("../../assets/glyphs")
	}

	Rectangle {
		anchors.fill: parent
		color: grid.background
	}

	Image {
		id: atlas

		visible: false
		source: grid.ready ? Qt.resolvedUrl("../../assets/glyphs/" + grid.atlas + ".png") : ""
		sourceSize.width: grid.atlasCols * grid.glyphW
		sourceSize.height: grid.atlasRows * grid.glyphH
		smooth: true
		asynchronous: false
	}

	Item {
		id: frame

		readonly property real aspect: grid.cols * grid.cellW / Math.max(1, grid.rows * grid.cellH)

		visible: grid.ready && atlas.status === Image.Ready
		width: Math.min(root.width, root.height * frame.aspect)
		height: frame.width / Math.max(0.01, frame.aspect)
		anchors.centerIn: parent

		ShaderEffect {
			id: glyphs

			property var cells: grid
			property var atlas: atlas
			property vector2d grid: Qt.vector2d(grid.cols, grid.rows)
			property vector2d atlasGrid: Qt.vector2d(grid.atlasCols, grid.atlasRows)
			property vector2d glyphPx: Qt.vector2d(grid.glyphW, grid.glyphH)
			property color back: grid.background
			property color tint: Config.wallpaperSceneTint !== "" ? Config.wallpaperSceneTint : Qt.rgba(0, 0, 0, 0)

			anchors.fill: parent
			fragmentShader: root.shaders + "grid.frag.qsb"
		}

		ShaderEffectSource {
			id: base

			sourceItem: glyphs
			hideSource: true
			visible: false
		}

		ShaderEffect {
			id: bright

			property var source: base
			property real threshold: Config.wallpaperSceneGlow

			width: frame.width / 2
			height: frame.height / 2
			fragmentShader: root.shaders + "bright.frag.qsb"
		}

		ShaderEffectSource {
			id: lit

			sourceItem: bright
			hideSource: true
			visible: false
			textureSize: Qt.size(frame.width / 2, frame.height / 2)
		}

		BlurPass {
			id: nearH

			input: lit
			size: Qt.size(frame.width / 2, frame.height / 2)
			step: Qt.vector2d(1 / Math.max(1, frame.width / 2), 0)
		}

		BlurPass {
			id: nearV

			input: nearH.output
			size: nearH.size
			step: Qt.vector2d(0, 1 / Math.max(1, frame.height / 2))
		}

		BlurPass {
			id: wideH

			input: nearV.output
			size: Qt.size(frame.width / 4, frame.height / 4)
			step: Qt.vector2d(1 / Math.max(1, frame.width / 4), 0)
		}

		BlurPass {
			id: wideV

			input: wideH.output
			size: wideH.size
			step: Qt.vector2d(0, 1 / Math.max(1, frame.height / 4))
		}

		ShaderEffect {
			property var source: base
			property var bloom: nearV.output
			property var wide: wideV.output
			property real strength: Config.wallpaperSceneBloom

			anchors.fill: parent
			fragmentShader: root.shaders + "composite.frag.qsb"
		}
	}

	component BlurPass: Item {
		id: pass

		property var input
		property size size
		property vector2d step
		readonly property alias output: target

		ShaderEffect {
			id: blur

			property var source: pass.input
			property vector2d delta: pass.step

			width: pass.size.width
			height: pass.size.height
			fragmentShader: root.shaders + "blur.frag.qsb"
		}

		ShaderEffectSource {
			id: target

			sourceItem: blur
			hideSource: true
			visible: false
			textureSize: pass.size
		}
	}
}

import QtQuick
import QtQuick.Effects
import qs
import qs.ui
import qs.appkit
import qs.services

LauncherPage {
	id: root

	property bool ready: false
	property string chosen: ""

	readonly property var held: root.entries[view.currentIndex] || null
	readonly property real captionHeight: Math.round(root.fontSize * 2.4)
	readonly property real tileHeight: Math.max(1, Math.round((root.height - root.captionHeight) * 0.82))
	readonly property real tileWidth: Math.round(root.tileHeight * Config.wallpaperPreviewRatio)
	readonly property real dpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1

	implicitWidth: Config.wallpaperPickerWidth
	clip: true

	function tile(file, width, height) {
		return "image://tile/" + Math.round(width * root.dpr) + "x" + Math.round(height * root.dpr) + "/" + encodeURIComponent(file);
	}

	function step(dir) {
		if (root.count === 0)
			return false;

		if (dir === "left" || dir === "up")
			view.decrementCurrentIndex();
		else if (dir === "right" || dir === "down")
			view.incrementCurrentIndex();
		else
			return false;

		root.chosen = root.held ? root.held.id : "";
		return true;
	}

	function accept() {
		if (root.held)
			Yudae.cmd("launcher", { activate: root.held.id });
	}

	function restore() {
		root.ready = false;
		view.currentIndex = Math.max(0, root.entries.findIndex(function (entry) { return entry.id === root.chosen; }));
		Qt.callLater(function () { root.ready = true; });
	}

	onReselect: {
		root.chosen = root.count > 0 ? root.entries[root.activeIndex].id : "";
		root.restore();
	}

	Rectangle {
		anchors.fill: parent
		color: root.held && root.held.surface ? root.held.surface : Config.surface
	}

	Image {
		id: backdrop

		anchors.fill: parent
		fillMode: Image.PreserveAspectCrop
		asynchronous: true
		retainWhileLoading: true
		visible: false
		source: root.held && root.held.thumb ? root.tile(root.held.thumb, root.width / 4, root.height / 4) : ""
	}

	MultiEffect {
		anchors.fill: parent
		source: backdrop
		visible: backdrop.source !== ""
		blurEnabled: true
		blurMax: 64
		blur: Config.wallpaperBackdropBlur
		autoPaddingEnabled: false
	}

	Rectangle {
		anchors.fill: parent
		color: Config.surface
		opacity: Config.wallpaperBackdropDim
	}

	PathView {
		id: view

		readonly property real span: root.tileWidth * 3.4

		anchors.left: parent.left
		anchors.right: parent.right
		anchors.top: parent.top
		anchors.bottom: caption.top
		model: root.entries
		interactive: false
		pathItemCount: Math.min(7, root.count)
		preferredHighlightBegin: 0.5
		preferredHighlightEnd: 0.5
		highlightRangeMode: PathView.StrictlyEnforceRange
		highlightMoveDuration: root.ready ? Motion.slideMs : 0

		onModelChanged: Qt.callLater(root.restore)

		path: Path {
			startX: (view.width - view.span) / 2
			startY: view.height / 2

			PathAttribute { name: "tileScale"; value: 0.35 }
			PathAttribute { name: "tileAngle"; value: Config.wallpaperTilt }
			PathAttribute { name: "tileZ"; value: 0 }

			PathLine { x: view.width / 2; y: view.height / 2 }

			PathAttribute { name: "tileScale"; value: 1 }
			PathAttribute { name: "tileAngle"; value: 0 }
			PathAttribute { name: "tileZ"; value: 10 }

			PathLine { x: (view.width + view.span) / 2; y: view.height / 2 }

			PathAttribute { name: "tileScale"; value: 0.35 }
			PathAttribute { name: "tileAngle"; value: -Config.wallpaperTilt }
			PathAttribute { name: "tileZ"; value: 0 }
		}

		delegate: Item {
			id: tile

			required property var modelData
			required property int index

			readonly property bool current: PathView.isCurrentItem
			readonly property real shade: Math.min(0.8, (1 - tile.scale) * 3)
			readonly property real angle: PathView.tileAngle

			width: root.tileWidth
			height: root.tileHeight
			scale: PathView.tileScale
			z: PathView.tileZ

			transform: Rotation {
				origin.x: tile.width / 2
				origin.y: tile.height / 2
				axis { x: 0; y: 1; z: 0 }
				angle: tile.angle
			}

			Rectangle {
				anchors.fill: parent
				color: tile.modelData.surface || Config.surfaceRaised
				clip: true

				Row {
					id: band

					anchors.left: parent.left
					anchors.right: parent.right
					anchors.bottom: parent.bottom
					height: Math.round(parent.height * 0.42)
					visible: !tile.modelData.thumb && !!tile.modelData.accents

					Repeater {
						model: band.visible ? tile.modelData.accents : []

						Rectangle {
							required property string modelData

							width: band.width / Math.max(1, tile.modelData.accents.length)
							height: band.height
							color: modelData
						}
					}
				}

				Image {
					anchors.fill: parent
					fillMode: Image.PreserveAspectCrop
					asynchronous: true
					retainWhileLoading: true
					visible: !!tile.modelData.thumb
					source: visible ? root.tile(tile.modelData.thumb, root.tileWidth, root.tileHeight) : ""
				}

				Label {
					anchors.centerIn: parent
					width: parent.width - Config.wallpaperPickerPadding * 2
					visible: !tile.modelData.thumb && !tile.modelData.accents
					horizontalAlignment: Text.AlignHCenter
					font.pixelSize: root.fontSize
					ink: Config.muted
					text: tile.modelData.name
				}

				Rectangle {
					anchors.fill: parent
					color: Config.surface
					opacity: tile.shade
				}
			}

			Rectangle {
				anchors.fill: parent
				color: "transparent"
				visible: tile.current
				border.width: Config.wallpaperRingWidth
				border.color: Config.foreground
			}

			Rectangle {
				anchors.right: parent.right
				anchors.bottom: parent.bottom
				visible: !!tile.modelData.active
				width: Config.wallpaperMarkSize + Config.launcherGap * 2
				height: width
				color: Config.surface

				Glyph {
					anchors.fill: parent
					size: Config.wallpaperMarkSize
					glyph: Config.launcherIconActive
				}
			}

			MouseArea {
				anchors.fill: parent

				onClicked: {
					if (tile.current) {
						root.accept();
						return;
					}

					view.currentIndex = tile.index;
					root.chosen = tile.modelData.id;
				}
			}
		}

		MouseArea {
			anchors.fill: parent
			acceptedButtons: Qt.NoButton

			onWheel: function (wheel) {
				root.step(wheel.angleDelta.y > 0 ? "left" : "right");
				wheel.accepted = true;
			}
		}
	}

	Label {
		id: caption

		anchors.left: parent.left
		anchors.right: parent.right
		anchors.bottom: parent.bottom
		anchors.leftMargin: Config.launcherPadding
		anchors.rightMargin: Config.launcherPadding
		height: root.captionHeight
		verticalAlignment: Text.AlignVCenter
		horizontalAlignment: Text.AlignHCenter
		font.pixelSize: root.fontSize
		ink: Config.foreground
		text: root.held ? root.held.name : ""
	}
}

import QtQuick
import qs
import qs.ui
import qs.services

LauncherPage {
	id: root

	function step(dir) {
		const delta = dir === "down" ? 1 : dir === "up" ? -1 : 0;

		if (delta === 0)
			return false;

		list.move(delta);
		return true;
	}

	function accept() {
		const entry = root.entries[list.currentIndex];

		if (entry)
			Yudae.cmd("launcher", { activate: entry.id });
	}

	onReselect: list.hold(root.activeIndex)

	Selector {
		id: list

		anchors.fill: parent
		visibleRows: root.rows
		rowHeight: root.rowHeight
		rowSpacing: 0
		scrollWidth: 0
		byRow: true
		model: root.entries

		delegate: Item {
			id: row

			required property var modelData
			required property int index

			width: list.rowWidth
			height: root.rowHeight

			Rectangle {
				id: chip

				anchors.left: parent.left
				anchors.leftMargin: Config.launcherPadding
				anchors.verticalCenter: parent.verticalCenter
				width: Math.round(root.rowHeight * 1.6)
				height: Math.round(root.rowHeight * 0.64)
				color: row.modelData.surface || Config.surface

				Label {
					anchors.centerIn: parent
					font.pixelSize: Math.round(root.fontSize * 0.8)
					ink: row.modelData.foreground || Config.foreground
					text: "Aa"
				}
			}

			Label {
				anchors.left: chip.right
				anchors.leftMargin: Config.launcherTextGap
				anchors.right: swatches.left
				anchors.rightMargin: Config.launcherTextGap
				anchors.verticalCenter: parent.verticalCenter
				font.pixelSize: root.fontSize
				text: row.modelData.name
			}

			Row {
				id: swatches

				anchors.right: mark.left
				anchors.rightMargin: Config.launcherTextGap
				anchors.verticalCenter: parent.verticalCenter

				Repeater {
					model: row.modelData.accents || []

					Rectangle {
						required property string modelData

						width: Math.round(root.rowHeight * 0.5)
						height: Math.round(root.rowHeight * 0.64)
						color: modelData
					}
				}
			}

			Glyph {
				id: mark

				anchors.right: parent.right
				anchors.rightMargin: Config.launcherPadding
				anchors.verticalCenter: parent.verticalCenter
				width: Config.wallpaperMarkSize * 2
				height: Config.wallpaperMarkSize * 2
				size: Config.wallpaperMarkSize
				opacity: row.modelData.active ? 1 : 0
				glyph: Config.launcherIconActive
			}

			MouseArea {
				anchors.fill: parent

				onClicked: {
					list.pin = -1;
					list.currentIndex = row.index;
					root.accept();
				}
			}
		}
	}
}

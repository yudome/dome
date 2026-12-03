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

	FontMetrics {
		id: base

		font.family: Config.fontFamily
		font.pixelSize: root.fontSize
	}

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

			FontMetrics {
				id: probe

				font.family: row.modelData.name
				font.pixelSize: root.fontSize
			}

			Label {
				anchors.left: parent.left
				anchors.leftMargin: Config.launcherPadding
				anchors.right: mark.left
				anchors.rightMargin: Config.launcherTextGap
				anchors.verticalCenter: parent.verticalCenter
				font.family: row.modelData.name
				font.pixelSize: Math.round(root.fontSize * Calc.clamp(base.xHeight / Math.max(1, probe.xHeight), 0.7, 1.4))
				text: row.modelData.name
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

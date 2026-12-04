import QtQuick
import qs.services

Item {
	Repeater {
		model: Yudae.shellPlugins

		delegate: Loader {
			required property var modelData

			source: modelData
		}
	}
}

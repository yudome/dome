import QtQuick
import qs.ui
import qs
import qs.services

BarStat {
	id: root

	readonly property bool awake: Yudae.system.awake ? Yudae.system.awake.mode === "on" : false
	property bool wanted: root.awake

	icon: Config.iconAwake

	onActivate: function () {
		Yudae.systemCommand({ caffeine: "toggle" });
	}
}

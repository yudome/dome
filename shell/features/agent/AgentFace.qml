import QtQuick
import Yudae.Native
import qs.services

Face {
	property bool followCursor: false
	property real gazeX: 0
	property real gazeY: 0

	dye: Yudae.lupa.look || ({})
	lookX: followCursor ? gazeX : 0
	lookY: followCursor ? -gazeY : 0
}

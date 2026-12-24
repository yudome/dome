pragma Singleton

import QtQuick
import Quickshell

QtObject {
	function screenAt(spot) {
		if (!spot)
			return null;

		const x = spot.x + (spot.w || 0) / 2;
		const y = spot.y + (spot.h || 0) / 2;

		return Quickshell.screens.find(function (s) {
			return x >= s.x && x < s.x + s.width && y >= s.y && y < s.y + s.height;
		}) || null;
	}
}

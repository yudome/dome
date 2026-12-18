import QtQuick
import qs

QtObject {
	id: root

	property var agent: null

	readonly property string shape: root.shapeFor(root.agent)
	readonly property point extent: root.extentForShape(root.shape)

	function shapeFor(agent) {
		const status = agent && agent.status ? String(agent.status) : "";
		const action = agent && agent.action ? String(agent.action) : "";

		if (status === "paused" || status === "awaiting_confirm" || action === Config.lupaActionBlocked)
			return "not-allowed";

		if (action === Config.lupaActionDrag || action === Config.lupaActionDrag + "ging")
			return "grabbing";

		if (action === Config.lupaActionType || action === Config.lupaActionType + "ing")
			return "xterm";

		if (action === Config.lupaActionClick || action === Config.lupaActionClick + "ing" || action === Config.lupaActionHover || action === Config.lupaActionHover + "ing")
			return "hand2";

		if (action === Config.lupaActionWait || action === Config.lupaActionWait + "ing" || status === "thinking" || status === "verifying")
			return "left_ptr_watch";

		return "left_ptr";
	}

	function extentForShape(shape) {
		const list = Config.lupaCursorExtents || [];
		const index = shape === "hand2" ? 1
			: shape === "xterm" ? 2
				: shape === "left_ptr_watch" ? 3
					: shape === "grabbing" ? 4
						: shape === "not-allowed" ? 5 : 0;
		const pair = list[index] || [];

		return Qt.point(Number(pair[0] || 0), Number(pair[1] || 0));
	}

	function extentForAgent(agent) {
		return root.extentForShape(root.shapeFor(agent));
	}
}

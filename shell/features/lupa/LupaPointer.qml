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

	function place(groupW, groupH, width, height, point, extent, nameRect, hasCursor, options) {
		const opts = options || ({});
		const margin = Config.lupaBubbleEdge;
		const gap = opts.pad !== undefined ? opts.pad : Config.lupaBubbleGap;
		const namePad = Config.gapsIn;
		const top = margin + (opts.top !== undefined ? opts.top : 0);
		const bottom = height - margin - (opts.bottom !== undefined ? opts.bottom : 0);
		const maxX = Math.max(margin, width - margin - groupW);
		const maxY = Math.max(top, bottom - groupH);
		const clampX = (value) => Math.min(Math.max(value, margin), maxX);
		const clampY = (value) => Math.min(Math.max(value, top), maxY);
		const cursor = {
			x: point.x,
			y: point.y,
			w: extent ? Math.max(0, extent.x) : 0,
			h: extent ? Math.max(0, extent.y) : 0
		};
		const obstacles = [];
		const anchored = hasCursor !== false;

		if (anchored)
			obstacles.push({ x: cursor.x, y: cursor.y, w: Math.max(1, cursor.w), h: Math.max(1, cursor.h), pad: gap });

		const named = anchored && nameRect && nameRect.width > 0 && nameRect.height > 0;

		if (named)
			obstacles.push({ x: nameRect.x, y: nameRect.y, w: nameRect.width, h: nameRect.height, pad: namePad });

		const fits = (x, y) => x >= margin && y >= top && x + groupW <= width - margin && y + groupH <= bottom;
		const free = (x, y) => {
			for (let i = 0; i < obstacles.length; i++) {
				const o = obstacles[i];

				if (x < o.x + o.w + o.pad && x + groupW + o.pad > o.x && y < o.y + o.h + o.pad && y + groupH + o.pad > o.y)
					return false;
			}

			return true;
		};
		const candidates = [];

		if (opts.belowFirst === true)
			candidates.push({ x: cursor.x + cursor.w + gap, y: cursor.y + cursor.h + gap, growRight: true });

		candidates.push({ x: cursor.x + cursor.w + gap, y: cursor.y + (cursor.h - groupH) / 2, growRight: true });

		if (named) {
			candidates.push({ x: cursor.x + cursor.w + gap, y: nameRect.y - namePad - groupH, growRight: true });
			candidates.push({ x: cursor.x + cursor.w + gap, y: nameRect.y + nameRect.height + namePad, growRight: true });
		}

		candidates.push({ x: cursor.x - gap - groupW, y: cursor.y + (cursor.h - groupH) / 2, growRight: false });
		candidates.push({ x: cursor.x + (cursor.w - groupW) / 2, y: cursor.y - gap - groupH, growRight: true });
		candidates.push({ x: cursor.x + (cursor.w - groupW) / 2, y: cursor.y + cursor.h + gap, growRight: true });

		if (named)
			candidates.push({ x: cursor.x + (cursor.w - groupW) / 2, y: nameRect.y + nameRect.height + namePad, growRight: true });

		for (let i = 0; i < candidates.length; i++) {
			const c = candidates[i];

			if (fits(c.x, c.y) && free(c.x, c.y))
				return { x: c.x, y: c.y, growRight: c.growRight };
		}

		for (let i = 0; i < candidates.length; i++) {
			const c = candidates[i];
			const x = clampX(c.x);
			const y = clampY(c.y);

			if (free(x, y))
				return { x: x, y: y, growRight: c.growRight };
		}

		return { x: clampX(candidates[0].x), y: clampY(candidates[0].y), growRight: candidates[0].growRight };
	}
}

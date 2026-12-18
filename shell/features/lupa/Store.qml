import QtQuick
import qs
import qs.services

QtObject {
	id: root

	readonly property var state: Yudae.lupa || ({})
	readonly property bool running: root.state.running === true
	readonly property bool listening: root.state.listening === true
	readonly property bool thinking: root.state.thinking === true
	readonly property bool speaking: root.state.speaking === true
	readonly property var levels: root.state.levels || []
	readonly property var ttsLevels: root.state.ttsLevels || []
	readonly property string transcript: root.state.transcript || ""
	readonly property string partial: root.state.partial || ""
	readonly property var agents: root.state.agents || []
	readonly property var target: root.state.target || ({})
	readonly property var strokes: root.state.strokes || []
	readonly property var bubbles: root.state.bubbles || []
	readonly property var confirm: root.state.confirm || null
	readonly property var tools: root.state.tools || []
	readonly property var memory: root.state.memory || ({ count: 0, paused: false, items: [] })
	readonly property bool autonomous: root.state.autonomous === true
	readonly property var commands: root.state.commands || []
	readonly property color accent: Config.foreground

	readonly property bool hasActiveTool: {
		for (let i = 0; i < root.tools.length; i++)
			if (root.tools[i] && root.tools[i].active === true)
				return true;

		return false;
	}

	readonly property bool drawActive: {
		for (let i = 0; i < root.tools.length; i++)
			if (root.tools[i] && String(root.tools[i].id) === "draw" && root.tools[i].active === true)
				return true;

		return false;
	}

	readonly property bool cursorsVisible: {
		for (let i = 0; i < root.agents.length; i++) {
			const agent = root.agents[i];
			if (agent.cursor && agent.cursor.visible === true)
				return true;
		}
		return false;
	}

	readonly property real micPeak: Math.max(
		Number(root.levels[0] || 0),
		Number(root.levels[1] || 0),
		Number(root.levels[2] || 0),
		Number(root.levels[3] || 0),
		Number(root.levels[4] || 0))

	function variant(index) {
		switch (((Number(index) || 0) % 3 + 3) % 3) {
		case 0: return "Amber";
		case 1: return "Classic";
		default: return "Ice";
		}
	}

	function variantColor(index) {
		switch (root.variant(index)) {
		case "Amber": return Config.yellow;
		case "Classic": return Config.surface;
		default: return Config.weatherBase;
		}
	}

	function variantInk(index) {
		return root.variant(index) === "Classic" ? Config.foreground : Config.surface;
	}

	function color(index) {
		return root.variantColor(index);
	}

	function agentById(id) {
		for (let i = 0; i < root.agents.length; i++)
			if (root.agents[i].id === id)
				return root.agents[i];
		return null;
	}

	function agentColor(id) {
		const agent = root.agentById(id);
		return agent ? root.color(agent.color) : root.accent;
	}

	function strokeColor(stroke) {
		if (!stroke || stroke.by === "user")
			return Config.foreground;

		return stroke.agent ? root.agentColor(stroke.agent) : root.accent;
	}

	function bubbleFor(agent) {
		let found = null;

		for (let i = 0; i < root.bubbles.length; i++) {
			const bubble = root.bubbles[i];

			if (!bubble || String(bubble.agent) !== String(agent))
				continue;

			if (!found || Number(bubble.id) >= Number(found.id))
				found = bubble;
		}

		return found;
	}

	function send(text) {
		Yudae.cmd("lupa", { send: String(text) });
	}

	function listen(on) {
		Yudae.cmd("lupa", { listen: on === true });
	}

	function confirmAction(id, yes) {
		Yudae.cmd("lupa", { confirm: { id: String(id), yes: yes === true } });
	}

	function autonomy(on) {
		Yudae.cmd("lupa", { autonomy: on === true });
	}

	function tool(id, on) {
		Yudae.cmd("lupa", { tool: { id: String(id), on: on === true } });
	}

	function ink(points) {
		Yudae.cmd("lupa", { ink: { points: points } });
	}

	function memoryForget(id) {
		Yudae.cmd("lupa", { memory_forget: { id: Number(id) } });
	}

	function memoryForgetAll() {
		Yudae.cmd("lupa", { memory_forget_all: {} });
	}

	function memoryPause() {
		Yudae.cmd("lupa", { memory_pause: {} });
	}

	function memoryResume() {
		Yudae.cmd("lupa", { memory_resume: {} });
	}

	function memoryExport() {
		Yudae.cmd("lupa", { memory_export: {} });
	}
}

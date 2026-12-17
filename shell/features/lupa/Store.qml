import QtQuick
import qs
import qs.services

QtObject {
	id: root

	readonly property var state: Yudae.lupa || ({})
	readonly property bool running: root.state.running === true
	readonly property bool listening: root.state.listening === true
	readonly property bool speaking: root.state.speaking === true
	readonly property var levels: root.state.levels || []
	readonly property var ttsLevels: root.state.ttsLevels || []
	readonly property string transcript: root.state.transcript || ""
	readonly property string partial: root.state.partial || ""
	readonly property var agents: root.state.agents || []
	readonly property var target: root.state.target || ({})
	readonly property var strokes: root.state.strokes || []
	readonly property var confirm: root.state.confirm || null
	readonly property bool autonomous: root.state.autonomous === true
	readonly property var box: root.state.box || ({})
	readonly property var commands: root.state.commands || []
	readonly property color accent: Config.foreground
	readonly property color replyAccent: Config.weatherBase

	readonly property bool cursorsVisible: {
		for (let i = 0; i < root.agents.length; i++) {
			const agent = root.agents[i];
			if (agent.cursor && agent.cursor.visible === true)
				return true;
		}
		return false;
	}

	function color(index) {
		switch (index) {
		case 0: return Config.red;
		case 1: return Config.yellow;
		case 2: return Config.memoryBase;
		case 3: return Config.weatherBase;
		case 4: return Config.cpuBase;
		default: return Config.foreground;
		}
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

	function strokeColor(id) {
		return id ? root.agentColor(id) : root.accent;
	}

	function send(text) {
		Yudae.cmd("lupa", { send: String(text) });
	}

	function confirmAction(id, yes) {
		Yudae.cmd("lupa", { confirm: { id: String(id), yes: yes === true } });
	}

	function autonomy(on) {
		Yudae.cmd("lupa", { autonomy: on === true });
	}

	function place(x, y) {
		Yudae.cmd("lupa", { place: { x: Math.round(x), y: Math.round(y) } });
	}
}

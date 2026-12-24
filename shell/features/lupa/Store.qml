import QtQuick
import qs.services

QtObject {
	id: root

	readonly property var state: Yudae.lupa
	readonly property bool busy: root.state.busy === true
	readonly property bool listening: root.state.state === "listening"
	readonly property bool acting: root.state.state === "acting" || root.state.state === "looking"
	readonly property string face: root.state.face || "idle"
	readonly property string line: root.state.line || ""
	readonly property var look: root.state.look || ({})
	readonly property var place: root.state.place || null
	readonly property var marks: root.state.marks || []
	readonly property bool retry: root.state.retry === true
	readonly property bool paused: root.state.paused === true
	readonly property string heard: root.state.heard || ""
	readonly property real level: Number(root.state.level || 0)
	readonly property string failure: root.state.failure || ""
	readonly property string draft: root.state.draft || ""
	readonly property string last: root.state.last || ""
	readonly property var confirm: root.state.confirm || null
	readonly property var bubble: root.state.bubble || null
	readonly property string tab: root.state.tab || "closed"
	readonly property var rows: root.state.rows || []
	readonly property string model: root.state.model || ""
	readonly property var models: root.state.models || []
	readonly property bool local: root.state.local === true
	readonly property string plan: root.state.plan || "off"
	readonly property bool loaded: root.state.loaded === true

	property bool hidden: false

	function open() {
		Yudae.request("lupa", "open", {});
	}

	function send(text, done) {
		Yudae.request("lupa", "send", { text: text, private: root.hidden }, done);
	}

	function browse(tab, query) {
		Yudae.request("lupa", "browse", { tab: tab, query: query });
	}

	function use(name) {
		Yudae.request("lupa", "model", { name: name });
	}

	function sign(what) {
		Yudae.request("lupa", "plan", { "do": what });
	}

	function load() {
		if (root.loaded)
			Yudae.request("lupa", "unload", {});
		else
			Yudae.request("lupa", "load", { name: root.model });
	}

	function pin(id, pinned) {
		Yudae.request("memory", "pin", { id: id, pinned: pinned });
	}

	function correct(id, text) {
		Yudae.request("memory", "correct", { id: id, text: text });
	}

	function forget(id) {
		Yudae.request("memory", "forget", { ids: [id] });
	}

	function listen() {
		Yudae.request("lupa", "listen", { mode: "toggle" });
	}

	function keep() {
		Yudae.request("lupa", "listen", { mode: "keep" });
	}

	function pause() {
		Yudae.request("speech", root.paused ? "resume" : "pause", {});
	}

	function stop() {
		Yudae.request("lupa", "stop", {});
	}

	function keepAt(x, y) {
		Yudae.request("lupa", "place", { x: x, y: y });
	}

	function hover(on) {
		Yudae.request("lupa", "over", { on: on });
	}

	function again() {
		Yudae.request("lupa", "retry", {});
	}

	function answer(yes, text) {
		if (root.confirm)
			Yudae.request("lupa", "confirm", { id: root.confirm.id, yes: yes, text: text });
	}
}

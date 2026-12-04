import QtQuick
import qs
import qs.services
import qs.appkit

QtObject {
	id: store

	property string tab: "map"
	property var packageRows: []
	property var cacheRows: []
	property bool packagesLoaded: false
	property bool cachesLoaded: false
	property var mapSelection: ({})
	property var packageSelection: ({})
	property var cacheSelection: ({})

	readonly property var disk: Yudae.diskState || ({})
	readonly property var view: store.disk.view || null
	readonly property var entries: store.view && store.view.children ? store.view.children : []
	readonly property string root: store.disk.root || "/"
	readonly property string path: store.disk.focus || store.root
	readonly property bool scanning: store.disk.status === "scanning"
	readonly property real usedRatio: (store.disk.deviceTotal || 0) > 0 ? Math.min(1, (store.disk.used || 0) / store.disk.deviceTotal) : 0
	readonly property string usage: (store.disk.usedText || "0 B") + " used  " + (store.disk.freeText || "0 B") + " free"
	readonly property string mapStatus: !Yudae.connected ? "error" : store.scanning && store.entries.length === 0 ? "loading" : store.entries.length === 0 ? "empty" : "ready"
	readonly property string mapEmpty: store.view ? "Empty folder" : "No map"
	readonly property string mapHint: store.view ? "" : Config.diskScanHint
	readonly property var crumbs: store.disk.crumbs || [{ label: "/", value: "/" }]
	property var packageItems: []
	property var cacheItems: []
	property var views: ({ packages: { query: "", sortKey: "size", desc: true }, caches: { query: "", sortKey: "size", desc: true } })
	readonly property var selectedRows: {
		const tag = function (rows, group) {
			return rows.map(function (r) { return Object.assign({ group: group }, r); });
		};
		return tag(Object.values(store.mapSelection), "Files").concat(tag(Object.values(store.packageSelection), "Packages"), tag(Object.values(store.cacheSelection), "Caches"));
	}
	readonly property real selectedTotal: store.sumSizes(store.selectedRows)

	readonly property var job: {
		const live = store.disk.job || ({});
		return { running: live.running === true, total: store.jobShown ? (live.total || 0) : 0, done: live.done || 0, failed: live.failed || 0, label: live.label || "" };
	}
	property bool jobShown: false

	property AppAction scanAction: AppAction {
		text: "Scan"
		icon: "refresh"
		busy: store.scanning
		onTriggered: store.scan()
	}

	property AppAction cleanAction: AppAction {
		text: "Clean"
		icon: "remove"
		kind: "danger"
		confirm: true
		enabled: store.selectedRows.length > 0 && !store.job.running
		busy: store.job.running
		onTriggered: store.clean()
	}

	function formatSize(bytes) {
		const value = Number(bytes) || 0;
		const units = [["TB", 1099511627776], ["GB", 1073741824], ["MB", 1048576], ["kB", 1024]];
		for (let i = 0; i < units.length; i++) {
			if (value >= units[i][1])
				return (value / units[i][1]).toFixed(1) + " " + units[i][0];
		}
		return value + " B";
	}

	function showRows(tab, query, sortKey, desc) {
		store.views[tab] = { query: query, sortKey: sortKey, desc: desc };
		Yudae.request("disk", "rows", { tab: tab, query: query, sortKey: sortKey, desc: desc }, function (result) {
			if (!result)
				return;
			if (tab === "packages")
				store.packageItems = result.items || [];
			else
				store.cacheItems = result.items || [];
		});
	}

	function refreshView(tab) {
		const v = store.views[tab];
		store.showRows(tab, v.query, v.sortKey, v.desc);
	}

	function glyphOf(row) {
		return row.group === "Packages" ? "package" : row.group === "Caches" ? "cache" : row.kind === "dir" ? "folder" : "file";
	}

	function scan() {
		store.mapSelection = ({});
		Yudae.request("disk", "scan", { path: store.root });
	}

	function openPath(path) {
		Yudae.request("disk", "view", { path: path });
	}

	function selectTab(name) {
		store.tab = name;
		if (name === "packages" && !store.packagesLoaded)
			store.loadPackages();
		if (name === "caches" && !store.cachesLoaded)
			store.loadCaches();
	}

	function loadPackages() {
		Yudae.request("disk", "packages", {}, function (result) {
			store.packagesLoaded = true;
			store.packageRows = result ? (result.list || []).concat(result.flatpak || []) : [];
			store.refreshView("packages");
		});
	}

	function loadCaches() {
		Yudae.request("disk", "caches", {}, function (result) {
			store.cachesLoaded = true;
			store.cacheRows = result ? (result.list || []) : [];
			store.refreshView("caches");
		});
	}

	function toggled(map, key, row) {
		const next = Object.assign({}, map);
		if (next[key])
			delete next[key];
		else
			next[key] = row;
		return next;
	}

	function toggleMapItem(item) {
		store.mapSelection = store.toggled(store.mapSelection, item.path, item);
	}

	function togglePackage(row) {
		store.packageSelection = store.toggled(store.packageSelection, row.name, row);
	}

	function toggleCache(row) {
		store.cacheSelection = store.toggled(store.cacheSelection, row.id, row);
	}

	function sumSizes(rows) {
		return rows.reduce(function (size, r) { return size + (Number(r.size) || 0); }, 0);
	}

	function unselect(row) {
		const drop = function (map, key) {
			const next = Object.assign({}, map);
			delete next[key];
			return next;
		};
		if (row.group === "Packages")
			store.packageSelection = drop(store.packageSelection, row.name);
		else if (row.group === "Caches")
			store.cacheSelection = drop(store.cacheSelection, row.id);
		else
			store.mapSelection = drop(store.mapSelection, row.path);
	}

	function clean() {
		const caches = Object.values(store.cacheSelection).map(function (row) { return { id: row.id, label: row.label }; });
		const packages = Object.values(store.packageSelection).map(function (row) { return row.name; });
		store.jobShown = true;
		Yudae.request("disk", "cleanSelection", { paths: Object.keys(store.mapSelection), caches: caches, packages: packages });
		store.mapSelection = ({});
		store.packageSelection = ({});
		store.cacheSelection = ({});
	}

	property bool jobRunning: store.job.running

	onJobRunningChanged: {
		if (store.jobRunning)
			return;
		store.loadPackages();
		store.loadCaches();
		store.jobTimer.restart();
	}

	property Timer jobTimer: Timer {
		interval: Config.confirmMs
		onTriggered: store.jobShown = false
	}

	Component.onCompleted: {
		store.loadPackages();
		store.loadCaches();
	}
}

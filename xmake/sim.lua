import("core.base.json")
import("core.base.process")
import("core.base.signal")

local far = ".cache/dome-sim"
local room = "build/sim/run"
local log = "build/sim/daemon.log"

local function start(program, args, more, out)
	local all = os.getenvs()
	for name, value in pairs(more or {}) do all[name] = value end
	local envs = {}
	for name, value in pairs(all) do table.insert(envs, name .. "=" .. value) end
	return process.openv(program, args, { envs = envs, stdin = out and os.nuldev() or nil, stdout = out, stderr = out })
end

local function jail(root)
	os.execv("xmake", { "build", "yudaemond-sim" })
	os.mkdir(room)
	os.mkdir("build/sim/plugins")
	os.execv("chmod", { "700", room })
	os.rm(path.join(room, "yudaemond*.sock"))
	local home = os.getenv("HOME")
	local runtime = os.getenv("XDG_RUNTIME_DIR") or ("/run/user/" .. os.iorunv("id", { "-u" }):trim())
	os.execv("bwrap", {
		"--die-with-parent", "--unshare-pid", "--unshare-ipc",
		"--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/var/tmp", "--tmpfs", "/run",
		"--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
		"--overlay-src", home, "--tmp-overlay", home, "--bind", path.join(root, room), runtime,
		"--bind", path.join(root, "build/sim/plugins"), path.join(home, ".local/state/yudae/build"),
		"--unsetenv", "HYPRLAND_INSTANCE_SIGNATURE", "--unsetenv", "WAYLAND_DISPLAY", "--unsetenv", "DISPLAY", "--unsetenv", "DBUS_SESSION_BUS_ADDRESS",
		"--setenv", "XDG_RUNTIME_DIR", runtime, "--setenv", "DOTFILES_REPO", root, "--setenv", "DOME_SIM", "1",
		"dbus-run-session", "--", path.join(root, "build/bin/yudaemond-sim"), "run",
	})
end

local function send(host)
	local files = {}
	local all = os.iorunv("git", { "ls-files", "-co", "--exclude-standard", "--", "xmake.lua", "xmake", "daemon", "plugins", "vm", "settings", "hypr", "templates" })
	for _, file in ipairs(all:split("\n", { plain = true })) do
		if os.isfile(file) and try { function () io.open(file):close() return true end } then table.insert(files, file) end
	end
	io.writefile("build/sim/sent", table.concat(files, "\n") .. "\n")
	os.execv("ssh", { host, "mkdir -p " .. far })
	os.execv("rsync", { "-az", "--files-from=build/sim/sent", "./", host .. ":" .. far .. "/" })
	return os.iorunv("ssh", { host, "pwd" }):trim() .. "/" .. far
end

local function find(value, key, small, whole)
	if type(value) == "table" then
		for name, inner in pairs(value) do find(inner, name, small, whole) end
	elseif type(value) == "string" and value:startswith("/") and table.contains({ ".png", ".jpg", ".jpeg", ".svg", ".webp" }, path.extension(value)) then
		table.insert((key == "first" or key == "rest") and whole or small, value)
	end
end

local function pictures(host, copies)
	local state
	for _ = 1, 10 do
		state = json.decode(os.iorunv("ssh", { host, "cd " .. far .. " && XDG_RUNTIME_DIR=$PWD/" .. room .. " timeout 30 build/bin/yudaemond-sim --json state" }))
		if state.github.avatar ~= "" or state.github.status ~= "" then break end
		os.sleep(300)
	end
	local small, whole = {}, {}
	find(state, nil, small, whole)
	os.mkdir(copies)
	for limit, list in pairs({ ["1m"] = small, ["100m"] = whole }) do
		io.writefile("build/sim/pictures", table.concat(table.unique(list), "\n") .. "\n")
		os.execv("rsync", { "-rtL", "--max-size=" .. limit, "--files-from=build/sim/pictures", host .. ":/", copies .. "/" }, { try = true, stderr = os.nuldev() })
	end
end

local function simulate(root, args)
	local host = os.getenv("DOME_SIM_HOST") or get_config("sim-host")
	local daemon, window, link, stopped
	local envs, shown = {}, 0
	local function alive()
		local text = io.readfile(log)
		if #text > shown then
			io.write(text:sub(shown + 1))
			io.flush()
			shown = #text
		end
		assert(not stopped, "stopped")
		assert(not daemon or daemon:wait(100) == 0, "the daemon stopped")
		return text
	end
	signal.register(signal.SIGINT, function () stopped = true end)
	try {
		function ()
			os.mkdir("build/sim")
			io.writefile(log, "")
			if is_host("linux") then
				envs.SHELL_SOURCE = path.join(root, room, "yudaemond.sock")
				daemon = start("xmake", { "lua", "xmake/sim.lua", "daemon" }, nil, log)
			elseif host then
				link = os.iorunv("mktemp", { "-d", "/tmp/dome-sim.XXXXXX" }):trim()
				envs.SHELL_SOURCE = path.join(link, "daemon.sock")
				envs.SHELL_FILES = path.join(root, "build/sim/copies")
				local there = send(host)
				daemon = start("ssh", { "-tt", "-o", "ExitOnForwardFailure=yes", "-L", envs.SHELL_SOURCE .. ":" .. there .. "/" .. room .. "/yudaemond.sock", host, "cd " .. far .. " && xmake lua xmake/sim.lua daemon" }, nil, log)
			else
				print("made-up data: the daemon needs Linux, name one with: xmake f --sim-host=USER@HOST")
			end
			os.execv("cargo", { "build", "--locked", "--manifest-path", "desktop/Cargo.toml", "-p", "dome-shell" }, { envs = { CARGO_TARGET_DIR = path.join(root, "build/desktop") } })
			while daemon and not alive():find("listening on", 1, true) do end
			if link then
				try { function () pictures(host, envs.SHELL_FILES) end, catch { function () print("some pictures could not be copied") end } }
			end
			window = start("build/desktop/debug/dome-shell", #args > 0 and args or { "sim" }, envs)
			local done, status = 0, nil
			while done == 0 do
				alive()
				done, status = window:wait(300)
			end
			window:close()
			window = nil
			assert(status == 0, "the shell failed")
		end,
		finally { function ()
			if window then window:kill() end
			if daemon then daemon:kill() end
			if link then os.tryrm(link) end
		end },
	}
end

function main(...)
	local root = path.directory(os.scriptdir())
	os.cd(root)
	local args = table.pack(...)
	args.n = nil
	if args[1] == "daemon" then return jail(root) end
	simulate(root, args)
end

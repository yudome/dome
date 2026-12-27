-- global build options and area includes

option("debug")
	set_default(false)
	set_showmenu(true)
	set_description("debug build with symbols")

option("small")
	set_default(false)
	set_showmenu(true)
	set_description("optimize for size")

option("llvm")
	set_default(true)
	set_showmenu(true)
	set_description("use LLVM in zig (false builds faster, runs slower)")

option("headless")
	set_default(false)
	set_showmenu(true)
	set_description("build only the headless daemon")

option("sim-host")
	set_default("")
	set_showmenu(true)
	set_description("the Linux machine that runs the daemon for xmake run sim, as USER@HOST")

-- runtime install prefix: PREFIX wins, then ~/.local, xmake -o still wins
function yudae_prefix()
	return os.getenv("PREFIX") or path.join(os.getenv("HOME"), ".local")
end

add_moduledirs("xmake")

includes("daemon", "plugins", "vm")

local function rust_dev(name, workspace, packages)
	if not os.isfile(path.join(workspace, "Cargo.toml")) then return end
	target(name .. "-dev")
		set_kind("phony")
		set_default(false)
		on_build(function ()
			import("rust_dev").run(workspace, name, packages)
		end)
end

rust_dev("agent", path.join(os.scriptdir(), "agent"), {})

target("oculus")
	set_kind("phony")
	set_installdir(yudae_prefix())
	on_build(function ()
		if not os.isfile(path.join(os.scriptdir(), "apps", "oculus", "xmake.lua")) then
			print("skipped oculus: apps/oculus is not checked out")
			return
		end
		os.execv("xmake", { "build", "-P", ".", "-y", "oculus" }, { curdir = path.join(os.scriptdir(), "apps", "oculus") })
	end)
	on_install(function (target_)
		if not os.isfile(path.join(os.scriptdir(), "apps", "oculus", "xmake.lua")) then
			return
		end
		os.execv("xmake", { "install", "-P", ".", "-y", "oculus" }, {
			curdir = path.join(os.scriptdir(), "apps", "oculus"),
			envs = { PREFIX = target_:installdir() },
		})
	end)

local agent_dir = path.join(os.scriptdir(), "agent")
local agent_out = path.join(os.scriptdir(), "build", "agent")

target("lupa-agent")
	set_kind("phony")
	set_installdir(yudae_prefix())
	add_tests("cargo")
	on_build(function ()
		import("core.base.option")
		import("lib.detect.find_program")
		if option.taskname() == "test" then return end
		if not find_program("cargo") then
			print("skipped lupa-agent: cargo is not installed")
			return
		end
		local args = { "build", "--release", "--locked", "-p", "agentd", "-p", "lupa", "-p", "dome-voice", "-p", "lupa-server" }
		local envs = { CARGO_TARGET_DIR = agent_out }
		if os.isfile("/usr/bin/nvidia-smi") then
			table.join2(args, { "--features", "agentd/onnx" })
		end
		os.execv("cargo", args, { curdir = agent_dir, envs = envs })
	end)
	on_install(function (target_)
		for _, name in ipairs({ "agentd", "lupa", "dome-speech", "lupa-server" }) do
			local binary = path.join(agent_out, "release", name)
			if os.isfile(binary) then
				os.mkdir(target_:installdir("bin"))
				os.execv("install", { "-m", "0755", binary, path.join(target_:installdir("bin"), name) })
			end
		end
	end)
	on_test(function ()
		import("lib.detect.find_program")
		if not find_program("cargo") then
			print("lupa-agent tests skipped: cargo is not installed")
			return true
		end
		return os.execv("cargo", { "test", "--locked", "--workspace" }, { try = true, curdir = agent_dir, envs = { CARGO_TARGET_DIR = agent_out } }) == 0
	end)

local app_dir = path.join(os.scriptdir(), "app")
local app_out = path.join(os.scriptdir(), "build", "app")
local app_bundle = path.join(app_out, "Lupa.app")

target("lupa-app")
	set_kind("phony")
	set_installdir(yudae_prefix())
	add_tests("cargo")
	on_build(function ()
		import("core.base.option")
		import("lib.detect.find_program")
		if option.taskname() == "test" then return end
		if not find_program("cargo") then
			print("skipped lupa-app: cargo is not installed")
			return
		end
		local opts = { curdir = app_dir, envs = { CARGO_TARGET_DIR = app_out } }
		os.execv("cargo", { "build", "--release", "--locked" }, opts)
		if not is_host("macosx") then return end
		os.execv("cargo", { "build", "--locked" }, opts)
		local icons = path.join(app_out, "lupa.iconset")
		local contents = path.join(app_bundle, "Contents")
		os.tryrm(app_bundle)
		os.tryrm(icons)
		os.mkdir(icons)
		os.mkdir(path.join(contents, "Resources"))
		for _, size in ipairs({ 16, 32, 128, 256, 512 }) do
			for scale = 1, 2 do
				local png = path.join(icons, string.format("icon_%dx%d%s.png", size, size, scale == 2 and "@2x" or ""))
				os.runv(path.join(app_out, "debug", "lupa-app"), { "--scene", "icon-mac", "--settle", "--size", size .. "x" .. size, "--scale", tostring(scale), "--snap", png })
			end
		end
		os.execv("iconutil", { "-c", "icns", "-o", path.join(contents, "Resources", "lupa.icns"), icons })
		os.cp(path.join(app_dir, "Info.plist"), path.join(contents, "Info.plist"))
		os.cp(path.join(app_out, "release", "lupa-app"), path.join(contents, "MacOS", "lupa-app"))
		os.execv("codesign", { "--force", "--sign", "-", app_bundle })
	end)
	on_install(function (target_)
		if is_host("macosx") then
			local place = path.join(os.getenv("HOME"), "Applications", "Lupa.app")
			if os.isdir(app_bundle) then
				os.tryrm(place)
				os.cp(app_bundle, place)
			end
			return
		end
		local binary = path.join(app_out, "release", "lupa-app")
		if os.isfile(binary) then
			local place = path.join(target_:installdir(), "lib", "lupa")
			os.mkdir(place)
			os.execv("install", { "-m", "0755", binary, path.join(place, "lupa-app") })
		end
	end)
	on_test(function ()
		import("lib.detect.find_program")
		if not find_program("cargo") then
			print("lupa-app tests skipped: cargo is not installed")
			return true
		end
		return os.execv("cargo", { "test", "--locked" }, { try = true, curdir = app_dir, envs = { CARGO_TARGET_DIR = app_out } }) == 0
	end)

local desktop_dir = path.join(os.scriptdir(), "desktop")
local desktop_out = path.join(os.scriptdir(), "build", "desktop")

target("dome-shell")
	set_kind("phony")
	set_installdir(yudae_prefix())
	on_build(function ()
		import("lib.detect.find_program")
		if not find_program("cargo") then
			print("skipped dome-shell: cargo is not installed")
			return
		end
		os.execv("cargo", { "build", "--release", "--locked", "-p", "dome-shell" }, { curdir = desktop_dir, envs = { CARGO_TARGET_DIR = desktop_out } })
		local place = path.join(os.scriptdir(), "build", "bin")
		os.mkdir(place)
		os.execv("install", { "-m", "0755", path.join(desktop_out, "release", "dome-shell"), path.join(place, "dome-shell") })
	end)
	on_install(function (target_)
		local binary = path.join(os.scriptdir(), "build", "bin", "dome-shell")
		if os.isfile(binary) then
			local place = path.join(target_:installdir(), "bin")
			os.mkdir(place)
			os.execv("install", { "-m", "0755", binary, path.join(place, "dome-shell") })
		end
	end)

target("sim")
	set_kind("phony")
	set_default(false)
	on_run(function ()
		import("core.base.option")
		import("sim").main(table.unpack(option.get("arguments") or {}))
	end)

target("desktop")
	set_kind("phony")
	set_default(false)
	add_tests("cargo")
	on_test(function ()
		import("lib.detect.find_program")
		if not find_program("cargo") then
			print("desktop tests skipped: cargo is not installed")
			return true
		end
		local opts = { try = true, curdir = desktop_dir, envs = { CARGO_TARGET_DIR = desktop_out } }
		local starter = { try = true, curdir = path.join(desktop_dir, "starter"), envs = opts.envs }
		local drawn = os.getenv("DESKTOP_DRAWN") ~= "0"
		local gate = drawn and { "gate", "surfaces", "live", "edges", "gallery", "panel", "dock", "night", "dome-shell" } or { "gate" }
		return os.execv("cargo", { "test", "--locked", "--workspace", "--exclude", "lupa-app" }, opts) == 0
			and os.execv("cargo", gate, opts) == 0
			and os.execv("cargo", { "test", "--locked" }, starter) == 0
			and os.execv("cargo", drawn and { "gate", "my-shell" } or { "gate" }, starter) == 0
	end)

target("greeter")
	set_kind("phony")
	set_default(false)
	after_install(function ()
		import("install").greeter()
	end)
	after_uninstall(function ()
		import("install").uninstall_greeter()
	end)

task("link")
	set_category("action")
	set_menu {
		usage = "xmake link",
		description = "link the config, hypr, systemd units and icons into $HOME",
	}
	on_run(function ()
		import("link").run(os.projectdir())
	end)

task("lint")
	set_category("action")
	set_menu {
		usage = "xmake lint",
		description = "the static rules of the desktop kit and shell",
	}
	on_run(function ()
		local root = os.projectdir()
		os.execv("cargo", { "gate" }, { curdir = path.join(root, "desktop"), envs = { CARGO_TARGET_DIR = path.join(root, "build", "desktop") } })
		print("lint clean")
	end)

target("lupa-speech")
	set_kind("phony")
	set_default(false)
	on_build(function ()
		local data = os.getenv("XDG_DATA_HOME") or path.join(os.getenv("HOME"), ".local", "share")
		local venv = path.join(data, "dome", "speech")
		os.execv("python3", { "-m", "venv", venv })
		os.execv(path.join(venv, "bin", "pip"), { "install", "faster-whisper==1.2.1", "nvidia-cublas-cu12" })
		os.execv(path.join(venv, "bin", "pip"), { "install", "--force-reinstall", "--no-deps", "onnxruntime-gpu" })
	end)

target("lupa-cursors")
	set_kind("phony")
	set_installdir(yudae_prefix())
	on_build(function ()
	end)
	on_install(function ()
		local data = os.getenv("XDG_DATA_HOME") or path.join(os.getenv("HOME"), ".local", "share")
		os.execv("python3", { path.join(os.scriptdir(), "xmake", "lupa_cursors.py"), path.join(data, "yudae", "lupa-cursors") })
	end)

target("hypr-check")
	set_kind("phony")
	set_default(false)
	add_tests("hypr")
	on_test(function ()
		return os.execv("luajit", { path.join(os.scriptdir(), "tests", "hypr", "versions.lua") }, { try = true }) == 0
	end)

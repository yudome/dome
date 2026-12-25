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

-- runtime install prefix: PREFIX wins, then ~/.local, xmake -o still wins
function yudae_prefix()
	return os.getenv("PREFIX") or path.join(os.getenv("HOME"), ".local")
end

add_moduledirs("xmake")

includes("daemon", "shell", "plugins", "vm")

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
		local args = { "build", "--release", "--locked", "-p", "agentd", "-p", "lupa", "-p", "dome-voice" }
		local envs = { CARGO_TARGET_DIR = agent_out }
		if os.isfile("/usr/bin/nvidia-smi") then
			table.join2(args, { "--features", "agentd/onnx" })
		end
		os.execv("cargo", args, { curdir = agent_dir, envs = envs })
	end)
	on_install(function (target_)
		for _, name in ipairs({ "agentd", "lupa", "dome-speech" }) do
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

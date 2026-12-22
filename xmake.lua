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

function lupa_dir()
	local dir = os.getenv("LUPA_DIR")
	if not dir or dir == "" then
		dir = path.join(os.getenv("HOME") or "", "lupa")
	end
	return dir
end

if os.isfile(path.join(lupa_dir(), "xmake.lua")) then
	includes(path.join(lupa_dir(), "xmake.lua"))
end

local function rust_dev(name, workspace, packages, enabled)
	if not os.isfile(path.join(workspace, "Cargo.toml")) then return end
	target(name .. "-dev")
		set_kind("phony")
		set_default(enabled)
		on_build(function ()
			import("rust_dev").run(workspace, name, packages)
		end)
end

rust_dev("agent", path.join(os.scriptdir(), "agent"), {}, not has_config("headless"))
rust_dev("lupa", lupa_dir(), { "lupa-cli", "lupa-engine" }, false)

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

target("lupa-cursors")
	set_kind("phony")
	set_default(true)
	set_installdir(yudae_prefix())
	on_build(function ()
	end)
	on_install(function (target_)
		local script = path.join(os.scriptdir(), "xmake", "lupa_cursors.py")
		local data = os.getenv("LUPA_DATA")
		if not data or data == "" then
			data = path.join(os.getenv("HOME") or "", "lupa-data")
		end
		local destination = path.join(data, "cursors")
		os.execv("python3", { script, destination })
	end)

target("hypr-check")
	set_kind("phony")
	set_default(false)
	add_tests("hypr")
	on_test(function ()
		return os.execv("luajit", { path.join(os.scriptdir(), "tests", "hypr", "versions.lua") }, { try = true }) == 0
	end)

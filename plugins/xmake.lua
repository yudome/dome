-- plugin manifests, source-only rule and the plugin build task

local dir = os.scriptdir()
local root = path.directory(dir)

task("plugin")
	set_category("action")
	set_menu {
		usage = "xmake plugin",
		description = "build every plugin through yudaemond, hypr included",
	}
	on_run(function ()
		local daemon = path.join(root, "build", "bin", "yudaemond")
		for _, manifest in ipairs(os.files(path.join(dir, "*", "plugin.toml"))) do
			local id = path.filename(path.directory(manifest))
			os.execv(daemon, { "plugin", "build", id })
			print("built " .. id)
		end
	end)

target("plugin-check")
	set_kind("phony")
	set_default(false)
	add_tests("plugins")
	on_test(function ()
		return import("check_plugins").run(root)
	end)

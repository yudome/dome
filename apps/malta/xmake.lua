set_project("malta")
set_xmakever("3.0.0")

option("release")
	set_default(false)
	set_showmenu(true)
	set_description("optimized build")

target("malta")
	set_kind("phony")
	on_build(function ()
		import("core.project.config")
		local args = { "build" }
		if config.get("release") then table.insert(args, "-Drelease=true") end
		os.execv("zig", args)
	end)
	on_install(function (target_)
		os.execv("zig", { "build", "-Drelease=true", "--prefix", target_:installdir() })
	end)

target("tests")
	set_kind("phony")
	set_default(false)
	add_tests("zig")
	on_test(function ()
		os.execv("zig", { "build", "test" })
		return true
	end)

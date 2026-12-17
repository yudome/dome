local dir = os.scriptdir()

target("lupa")
	set_kind("phony")
	set_default(false)
	on_build(function ()
		os.execv("cargo", { "build", "--release", "--manifest-path", path.join(dir, "Cargo.toml") })
	end)

target("lupa-tests")
	set_kind("phony")
	set_default(false)
	add_tests("rust")
	on_test(function ()
		return os.execv("cargo", { "test", "--release", "--workspace", "--manifest-path", path.join(dir, "Cargo.toml") }, { try = true }) == 0
	end)

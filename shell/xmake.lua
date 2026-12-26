-- shell checks and native plugin

local dir = os.scriptdir()
local root = path.directory(dir)

target("shell-checks")
	set_kind("phony")
	set_default(false)
	add_tests("static")
	on_test(function ()
		return import("checks_static").run(root, dir)
	end)

target("shell-app")
	set_kind("phony")
	set_default(false)
	add_tests("app")
	on_test(function ()
		return import("checks_app").run(root, dir)
	end)

target("shell-lint")
	set_kind("phony")
	set_default(false)
	add_tests("qml")
	on_test(function ()
		return import("checks_qml").run(root, dir)
	end)

target("shell-face")
	set_kind("binary")
	set_default(false)
	set_languages("c++20")
	add_files("native/src/facemotion_test.cpp")
	add_tests("face")

target("shell-unit")
	set_kind("phony")
	set_default(false)
	add_tests("units")
	on_test(function ()
		local runner = "/usr/lib/qt6/bin/qmltestrunner"
		if not os.isfile(runner) then
			print("qmltestrunner missing, skipping")
			return true
		end
		local stage = path.join(os.tmpdir(), "shell-unit")
		os.tryrm(stage)
		os.mkdir(stage)
		os.cp(path.join(dir, "ui", "RowCursor.qml"), stage)
		os.cp(path.join(dir, "tests", "tst_rowcursor.qml"), stage)
		local ok = os.execv(runner, { "-input", path.join(stage, "tst_rowcursor.qml") }, { try = true, envs = { QT_QPA_PLATFORM = "offscreen" } }) == 0
		local qs = path.join(stage, "imports", "qs")
		os.mkdir(path.join(qs, "ui"))
		os.mkdir(path.join(qs, "services"))
		local singletons = "singleton Config 1.0 Config.qml\nsingleton Calc 1.0 Calc.qml\n"
		for _, at in ipairs({ qs, path.join(qs, "services") }) do
			io.writefile(path.join(at, "Config.qml"), "pragma Singleton\nimport QtQuick\nQtObject {}\n")
			os.cp(path.join(dir, "services", "Calc.qml"), at)
		end
		io.writefile(path.join(qs, "qmldir"), "module qs\n" .. singletons)
		io.writefile(path.join(qs, "services", "qmldir"), "module qs.services\n" .. singletons)
		io.writefile(path.join(qs, "ui", "qmldir"), "module qs.ui\nSlider 1.0 Slider.qml\nSliderTrack 1.0 SliderTrack.qml\nFocusRing 1.0 FocusRing.qml\n")
		for _, name in ipairs({ "Slider", "SliderTrack", "FocusRing" }) do
			os.cp(path.join(dir, "ui", name .. ".qml"), path.join(qs, "ui"))
		end
		ok = os.execv(runner, { "-import", path.join(stage, "imports"), "-input", path.join(dir, "tests", "tst_slider.qml") }, { try = true, envs = { QT_QPA_PLATFORM = "offscreen" } }) == 0 and ok
		os.tryrm(stage)
		return ok
	end)

if not is_host("macosx") then includes("native") end

task("link")
	set_category("action")
	set_menu {
		usage = "xmake link",
		description = "link the config, hypr, systemd units and icons into $HOME",
	}
	on_run(function ()
		import("shell_link").run(root)
	end)

task("lint")
	set_category("action")
	set_menu {
		usage = "xmake lint",
		description = "qmllint, color, kit, app and face checks",
	}
	on_run(function ()
		for _, test in ipairs({ "shell-lint/qml", "shell-checks/static", "shell-face/face", "shell-unit/units" }) do
			os.execv("xmake", { "test", test }, { curdir = root })
		end
		print("lint clean")
	end)

task("lockscreen")
	set_category("action")
	set_menu {
		usage = "xmake lockscreen",
		description = "open the lock screen and greeter preview",
	}
	on_run(function ()
		local envs = {
			QML_IMPORT_PATH = path.join(os.getenv("HOME"), ".local", "lib", "yudae", "qml") .. ":" .. path.join(dir, "native", "qml"),
		}
		os.execv("quickshell", { "-p", path.join(dir, "app-lockscreen.qml") }, { envs = envs })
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
